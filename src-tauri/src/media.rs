//! Decoding video into pictures through an FFmpeg pipe.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};

use anyhow::{bail, Context, Result};

use crate::render::image::Image;
use crate::utils::ffmpeg::ffmpeg;
use crate::utils::ffprobe::{probe, VideoInfo};

/// Skipping forward by decoding is quicker than restarting up to here.
const SKIP_SECONDS: f64 = 2.0;

struct Decoder {
    child: Child,
    frames: Receiver<Vec<u8>>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Random access to a video's pictures, fast when read in order.
pub struct FrameSource {
    path: PathBuf,
    pub info: VideoInfo,
    width: u32,
    height: u32,
    fps: f64,
    decoder: Option<Decoder>,
    /// Index of `current`, counted at `fps`.
    index: i64,
    current: Option<Image>,
}

impl FrameSource {
    /// Pictures no taller or wider than the video itself, and with their longer
    /// side at most `limit`.
    pub fn open(path: &Path, limit: Option<u32>, fps: f64) -> Result<Self> {
        let info = probe(path)?;
        if info.width == 0 || info.height == 0 {
            bail!("{} has no picture", path.display());
        }
        let long = info.width.max(info.height);
        let scale = limit.map_or(1.0, |l| (l as f64 / long as f64).min(1.0));
        let even = |v: u32| ((v as f64 * scale / 2.0).round() as u32 * 2).max(2);
        let (width, height) = if scale < 1.0 {
            (even(info.width), even(info.height))
        } else {
            (info.width, info.height)
        };
        Ok(Self {
            path: path.to_path_buf(),
            info,
            width,
            height,
            fps,
            decoder: None,
            index: -1,
            current: None,
        })
    }

    pub fn duration(&self) -> f64 {
        self.info.duration_ms as f64 / 1000.0
    }

    /// The picture shown at `t` seconds. Past the end, the last one.
    pub fn at(&mut self, t: f64) -> Result<&Image> {
        let last = ((self.duration() * self.fps).ceil() as i64 - 1).max(0);
        let wanted = ((t * self.fps + 1e-3).floor() as i64).clamp(0, last);
        let ahead = wanted - self.index;
        let restart = self.current.is_none() || ahead < 0 || ahead as f64 > SKIP_SECONDS * self.fps;
        if restart {
            self.decoder = Some(self.start(wanted as f64 / self.fps)?);
            self.index = wanted - 1;
        }
        while self.index < wanted {
            let next = self.decoder.as_ref().and_then(|d| d.frames.recv().ok());
            match next {
                Some(data) => {
                    self.current = Some(Image { width: self.width, height: self.height, data });
                    self.index += 1;
                }
                // The end came a little early; keep showing the last picture.
                None if self.current.is_some() => {
                    self.index = wanted;
                }
                None if wanted > 0 => {
                    self.decoder = Some(self.start(((wanted as f64 / self.fps) - 0.5).max(0.0))?);
                    let decoder = self.decoder.as_ref().context("decoder")?;
                    while let Ok(data) = decoder.frames.recv() {
                        self.current = Some(Image { width: self.width, height: self.height, data });
                    }
                    self.index = wanted;
                    if self.current.is_none() {
                        bail!("could not read {}", self.path.display());
                    }
                }
                None => bail!("could not read {}", self.path.display()),
            }
        }
        self.current.as_ref().context("no picture was decoded")
    }

    fn start(&self, from: f64) -> Result<Decoder> {
        let filter = format!(
            "fps={}:start_time=0,scale={}:{}:flags=bicubic,format=rgba",
            self.fps, self.width, self.height
        );
        let mut child = ffmpeg()
            .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{from:.6}"), "-i"])
            .arg(&self.path)
            .args(["-an", "-sn", "-vf", &filter, "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start FFmpeg")?;
        let mut stdout = child.stdout.take().context("FFmpeg has no output")?;
        let size = self.width as usize * self.height as usize * 4;
        // A few frames ahead: enough to overlap decoding with rendering.
        let (send, frames) = sync_channel(4);
        std::thread::spawn(move || loop {
            let mut data = vec![0u8; size];
            if stdout.read_exact(&mut data).is_err() || send.send(data).is_err() {
                break;
            }
        });
        Ok(Decoder { child, frames })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clip whose brightness says which frame it is.
    pub fn ramp(path: &Path) {
        let ok = ffmpeg()
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=black:s=64x64:r=10:d=5,format=gray,geq=lum='N*5'")
            .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv420p"])
            .arg(path)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    #[test]
    fn frames_are_found_forwards_backwards_and_past_the_end() {
        let dir = std::env::temp_dir().join(format!("revate-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ramp.mp4");
        ramp(&path);
        let mut source = FrameSource::open(&path, None, 10.0).unwrap();
        let mut level = |t: f64| source.at(t).unwrap().pixel(32, 32)[0] as i32;
        let (early, late) = (level(1.0), level(4.0));
        assert!(late > early + 100, "{early} {late}");
        assert_eq!(level(1.0), early);
        let next = level(1.1);
        assert!((4..=8).contains(&(next - early)), "{early} -> {next}");
        assert!(level(60.0) >= late);
        std::fs::remove_dir_all(dir).ok();
    }
}
