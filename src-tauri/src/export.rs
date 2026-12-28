//! Rendering an edit to a file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::audio::mix::mix;
use crate::capture::session::{CAMERA_FILE, SCREEN_FILE};
use crate::edit::Edit;
use crate::media::FrameSource;
use crate::render::Renderer;
use crate::trail::Trail;
use crate::utils::ffmpeg::{encoder_works, ffmpeg};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp4,
    Gif,
    Webm,
    Mov,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Mp4 => "mp4",
            Format::Gif => "gif",
            Format::Webm => "webm",
            Format::Mov => "mov",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Small,
    Balanced,
    Best,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSettings {
    pub format: Format,
    /// Shorter side in pixels; `None` keeps the recording's size.
    pub resolution: Option<u32>,
    pub fps: u32,
    pub quality: Quality,
}

/// The recording's picture file. Older projects may only have the muxed one.
pub fn screen_file(dir: &Path) -> Result<PathBuf> {
    [SCREEN_FILE, "final.mp4"]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.metadata().is_ok_and(|m| m.len() > 0))
        .with_context(|| format!("there is no recording in {}", dir.display()))
}

/// Render `edit` to `output`. `progress` receives 0–1.
///
/// The file is written next to its destination under a temporary name and moved
/// into place at the end, so a cancelled or failed export leaves nothing behind.
pub fn export(
    dir: &Path,
    edit: &Edit,
    settings: &ExportSettings,
    output: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<()> {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let work = output.with_file_name(format!(".{stem}.revate-{}", std::process::id()));
    let video = work.with_extension(format!("part.{}", settings.format.extension()));
    let sound = work.with_extension("part.wav");
    let result = render(dir, edit, settings, &video, &sound, cancel, progress)
        .and_then(|()| std::fs::rename(&video, output).context("could not save the finished video"));
    std::fs::remove_file(&sound).ok();
    std::fs::remove_file(&video).ok();
    result
}

fn render(
    dir: &Path,
    edit: &Edit,
    settings: &ExportSettings,
    video: &Path,
    sound: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<()> {
    let gif = settings.format == Format::Gif;
    let fps = settings.fps.clamp(5, if gif { 30 } else { 120 }) as f64;
    let mut screen = FrameSource::open(&screen_file(dir)?, None, fps.max(60.0))?;
    let camera_file = dir.join(CAMERA_FILE);
    let mut camera = (edit.camera.visible && camera_file.exists())
        .then(|| FrameSource::open(&camera_file, Some(1280), 30.0))
        .transpose()?;
    let trail = Trail::load(dir);
    let mut renderer = Renderer::new(
        dir,
        edit.clone(),
        trail.clone(),
        (screen.info.width, screen.info.height),
        screen.duration(),
        settings.resolution,
        fps,
    );
    let has_sound = !gif && mix(dir, edit, &renderer.timeline, &trail, sound)?;

    let size = format!("{}x{}", renderer.layout.width, renderer.layout.height);
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &size, "-r", &fps.to_string(), "-i", "pipe:0"]);
    if has_sound {
        cmd.arg("-i").arg(sound);
    }
    encoder(&mut cmd, settings, has_sound);
    cmd.arg(video).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().context("could not start FFmpeg")?;
    let mut stdin = child.stdin.take().context("FFmpeg has no input")?;
    let mut stderr = child.stderr.take().context("FFmpeg has no log")?;
    let log = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
        text
    });
    // Encoding runs beside rendering; the short queue keeps memory flat.
    let (send, frames) = sync_channel::<Vec<u8>>(4);
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        for frame in frames {
            stdin.write_all(&frame)?;
        }
        Ok(())
    });

    let count = ((renderer.duration() * fps).round() as usize).max(1);
    let mut outcome = Ok(());
    for i in 0..count {
        if cancel.load(Ordering::Relaxed) {
            outcome = Err(anyhow::anyhow!("cancelled"));
            break;
        }
        let t = i as f64 / fps;
        let frame = (|| {
            let at = renderer.timeline.to_source(t);
            let camera = camera.as_mut().map(|c| c.at(at)).transpose()?;
            anyhow::Ok(renderer.render(t, screen.at(at)?, camera))
        })();
        match frame {
            // A closed queue means the encoder died; its log says why.
            Ok(frame) => match send.send(frame.data) {
                Ok(()) => progress((i + 1) as f64 / count as f64),
                Err(_) => break,
            },
            Err(error) => {
                outcome = Err(error);
                break;
            }
        }
    }
    drop(send);
    if outcome.is_err() {
        let _ = child.kill();
    }
    let written = writer.join().map_err(|_| anyhow::anyhow!("the encoder thread crashed"))?;
    let status = child.wait()?;
    let log = log.join().unwrap_or_default();
    outcome?;
    if !status.success() || written.is_err() {
        bail!("the video could not be encoded: {}", log.trim());
    }
    Ok(())
}

fn encoder(cmd: &mut Command, settings: &ExportSettings, has_sound: bool) {
    let pick = |small: &'static str, balanced: &'static str, best: &'static str| match settings.quality {
        Quality::Small => small,
        Quality::Balanced => balanced,
        Quality::Best => best,
    };
    const YUV: &str = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
    match settings.format {
        Format::Gif => {
            let colors = pick("128", "200", "256");
            cmd.args(["-filter_complex"]).arg(format!(
                "[0:v]split[a][b];[a]palettegen=max_colors={colors}:stats_mode=diff[p];\
                 [b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle"
            ));
            cmd.args(["-loop", "0"]);
            return;
        }
        Format::Webm => {
            cmd.args(["-vf", YUV, "-c:v", "libvpx-vp9", "-b:v", "0", "-row-mt", "1", "-deadline", "good"]);
            cmd.args(["-cpu-used", "4", "-crf", pick("38", "31", "24")]);
            cmd.args(["-c:a", "libopus", "-b:a", "128k"]);
        }
        Format::Mov => {
            cmd.args(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv422p10le"]);
            cmd.args(["-c:v", "prores_ks", "-profile:v", pick("0", "2", "3"), "-c:a", "pcm_s16le"]);
        }
        Format::Mp4 => {
            cmd.args(["-vf", YUV]);
            if cfg!(target_os = "macos") && encoder_works("h264_videotoolbox") {
                cmd.args(["-c:v", "h264_videotoolbox", "-allow_sw", "1", "-q:v", pick("48", "62", "76")]);
            } else {
                cmd.args(["-c:v", "libx264", "-preset", pick("medium", "veryfast", "fast")]);
                cmd.args(["-crf", pick("27", "20", "15")]);
            }
            cmd.args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
        }
    }
    cmd.args(crate::capture::platform::COLOR_TAGS);
    cmd.args(["-map", "0:v"]);
    if has_sound {
        cmd.args(["-map", "1:a"]);
    }
}
