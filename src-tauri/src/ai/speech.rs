//! Captions from the voice track, with Whisper.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::edit::Cue;
use crate::utils::ffmpeg::ffmpeg;

const RATE: usize = 16_000;

/// Decode any audio file to what Whisper expects: 16 kHz mono floats.
fn samples(path: &Path) -> Result<Vec<f32>> {
    let out = ffmpeg()
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .context("could not start FFmpeg")?;
    if !out.status.success() {
        bail!("the voice could not be read");
    }
    let (values, _) = out.stdout.as_chunks::<4>();
    Ok(values.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

/// Turn speech into captions. `language` is a code such as `en`, or `None` to
/// detect it; `translate` writes English captions whatever was spoken.
pub fn transcribe(
    model: &Path,
    audio: &Path,
    language: Option<&str>,
    translate: bool,
    cancel: Arc<AtomicBool>,
    progress: impl FnMut(f64) + 'static,
) -> Result<Vec<Cue>> {
    let samples = samples(audio)?;
    if samples.len() < RATE / 2 {
        return Ok(Vec::new());
    }
    whisper_rs::install_logging_hooks();
    let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
        .context("the speech model could not be opened")?;
    let mut state = context.create_state().context("the speech model could not start")?;

    let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
    params.set_n_threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) as i32);
    params.set_language(Some(language.unwrap_or("auto")));
    params.set_translate(translate);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_special(false);
    params.set_print_timestamps(false);
    // Short lines that end on whole words read best as captions.
    params.set_token_timestamps(true);
    params.set_max_len(46);
    params.set_split_on_word(true);
    let mut progress = progress;
    params.set_progress_callback_safe(move |percent: i32| progress(percent as f64 / 100.0));
    let stop = cancel.clone();
    params.set_abort_callback_safe(move || stop.load(Ordering::Relaxed));

    let result = state.full(params, &samples);
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    result.context("speech recognition failed")?;

    let length = samples.len() as f64 / RATE as f64;
    let mut cues = Vec::new();
    for segment in state.as_iter() {
        let text = segment.to_string().trim().to_string();
        // Whisper writes sounds as [Music] or (typing); those are not speech.
        let sound = text.starts_with(['[', '(']) && text.ends_with([']', ')']);
        if text.is_empty() || sound {
            continue;
        }
        let start = segment.start_timestamp() as f64 / 100.0;
        let end = (segment.end_timestamp() as f64 / 100.0).min(length);
        if end > start {
            cues.push(Cue { start, end, text });
        }
    }
    Ok(cues)
}

/// Captions as an SRT file. Times must already be on the finished timeline.
pub fn to_srt(cues: &[Cue]) -> String {
    let stamp = |t: f64| {
        let ms = (t.max(0.0) * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    };
    cues.iter()
        .enumerate()
        .map(|(i, cue)| format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(cue.start), stamp(cue.end), cue.text))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_times_are_formatted() {
        let cue = Cue { start: 3661.5, end: 3662.25, text: "Hi".into() };
        assert_eq!(to_srt(&[cue]), "1\n01:01:01,500 --> 01:01:02,250\nHi\n\n");
    }
}
