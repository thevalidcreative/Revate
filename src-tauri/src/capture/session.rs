//! A take: screen, camera, sound and pointer, with pause and resume.
//!
//! Every stretch between a start (or resume) and a pause (or stop) is a
//! *segment* with its own files, written as Matroska so that a crash loses at
//! most the last moment. Finishing a take joins the segments and rewrites every
//! timestamp from the recording clock onto the joined video, so the rest of the
//! app only ever sees one timeline that starts at zero.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::camera;
use super::platform::{self, ScreenSource};
use super::process::{CaptureProcess, Captured};
use crate::audio::capture::AudioCapture;
use crate::audio::track::{assemble, Piece};
use crate::events::reader::EVENTS_FILE;
use crate::events::schema::RawEvent;
use crate::utils::clock::SharedClock;
use crate::utils::ffmpeg::ffmpeg;
use crate::utils::ffprobe;

pub const SCREEN_FILE: &str = "raw.mp4";
pub const CAMERA_FILE: &str = "camera.mp4";
pub const MIC_FILE: &str = "mic.wav";
pub const SYSTEM_FILE: &str = "system.wav";
const SEGMENTS_DIR: &str = "segments";
const MANIFEST: &str = "manifest.json";

/// The inputs of a take.
#[derive(Debug, Clone)]
pub struct Sources {
    pub screen: ScreenSource,
    pub camera: Option<String>,
    /// `Some("")` is the default microphone.
    pub mic: Option<String>,
    pub system: Option<String>,
}

struct Live {
    screen: CaptureProcess,
    camera: Option<CaptureProcess>,
    mic: Option<AudioCapture>,
    system: Option<AudioCapture>,
}

/// One recorded piece of a segment. Kept on disk so a crashed take can still be
/// put together the next time the app starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Part {
    file: String,
    start_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Segment {
    screen: Part,
    camera: Option<Part>,
    mic: Option<Part>,
    system: Option<Part>,
}

pub struct Take {
    dir: PathBuf,
    sources: Sources,
    clock: SharedClock,
    live: Option<Live>,
    done: Vec<Segment>,
    /// Problems worth telling the user about that did not stop the recording.
    pub warnings: Vec<String>,
}

impl Take {
    pub fn start(dir: &Path, sources: Sources, clock: SharedClock) -> Result<Self> {
        let mut take = Self {
            dir: dir.to_path_buf(),
            sources,
            clock,
            live: None,
            done: Vec::new(),
            warnings: Vec::new(),
        };
        take.live = Some(take.open_segment()?);
        Ok(take)
    }

    pub fn is_paused(&self) -> bool {
        self.live.is_none()
    }

    /// Peak microphone level since the last call.
    pub fn mic_level(&self) -> f32 {
        self.live
            .as_ref()
            .and_then(|l| l.mic.as_ref())
            .map_or(0.0, AudioCapture::take_level)
    }

    /// True when the screen capture ended by itself, e.g. a display was unplugged.
    pub fn has_failed(&mut self) -> bool {
        self.live.as_mut().is_some_and(|l| !l.screen.is_alive())
    }

    pub fn pause(&mut self) -> Result<()> {
        let live = self.live.take().context("the recording is already paused")?;
        self.close_segment(live)
    }

    pub fn resume(&mut self) -> Result<()> {
        if self.live.is_some() {
            bail!("the recording is not paused");
        }
        self.live = Some(self.open_segment()?);
        Ok(())
    }

    fn segment_file(&self, name: &str) -> PathBuf {
        self.dir.join(SEGMENTS_DIR).join(format!("{:03}-{name}", self.done.len()))
    }

    fn open_segment(&mut self) -> Result<Live> {
        std::fs::create_dir_all(self.dir.join(SEGMENTS_DIR))?;
        // The slow devices go first so they do not cost the start of the screen.
        let camera = match self.sources.camera.clone() {
            Some(id) => camera::start(&id, &self.segment_file("camera.mkv"), self.clock.clone())
                .map_err(|e| self.warnings.push(format!("The camera could not start: {e:#}")))
                .ok(),
            None => None,
        };
        let mic = match self.sources.mic.clone() {
            Some(name) => {
                let name = Some(name.as_str()).filter(|n| !n.is_empty());
                let path = self.segment_file("mic.wav");
                // Asked for a microphone, got silence: that ruins a take, so stop here.
                Some(AudioCapture::microphone(name, &path, self.clock.clone())
                    .context("The microphone could not start")?)
            }
            None => None,
        };
        let system = match self.sources.system.clone() {
            Some(id) => AudioCapture::system(&id, &self.segment_file("system.wav"), self.clock.clone())
                .map_err(|e| self.warnings.push(format!("Computer audio could not start: {e:#}")))
                .ok(),
            None => None,
        };
        let screen = self.open_screen()?;
        Ok(Live { screen, camera, mic, system })
    }

