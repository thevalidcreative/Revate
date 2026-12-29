//! Making a copy of a recording in another language: what is said, the captions
//! and the text on screen. The original stays as it is.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;

use crate::ai::{ensure_all, polyglot, translate, voice};
use crate::capture::session::MIC_FILE;
use crate::commands::editor::display_name;
use crate::commands::recording::NOTICES_FILE;
use crate::edit::{Cue, Edit, Line, EDIT_FILE};
use crate::export::screen_file;
use crate::timeline::Timeline;
use crate::utils::ffprobe::probe;

/// How much faster a line may be spoken to fit where the original was.
const HURRY: f64 = 1.25;
/// Between two lines, in seconds.
const BREATH: f64 = 0.15;
const CAPTION: usize = 46;

#[derive(Debug, Clone, Deserialize)]
pub struct Wish {
    /// Language to translate into.
    pub to: String,
    /// Language it is in now. Found out when missing.
    #[serde(default)]
    pub from: Option<String>,
    /// Missing to leave the sound alone and only translate what is written.
    #[serde(default)]
    pub voice: Option<String>,
}

/// Something said, in seconds of the finished video.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    start: f64,
    end: f64,
    text: String,
}

/// Captions put back together into whole sentences.
fn sentences(cues: &[Cue]) -> Vec<Cue> {
    let mut out: Vec<Cue> = Vec::new();
    for cue in cues {
        let text = cue.text.trim();
        match out.last_mut() {
            Some(last)
                if !last.text.ends_with(['.', '!', '?', '…', '。', '！', '？', '।', '؟'])
                    && cue.start - last.end < 1.0
                    && last.text.len() + text.len() < 400 =>
            {
                last.text = format!("{} {text}", last.text);
                last.end = cue.end;
            }
            _ => out.push(Cue { text: text.into(), ..cue.clone() }),
        }
    }
    out.retain(|cue| cue.text.contains(char::is_alphanumeric));
    out
}

