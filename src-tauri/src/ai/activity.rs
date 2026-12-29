//! When something happened: changes in the picture, and speech in the sound.

use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};

use crate::plan::{Activity, PACE_STEP};
use crate::utils::ffmpeg::ffmpeg;

const WIDTH: usize = 96;
const HEIGHT: usize = 54;

/// Small grey pictures, ten a second.
fn thumbnails(video: &Path) -> Result<Vec<u8>> {
    let filter = format!("fps={},scale={WIDTH}:{HEIGHT}:flags=area,format=gray", 1.0 / PACE_STEP);
    let out = ffmpeg()
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(video)
        .args(["-an", "-vf", &filter, "-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .context("could not start FFmpeg")?;
    Ok(out.stdout)
}

/// For each step, whether the picture differs from the previous one. A few
/// pixels (a blinking caret, a clock) do not count.
pub fn picture_changes(video: &Path) -> Result<Vec<bool>> {
    let data = thumbnails(video)?;
    let frames: Vec<&[u8]> = data.chunks_exact(WIDTH * HEIGHT).collect();
    let mut out = vec![false; frames.len().min(1)];
    out.extend(frames.windows(2).map(|pair| {
        let changed = pair[0].iter().zip(pair[1]).filter(|(a, b)| a.abs_diff(**b) > 10).count();
        changed > WIDTH * HEIGHT / 200
    }));
    Ok(out)
}

/// Loudness of a sound file per step of `seconds`, 0–1.
pub fn loudness(audio: &Path, seconds: f64) -> Result<Vec<f32>> {
    let out = ffmpeg()
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(audio)
        .args(["-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .context("could not start FFmpeg")?;
    let (values, _) = out.stdout.as_chunks::<2>();
    let step = ((8000.0 * seconds) as usize).max(1);
    Ok(values
        .chunks(step)
        .map(|chunk| {
            let sum: f64 = chunk.iter().map(|b| (i16::from_le_bytes(*b) as f64 / 32768.0).powi(2)).sum();
            (sum / chunk.len() as f64).sqrt() as f32
        })
        .collect())
}

/// Steps where someone talks: clearly louder than the room, with room to breathe
/// around every phrase.
pub fn speech(levels: &[f32]) -> Vec<bool> {
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted.get(sorted.len() / 5).copied().unwrap_or(0.0);
    let threshold = (floor * 3.0).clamp(0.008, 0.05);
    let loud: Vec<bool> = levels.iter().map(|l| *l > threshold).collect();
    (0..loud.len())
        .map(|i| loud[i.saturating_sub(3)..(i + 5).min(loud.len())].iter().any(|l| *l))
        .collect()
}

/// Everything [`crate::plan::plan_pace`] needs to know about a project.
pub fn analyze(video: &Path, voice: Option<&Path>) -> Result<Activity> {
    let speech = match voice {
        Some(path) => speech(&loudness(path, PACE_STEP)?),
        None => Vec::new(),
    };
    Ok(Activity { changing: picture_changes(video)?, speech })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_stands_out_from_room_noise() {
        let mut levels = vec![0.003f32; 100];
        levels[40..60].fill(0.1);
        let found = speech(&levels);
        assert!(!found[10] && found[50] && !found[80]);
        assert!(found[36], "the start of a word must not be clipped");
    }
}