    fn open_screen(&self) -> Result<CaptureProcess> {
        let output = self.segment_file("screen.mkv");
        let mut last = None;
        for input in platform::candidates(&self.sources.screen)? {
            let filter = match &input.filter {
                Some(own) => format!("{own},{}", platform::COLOR_FILTER),
                None => platform::COLOR_FILTER.to_string(),
            };
            let mut cmd = ffmpeg();
            cmd.args(["-hide_banner", "-loglevel", "error"]);
            input.attach(&mut cmd);
            cmd.args(["-an", "-vf", &filter])
                .args(platform::capture_encoder(self.sources.screen.fps))
                .args(platform::COLOR_TAGS);
            match CaptureProcess::start(cmd, &output, self.clock.clone(), Duration::from_secs(8)) {
                Ok(process) => return Ok(process),
                Err(error) => {
                    eprintln!("[capture] {} did not start: {error:#}", input.name);
                    last = Some(error);
                }
            }
        }
        let hint = if cfg!(target_os = "macos") {
            "The screen could not be recorded. Allow Revate under System Settings → Privacy & \
             Security → Screen Recording, then restart Revate"
        } else {
            "The screen could not be recorded"
        };
        Err(last.unwrap_or_else(|| anyhow::anyhow!("no capture method is available"))).context(hint)
    }

    fn close_segment(&mut self, live: Live) -> Result<()> {
        // The screen decides the length, so it stops first and the rest covers it.
        let screen = live.screen.stop();
        let part = |captured: Result<Captured>, what: &str, warnings: &mut Vec<String>| match captured {
            Ok(c) => Some(Part {
                file: c.path.file_name()?.to_string_lossy().into_owned(),
                start_ms: c.start_ms,
            }),
            Err(error) => {
                warnings.push(format!("{what} was not saved: {error:#}"));
                None
            }
        };
        let camera = live.camera.and_then(|c| part(c.stop(), "The camera", &mut self.warnings));
        let mic = live.mic.and_then(|c| part(c.stop(), "The microphone", &mut self.warnings));
        let system = live.system.and_then(|c| part(c.stop(), "Computer audio", &mut self.warnings));
        let screen = part(Ok(screen?), "The screen", &mut self.warnings).context("no screen file")?;
        self.done.push(Segment { screen, camera, mic, system });
        let manifest = serde_json::to_vec_pretty(&self.done)?;
        std::fs::write(self.dir.join(SEGMENTS_DIR).join(MANIFEST), manifest)?;
        Ok(())
    }

    /// Stop capturing. The files still have to be joined with [`finish`].
    pub fn stop(&mut self) -> Result<()> {
        match self.live.take() {
            Some(live) => self.close_segment(live),
            None => Ok(()),
        }
    }
}

/// True for a folder whose take was captured but never joined.
pub fn is_unfinished(dir: &Path) -> bool {
    !dir.join(SCREEN_FILE).exists() && dir.join(SEGMENTS_DIR).is_dir()
}

/// Join a take's segments into the files the editor works with.
///
/// Also the recovery path: without a complete manifest, screen files found on
/// disk are used in order, so a crash costs the sound but not the recording.
pub fn finish(dir: &Path) -> Result<()> {
    let folder = dir.join(SEGMENTS_DIR);
    let mut segments: Vec<Segment> = std::fs::read(folder.join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let known: Vec<String> = segments.iter().map(|s| s.screen.file.clone()).collect();
    for file in orphans(&folder, &known) {
        segments.push(Segment {
            screen: Part { file, start_ms: 0.0 },
            camera: None,
            mic: None,
            system: None,
        });
    }

    let mut kept = Vec::new();
    for segment in segments {
        // A pause pressed right after a resume can leave a file with no frames.
        if let Ok(info) = ffprobe::probe(&folder.join(&segment.screen.file)) {
            if info.duration_ms > 0 {
                kept.push((segment, info.duration_ms as f64 / 1000.0));
            }
        }
    }
    if kept.is_empty() {
        bail!("nothing was recorded");
    }

    join_screen(&folder, &kept, &dir.join(SCREEN_FILE))?;
    join_audio(&folder, &kept, |s| s.mic.as_ref(), &dir.join(MIC_FILE));
    join_audio(&folder, &kept, |s| s.system.as_ref(), &dir.join(SYSTEM_FILE));
    if let Err(error) = join_camera(&folder, &kept, &dir.join(CAMERA_FILE)) {
        eprintln!("[capture] the camera track was left out: {error:#}");
        std::fs::remove_file(dir.join(CAMERA_FILE)).ok();
    }
    if let Err(error) = retime_events(&dir.join(EVENTS_FILE), &kept) {
        eprintln!("[capture] the cursor trail was left as recorded: {error:#}");
    }
    std::fs::remove_dir_all(&folder).ok();
    Ok(())
}

fn orphans(folder: &Path, known: &[String]) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with("-screen.mkv") && !known.contains(n))
        .collect();
    files.sort();
    files
}