/// What to translate, in order.
fn said(edit: &Edit, timeline: &Timeline, own_voice: bool) -> Vec<Said> {
    let mut out = Vec::new();
    for line in edit.voiceover.iter().filter(|line| !line.text.trim().is_empty()) {
        if let Some(start) = timeline.line_start(line) {
            out.push(Said { start, end: start + line.length.max(0.5), text: line.text.trim().into() });
        }
    }
    // Captions of a voice that the voiceover already replaced would say it twice.
    if out.is_empty() || own_voice {
        for cue in sentences(&edit.captions.cues) {
            let spans = timeline.output_spans(cue.start, cue.end);
            if let (Some(first), Some(last)) = (spans.first(), spans.last()) {
                out.push(Said { start: first.0, end: last.1, text: cue.text });
            }
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// When each line starts and how fast it is spoken, given how long it takes at
/// its own pace. Lines hurry a little to keep up, and then wait for each other.
fn schedule(said: &[Said], lengths: &[f64], duration: f64) -> Vec<(f64, f64)> {
    let mut free: f64 = 0.0;
    said.iter()
        .zip(lengths)
        .enumerate()
        .map(|(i, (item, length))| {
            let start = item.start.max(free);
            let next = said.get(i + 1).map_or(duration, |next| next.start - BREATH);
            // Steps of a hundredth, so that small edits do not change every file.
            let speed = (length / (next - start).max(0.1)).clamp(1.0, HURRY);
            let speed = (speed * 100.0).ceil() / 100.0;
            free = start + length / speed + BREATH;
            (start, speed)
        })
        .collect()
}

/// Cut text into captions that share its time by their length.
fn captions(said: &Said, timeline: &Timeline) -> Vec<Cue> {
    let mut parts: Vec<String> = Vec::new();
    for sentence in translate::sentences(&said.text) {
        // Even parts, so that no word is left over on its own.
        let length = sentence.chars().count();
        let limit = (length.div_ceil(length.div_ceil(CAPTION)) + 8).min(CAPTION);
        let mut open = false;
        for word in sentence.split_whitespace() {
            match parts.last_mut() {
                Some(part) if open && part.chars().count() + word.chars().count() < limit => {
                    part.push(' ');
                    part.push_str(word);
                }
                _ => parts.push(word.into()),
            }
            open = true;
        }
    }
    let total = parts.iter().map(|part| part.chars().count()).sum::<usize>().max(1) as f64;
    let mut at = said.start;
    let mut out = Vec::new();
    for text in parts {
        let end = at + (said.end - said.start) * text.chars().count() as f64 / total;
        // Past the end of the video there is nothing left to write on.
        let (start, stop) = (timeline.to_source(at), timeline.to_source(end));
        if stop > start {
            out.push(Cue { start, end: stop, text });
        }
        at = end;
    }
    out
}

/// Fill the empty project folder `out` with the recording in `dir`, translated.
/// Returns the language it was translated from.
pub fn translate(
    dir: &Path,
    out: &Path,
    models: &Path,
    wish: &Wish,
    cancel: &AtomicBool,
    download: impl FnMut(f64),
    mut progress: impl FnMut(f64),
) -> Result<&'static str> {
    let language = translate::name(&wish.to).context("Revate does not know that language")?;
    let length = probe(&screen_file(dir)?)?.duration_ms as f64 / 1000.0;
    let mut edit = Edit::load(dir).sanitized(length);
    let timeline = Timeline::new(&edit.clips);
    let has_mic = dir.join(MIC_FILE).exists();
    let own_voice = !edit.audio.muted && if has_mic { edit.audio.mic > 0.0 } else { edit.audio.system > 0.0 };
    let mut said = said(&edit, &timeline, own_voice);
    let written = |overlay: &&mut crate::edit::Overlay| {
        overlay.kind == "text" && overlay.text.contains(char::is_alphabetic)
    };

    let mut texts: Vec<String> = said.iter().map(|item| item.text.clone()).collect();
    texts.extend(edit.overlays.iter_mut().filter(written).map(|overlay| overlay.text.clone()));
    if texts.is_empty() {
        bail!("there is nothing to translate yet; write captions or add a voiceover first");
    }
    let from = match wish.from.as_deref().filter(|from| !from.is_empty()) {
        Some(from) => translate::LANGUAGES.iter().find(|(code, ..)| *code == from).map(|(code, ..)| *code),
        None => translate::detect(&texts.join("\n").chars().take(5000).collect::<String>()),
    };
    let from = from.context("the language could not be recognised; choose which one it is in")?;

    let voice = wish.voice.as_deref().filter(|_| !said.is_empty());
    let mut needed = translate::needs(from, &wish.to)?;
    let speaker = voice
        .map(|name| polyglot::VOICES.iter().find(|(known, _)| *known == name).context("there is no such voice"))
        .transpose()?;
    if let Some((_, model)) = speaker {
        needed.extend(&polyglot::MODELS);
        needed.push(model);
    }
    ensure_all(&needed, models, cancel, download)?;

    // Speaking takes most of the time.
    let share = if speaker.is_some() { 0.35 } else { 1.0 };
    let mut unique: Vec<String> = Vec::new();
    for text in &texts {
        if !unique.contains(text) {
            unique.push(text.clone());
        }
    }
    let new = translate::translate(models, from, &wish.to, &unique, cancel, |part| progress(part * share))?;
    let new: HashMap<String, String> = unique.into_iter().zip(new).collect();
    let look_up = |text: &str| new.get(text).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| text.to_string());
    for item in &mut said {
        item.text = look_up(&item.text);
    }
    for overlay in edit.overlays.iter_mut().filter(written) {
        overlay.text = look_up(&overlay.text);
    }

    let mut notices: Vec<String> = Vec::new();
    if let Some((voice_name, model)) = speaker {
        let reckoner = polyglot::Reckoner::load(models)?;
        let style = polyglot::Style::load(models, model)?;
        let lengths = said
            .iter()
            .map(|item| Ok(reckoner.seconds(&style, &item.text, &wish.to, 1.0)? as f64))
            .collect::<Result<Vec<_>>>()?;
        let plan = schedule(&said, &lengths, timeline.duration());
        let requests = said.iter().zip(&plan).map(|(item, (_, speed))| voice::Request {
            text: item.text.clone(),
            voice: voice_name.to_string(),
            speed: *speed,
            language: wish.to.clone(),
        });
        let spoken = voice::narrate(out, models, requests.collect(), cancel, |_| {}, |part| {
            progress(share + part * (1.0 - share))
        })?;
        let late = said.iter().zip(&plan).map(|(item, (start, _))| start - item.start).fold(0.0, f64::max);
        if late > 2.0 {
            notices.push(format!(
                "{language} takes longer to say here, so some lines start up to {late:.0} seconds late. Slow down that part of the video, or shorten the lines."
            ));
        }
        edit.voiceover.clear();
        for ((item, (start, speed)), spoken) in said.iter_mut().zip(plan).zip(spoken) {
            item.start = start;
            item.end = start + spoken.length;
            edit.voiceover.push(Line {
                start: timeline.to_source(start),
                text: item.text.clone(),
                voice: voice_name.to_string(),
                speed,
                language: wish.to.clone(),
                file: Some(spoken.file),
                length: spoken.length,
            });
        }
        if let Some(over) = said.last().map(|item| item.end - timeline.duration()).filter(|over| *over > 0.3) {
            notices.push(format!(
                "The video ends {over:.1} seconds before the last line does. Shorten that line or make the video longer."
            ));
        }
        if edit.audio.muted {
            // Only the new voice should be heard.
            (edit.audio.mic, edit.audio.system, edit.audio.music_volume) = (0.0, 0.0, 0.0);
            edit.audio.muted = false;
        } else if own_voice && !edit.captions.cues.is_empty() {
            *(if has_mic { &mut edit.audio.mic } else { &mut edit.audio.system }) = 0.0;
        }
    }
    if !edit.captions.cues.is_empty() {
        edit.captions.cues = said.iter().flat_map(|item| captions(item, &timeline)).collect();
    }
    edit.name = format!("{} ({language})", display_name(&edit, &crate::cli::id_of(dir)));

    copy(dir, out)?;
    if !notices.is_empty() {
        std::fs::write(out.join(NOTICES_FILE), serde_json::to_vec(&notices)?)?;
    }
    edit.sanitized(length).save(out)?;
    Ok(from)
}

/// Copy a project without its edit. The large files are shared where the disk
/// can do that, so a translation takes hardly any room.
fn copy(dir: &Path, out: &Path) -> Result<()> {
    let mut found = 0;
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let skip = name == EDIT_FILE
            || name == NOTICES_FILE
            || name.starts_with(['.', ' '])
            || name.starts_with("spoken-")
            || name.starts_with("preview-");
        let target = out.join(&name);
        if skip || !entry.path().is_file() || target.exists() {
            continue;
        }
        // Recordings are never changed once made; the small files might be.
        let recording = [".mp4", ".wav", ".flac", ".mkv"].iter().any(|end| name.ends_with(end));
        if !recording || std::fs::hard_link(entry.path(), &target).is_err() {
            std::fs::copy(entry.path(), &target).with_context(|| format!("{name} could not be copied"))?;
        }
        found += 1;
    }
    ensure!(found > 0, "the recording is empty");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Clip;

    fn cue(start: f64, end: f64, text: &str) -> Cue {
        Cue { start, end, text: text.into() }
    }

    fn item(start: f64, end: f64, text: &str) -> Said {
        Said { start, end, text: text.into() }
    }

    fn edit() -> Edit {
        let mut edit = Edit::default();
        edit.clips = vec![Clip { start: 0.0, end: 4.0, ..Clip::default() }, Clip { start: 6.0, end: 12.0, ..Clip::default() }];
        edit.captions.cues =
            vec![cue(0.5, 1.5, "Click the"), cue(1.6, 2.5, "button."), cue(4.5, 5.5, "Cut away."), cue(7.0, 8.0, "Done!")];
        edit
    }

    #[test]
    fn captions_become_sentences_on_the_finished_timeline() {
        let edit = edit();
        let timeline = Timeline::new(&edit.clips);
        assert_eq!(said(&edit, &timeline, true), [item(0.5, 2.5, "Click the button."), item(5.0, 6.0, "Done!")]);
    }

    #[test]
    fn a_replaced_voice_is_not_said_twice() {
        let mut edit = edit();
        edit.voiceover.push(Line { start: 7.0, text: "Typed".into(), length: 1.0, ..Line::default() });
        let timeline = Timeline::new(&edit.clips);
        assert_eq!(said(&edit, &timeline, false), [item(5.0, 6.0, "Typed")]);
        assert_eq!(said(&edit, &timeline, true).len(), 3);
    }

    #[test]
    fn long_lines_hurry_and_then_wait_for_each_other() {
        let lines = [item(0.0, 2.0, "a"), item(2.0, 4.0, "b"), item(10.0, 11.0, "c")];
        let plan = schedule(&lines, &[2.0, 4.0, 1.0], 12.0);
        assert_eq!(plan[0], (0.0, 1.09));
        // The first is done in time, and there is room after the second.
        assert_eq!((plan[1], plan[2]), ((2.0, 1.0), (10.0, 1.0)));

        let plan = schedule(&lines, &[5.0, 1.0, 1.0], 12.0);
        assert_eq!(plan[0].1, HURRY);
        assert!((plan[1].0 - 4.15).abs() < 1e-9);
        assert_eq!(plan[2].0, 10.0);
    }

    #[test]
    fn captions_share_the_time_and_stop_with_the_video() {
        let timeline = Timeline::new(&edit().clips);
        let text = "Haga clic en el botón para añadir un cliente nuevo y abrir la configuración. Listo.";
        let cues = captions(&item(1.0, 9.0, text), &timeline);
        assert_eq!(cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" "), text);
        assert!(cues.iter().all(|c| c.text.chars().count() <= CAPTION && c.end > c.start));
        assert!(cues.iter().all(|c| c.text == "Listo." || c.text.chars().count() > 12), "{cues:?}");
        assert_eq!((cues[0].start, cues.last().unwrap().end), (1.0, 11.0));
        assert!(captions(&item(10.5, 12.0, "Tarde"), &timeline).is_empty());
    }
}
