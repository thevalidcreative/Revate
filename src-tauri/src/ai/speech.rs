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
    // The speech library is built for processors from about 2013 on.
    #[cfg(target_arch = "x86_64")]
    if !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("bmi2")) {
        anyhow::bail!("captions need a newer processor than this computer has");
    }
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
    // One word per segment; `lines` then puts them together.
    params.set_token_timestamps(true);
    params.set_max_len(1);
    params.set_split_on_word(true);
    let mut progress = progress;
    params.set_progress_callback_safe(move |percent: i32| progress(percent as f64 / 100.0));
    let stop = cancel.clone();
    // Boxed because whisper-rs 0.16 reads whatever it is given as this very type,
    // and otherwise stops at random.
    let stop: Box<dyn FnMut() -> bool> = Box::new(move || stop.load(Ordering::Relaxed));
    params.set_abort_callback_safe(stop);

    let result = state.full(params, &samples);
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    result.context("speech recognition failed")?;

    let length = samples.len() as f64 / RATE as f64;
    let words = state
        .as_iter()
        .map(|segment| Cue {
            start: segment.start_timestamp() as f64 / 100.0,
            end: (segment.end_timestamp() as f64 / 100.0).min(length),
            text: segment.to_string(),
        })
        .collect();
    Ok(lines(words))
}

/// Join words into captions that end with the sentence, at a pause, or before
/// they get too long to read.
fn lines(words: Vec<Cue>) -> Vec<Cue> {
    const LONGEST: usize = 46;
    const PAUSE: f64 = 0.7;
    let ends = |text: &str, marks: &[char]| text.trim_end().ends_with(marks);
    let mut cues: Vec<Cue> = Vec::new();
    for word in words {
        if word.text.trim().is_empty() {
            continue;
        }
        if let Some(line) = cues.last_mut() {
            let length = line.text.trim().chars().count();
            let full = length + word.text.chars().count() > LONGEST;
            let done = ends(&line.text, &['.', '?', '!', '…', '。', '？', '！'])
                || (length > LONGEST / 2 && ends(&line.text, &[',', ';', ':', '،', '、']));
            // "3" and ".5" are one word in two pieces.
            let new_word = word.text.starts_with(' ');
            if !new_word || !(full || done || word.start - line.end > PAUSE) {
                line.text += &word.text;
                line.end = line.end.max(word.end);
                continue;
            }
        }
        cues.push(word);
    }
    for cue in &mut cues {
        cue.text = cue.text.trim().to_string();
    }
    // Whisper writes sounds as [Music] or (typing); those are not speech.
    let sound = |text: &str| text.starts_with(['[', '(']) && text.ends_with([']', ')']);
    cues.retain(|cue| cue.end > cue.start && !sound(&cue.text));
    cues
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

    #[test]
    fn captions_end_with_the_sentence_or_a_pause() {
        let said = [
            (0.0, " Welcome"), (0.4, " to"), (0.6, " the"), (0.8, " page."), (1.2, " Click"), (1.5, " add"), (1.8, "."),
            (2.0, " [Music]"), (4.0, " Now"), (4.3, " wait"), (7.0, " and"), (7.3, " done"),
        ];
        let words = said.iter().map(|(t, w)| Cue { start: *t, end: t + 0.2, text: w.to_string() }).collect();
        let cues = lines(words);
        let text: Vec<_> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(text, ["Welcome to the page.", "Click add.", "Now wait", "and done"]);
        assert_eq!((cues[1].start, cues[1].end), (1.2, 2.0));

        let long = (0..30).map(|i| Cue { start: i as f64 * 0.2, end: i as f64 * 0.2 + 0.2, text: " word".into() });
        assert!(lines(long.collect()).iter().all(|c| c.text.len() <= 46));
    }
}
