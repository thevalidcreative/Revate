//! Webcam listing and capture, through FFmpeg's per-platform camera inputs.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::Result;

use super::process::CaptureProcess;
use crate::utils::clock::SharedClock;
use crate::utils::ffmpeg::ffmpeg;

/// A camera: `id` is what FFmpeg opens, `name` is what people read.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CameraDevice {
    pub id: String,
    pub name: String,
}

#[cfg(target_os = "linux")]
pub fn list() -> Vec<CameraDevice> {
    let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    let mut out: Vec<CameraDevice> = entries
        .flatten()
        .filter_map(|entry| {
            // One physical camera exposes several nodes; index 0 is the picture,
            // the rest are metadata.
            let index = std::fs::read_to_string(entry.path().join("index")).ok()?;
            if index.trim() != "0" {
                return None;
            }
            let name = std::fs::read_to_string(entry.path().join("name")).ok()?;
            Some(CameraDevice {
                id: format!("/dev/{}", entry.file_name().to_string_lossy()),
                name: name.trim().to_string(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(target_os = "macos")]
pub fn list() -> Vec<CameraDevice> {
    use super::platform::{avfoundation_devices, parse_avfoundation};
    let text = avfoundation_devices().unwrap_or_default();
    parse_avfoundation(&text, "video")
        .into_iter()
        .filter(|(_, name)| !name.starts_with("Capture screen"))
        .map(|(_, name)| CameraDevice { id: name.clone(), name })
        .collect()
}

#[cfg(target_os = "windows")]
pub fn list() -> Vec<CameraDevice> {
    let out = ffmpeg()
        .args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"])
        .output();
    out.map(|o| parse_dshow(&String::from_utf8_lossy(&o.stderr)))
        .unwrap_or_default()
}

/// Lines look like `[dshow @ 0x1] "Integrated Camera" (video)`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_dshow(text: &str) -> Vec<CameraDevice> {
    text.lines()
        .filter(|line| line.contains("(video)"))
        .filter_map(|line| line.split('"').nth(1))
        .map(|name| CameraDevice { id: name.to_string(), name: name.to_string() })
        .collect()
}

fn input(id: &str) -> Command {
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if cfg!(target_os = "macos") {
        cmd.args(["-f", "avfoundation", "-framerate", "30", "-i"]).arg(format!("{id}:none"));
    } else if cfg!(target_os = "windows") {
        cmd.args(["-f", "dshow", "-rtbufsize", "256M", "-i"]).arg(format!("video={id}"));
    } else {
        cmd.args(["-f", "v4l2", "-thread_queue_size", "64", "-i"]).arg(id);
    }
    cmd
}

/// Start recording a camera to `output`.
pub fn start(id: &str, output: &Path, clock: SharedClock) -> Result<CaptureProcess> {
    let mut cmd = input(id);
    cmd.args(["-an", "-vf", "scale=-2:'min(1080,ih)',format=yuv420p"])
        .args(super::platform::capture_encoder(30));
    CaptureProcess::start(cmd, output, clock, Duration::from_secs(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dshow_lists_only_cameras() {
        let text = "[dshow @ 0x1] \"HD Webcam\" (video)\n[dshow @ 0x1]   Alternative name \"@device\"\n[dshow @ 0x1] \"Mic Array\" (audio)\n";
        let found = parse_dshow(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "HD Webcam");
    }
}