fn run(mut cmd: std::process::Command, output: &Path) -> Result<()> {
    let out = cmd
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .context("could not start FFmpeg")?;
    if !out.status.success() {
        bail!("FFmpeg failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

type Kept = [(Segment, f64)];

fn join_screen(folder: &Path, kept: &Kept, output: &Path) -> Result<()> {
    let list = folder.join("list.txt");
    let text: String = kept.iter().map(|(s, _)| format!("file '{}'\n", s.screen.file)).collect();
    std::fs::write(&list, text)?;
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-i"])
        .arg(&list)
        .args(["-c", "copy", "-movflags", "+faststart"]);
    run(cmd, output).context("the recording could not be put together")
}

fn join_audio(
    folder: &Path,
    kept: &Kept,
    pick: impl Fn(&Segment) -> Option<&Part>,
    output: &Path,
) {
    // A segment without this track would shift the later ones, so all or nothing.
    let parts: Vec<(PathBuf, f64, f64)> = kept
        .iter()
        .filter_map(|(s, duration)| {
            let part = pick(s)?;
            let offset = (part.start_ms - s.screen.start_ms) / 1000.0;
            Some((folder.join(&part.file), offset, *duration))
        })
        .collect();
    if parts.is_empty() {
        return;
    }
    if parts.len() != kept.len() {
        eprintln!("[capture] some audio is missing, so {} was left out", output.display());
        return;
    }
    let pieces: Vec<Piece> = parts
        .iter()
        .map(|(path, offset, duration)| Piece { path, offset: *offset, duration: *duration })
        .collect();
    if let Err(error) = assemble(&pieces, output) {
        eprintln!("[capture] audio was not saved: {error:#}");
        std::fs::remove_file(output).ok();
    }
}

fn join_camera(folder: &Path, kept: &Kept, output: &Path) -> Result<()> {
    if !kept.iter().all(|(s, _)| s.camera.is_some()) {
        return Ok(());
    }
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    let mut graph = String::new();
    let mut labels = String::new();
    for (i, (segment, duration)) in kept.iter().enumerate() {
        let Some(part) = &segment.camera else { continue };
        cmd.arg("-i").arg(folder.join(&part.file));
        let offset = (part.start_ms - segment.screen.start_ms) / 1000.0;
        graph.push_str(&format!(
            "[{i}:v]fps=30,trim=start={:.3},setpts=PTS-STARTPTS,\
             tpad=start_duration={:.3}:start_mode=clone:stop_mode=clone:stop_duration=30,\
             trim=duration={duration:.3},setpts=PTS-STARTPTS[v{i}];",
            (-offset).max(0.0),
            offset.max(0.0),
        ));
        labels.push_str(&format!("[v{i}]"));
    }
    graph.push_str(&format!("{labels}concat=n={}:v=1:a=0[out]", kept.len()));
    cmd.args(["-filter_complex", &graph, "-map", "[out]", "-an"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-g", "30"])
        .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
    run(cmd, output)
}

/// Move events from the recording clock onto the joined video, dropping what
/// happened while the take was paused.
fn retime_events(path: &Path, kept: &Kept) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let mut spans = Vec::new();
    let mut offset = 0.0;
    for (segment, duration) in kept {
        spans.push((segment.screen.start_ms, duration * 1000.0, offset));
        offset += duration * 1000.0;
    }
    let mut out = String::with_capacity(text.len());
    // What was true just before the first frame still holds at t = 0.
    let mut before: std::collections::BTreeMap<String, RawEvent> = Default::default();
    for line in text.lines() {
        let Ok(mut event) = serde_json::from_str::<RawEvent>(line) else { continue };
        match media_time(event.t, &spans) {
            Some(t) => {
                for (_, mut state) in std::mem::take(&mut before) {
                    state.t = (t - 0.001).max(0.0);
                    out.push_str(&serde_json::to_string(&state)?);
                    out.push('\n');
                }
                event.t = t;
                out.push_str(&serde_json::to_string(&event)?);
                out.push('\n');
            }
            None => {
                use crate::events::schema::EventKind::*;
                if matches!(event.kind, CursorMove | CursorShape | WindowFocus) {
                    before.insert(format!("{:?}", event.kind), event);
                }
            }
        }
    }
    for (_, mut state) in before {
        state.t = offset.max(0.0);
        out.push_str(&serde_json::to_string(&state)?);
        out.push('\n');
    }
    std::fs::write(path, out)?;
    Ok(())
}

fn media_time(t: f64, spans: &[(f64, f64, f64)]) -> Option<f64> {
    spans
        .iter()
        .find(|(start, length, _)| t >= *start && t <= start + length)
        .map(|(start, _, offset)| t - start + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_time_disappears_from_the_timeline() {
        // Recorded 1–3 s and 10–12 s on the clock: four seconds of video.
        let spans = [(1000.0, 2000.0, 0.0), (10_000.0, 2000.0, 2000.0)];
        assert_eq!(media_time(500.0, &spans), None);
        assert_eq!(media_time(1500.0, &spans), Some(500.0));
        assert_eq!(media_time(5000.0, &spans), None);
        assert_eq!(media_time(11_000.0, &spans), Some(3000.0));
    }
}
