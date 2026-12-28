//! Turning files people already have into recordings, and adding files to one.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};

use crate::capture::session::{MIC_FILE, SCREEN_FILE};
use crate::edit::Edit;
use crate::utils::ffmpeg::ffmpeg;
use crate::utils::ffprobe::probe;

/// How long a picture lasts as a video.
const PICTURE_SECONDS: &str = "5";

pub fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// Fill the empty project folder `dir` from a video or a picture.
pub fn import(dir: &Path, source: &Path, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<()> {
    let info = probe(source).context("that file is not a video Revate can read")?;
    let picture = is_picture(source);
    let seconds = if picture { 5.0 } else { info.duration_ms as f64 / 1000.0 };
    if seconds < 0.1 {
        bail!("that video is empty");
    }
    // Made anew rather than copied: key frames every half second are what make
    // scrubbing smooth, and phones vary the frame rate.
    let temp = dir.join("import.part.mp4");
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y"]);
    if picture {
        cmd.args(["-loop", "1", "-framerate", "30", "-t", PICTURE_SECONDS]);
    }
    cmd.arg("-i").arg(source);
    cmd.args(["-map", "0:v:0", "-vf"]);
    cmd.arg("scale=trunc(iw/2)*2:trunc(ih/2)*2:out_color_matrix=bt709:out_range=tv,format=yuv420p");
    cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "14", "-g", "30", "-fpsmax", "60"]);
    cmd.args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]);
    cmd.arg(&temp);
    if info.has_audio {
        cmd.args(["-map", "0:a:0", "-ac", "2", "-ar", "48000", "-c:a", "pcm_s16le"]).arg(dir.join(MIC_FILE));
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let lines = BufReader::new(child.stdout.take().context("no output")?).lines();
    for line in lines.map_while(std::io::Result::ok) {
        if cancel.load(Ordering::Relaxed) {
            child.kill().ok();
            child.wait().ok();
            bail!("cancelled");
        }
        if let Some(time) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
            progress((time / 1e6 / seconds).clamp(0.0, 0.99));
        }
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("the file could not be read: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    std::fs::rename(temp, dir.join(SCREEN_FILE))?;
    let name = source.file_stem().map(|n| n.to_string_lossy().chars().take(120).collect()).unwrap_or_default();
    Edit { name, ..Edit::default() }.save(dir)?;
    progress(1.0);
    Ok(())
}

/// Copy a picture, music or background into the project, so the edit keeps
/// working if the original moves. Returns the new file's name.
pub fn add_file(dir: &Path, source: &Path, kind: &str) -> Result<String> {
    let stamp = chrono::Utc::now().timestamp_millis();
    match kind {
        "music" => {
            let name = format!("music-{stamp}.flac");
            let out = ffmpeg()
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(source)
                .args(["-map", "0:a:0", "-ac", "2", "-ar", "48000"])
                .arg(dir.join(&name))
                .stdin(Stdio::null())
                .output()?;
            if !out.status.success() {
                std::fs::remove_file(dir.join(&name)).ok();
                bail!("no sound could be read from that file");
            }
            Ok(name)
        }
        "background" | "picture" => {
            let picture = image::open(source).ok().context("that picture could not be read; use a PNG or JPEG")?;
            let name = format!("{kind}-{stamp}.png");
            picture.to_rgba8().save(dir.join(&name))?;
            Ok(name)
        }
        _ => bail!("unknown kind of file"),
    }
}
