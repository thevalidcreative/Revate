//! Finding passwords, keys and personal details on screen, to hide them.
//!
//! The recording is read twice a second with on-device text recognition. This
//! is an assistant, not a guarantee: the editor asks the user to look over the
//! result, and says so.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use anyhow::{bail, Result};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use regex::Regex;

use crate::edit::Overlay;
use crate::media::FrameSource;
use crate::render::image::Image;

const STEP: f64 = 0.5;

/// What to look for.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Wanted {
    pub keys: bool,
    pub emails: bool,
    pub cards: bool,
}

impl Default for Wanted {
    fn default() -> Self {
        Self { keys: true, emails: true, cards: true }
    }
}

struct Patterns {
    keys: Vec<Regex>,
    token: Regex,
    email: Regex,
    card: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let compile = |text: &str| Regex::new(text).expect("built-in pattern");
        Patterns {
            keys: vec![
                compile(r"(?i)\b(sk|pk|rk)[_\- ]?(live|test|proj|ant)[_\- ]?[A-Za-z0-9_\- ]{8,}"),
                compile(r"(?i)\b(ghp|gho|ghs|github_pat|glpat|xox[abps])[_\-][A-Za-z0-9_\-]{8,}"),
                compile(r"\b(AKIA|ASIA)[A-Z0-9]{12,}"),
                compile(r"\bAIza[A-Za-z0-9_\-]{20,}"),
                compile(r"\beyJ[A-Za-z0-9_\-]{8,}[A-Za-z0-9_\-.]*"),
                compile(r"(?i)(password|passwd|pwd|secret|token|api[_ ]?key|access[_ ]?key)\s*[:=]\s*\S.*"),
                compile(r"(?i)(secret|api[_ ]?key|access[_ ]?key)\s+[A-Za-z0-9_\-]*\d[A-Za-z0-9_\-]{5,}"),
                compile(r"(?i)-----BEGIN [A-Z ]*PRIVATE KEY.*"),
            ],
            token: compile(r"[A-Za-z0-9_\-+/=]{14,}"),
            // The dot is easily misread, so it is not required.
            email: compile(r"[A-Za-z0-9._%+\-]+\s?@\s?[A-Za-z0-9.\-]{4,}"),
            card: compile(r"\b(?:\d[ \-]?){13,19}\b"),
        }
    })
}

/// The check digit every real card number satisfies.
fn luhn(text: &str) -> bool {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| if i % 2 == 1 { let d = d * 2; if d > 9 { d - 9 } else { d } } else { *d })
        .sum();
    (13..=19).contains(&digits.len()) && sum.is_multiple_of(10)
}

/// Keys mix digits with letters in both cases, or are long; words do neither.
/// The limits are low because text recognition tends to drop characters.
fn looks_random(text: &str) -> bool {
    let count = |test: fn(&char) -> bool| text.chars().filter(test).count();
    let digits = count(char::is_ascii_digit);
    let (upper, lower) = (count(char::is_ascii_uppercase), count(char::is_ascii_lowercase));
    (digits >= 2 && upper >= 2 && lower >= 2) || (text.len() >= 20 && digits >= 4 && upper + lower >= 4)
}

/// Character ranges of `line` that should not be shown.
pub fn sensitive_ranges(line: &str, wanted: Wanted) -> Vec<(usize, usize)> {
    let p = patterns();
    let mut found: Vec<(usize, usize)> = Vec::new();
    if wanted.keys {
        found.extend(p.keys.iter().flat_map(|r| r.find_iter(line)).map(|m| (m.start(), m.end())));
        let random = p.token.find_iter(line).filter(|m| looks_random(m.as_str()));
        found.extend(random.map(|m| (m.start(), m.end())));
    }
    if wanted.emails {
        found.extend(p.email.find_iter(line).map(|m| (m.start(), m.end())));
    }
    if wanted.cards {
        let cards = p.card.find_iter(line).filter(|m| luhn(m.as_str()));
        found.extend(cards.map(|m| (m.start(), m.end())));
    }
    // Bytes to characters, since boxes are per character.
    let chars = |byte: usize| line[..byte].chars().count();
    let mut found: Vec<_> = found.into_iter().map(|(a, b)| (chars(a), chars(b))).collect();
    found.sort_unstable();
    found.dedup();
    found
}

type Area = [f64; 4];

fn read(engine: &OcrEngine, image: &Image, wanted: Wanted) -> Result<Vec<Area>> {
    let rgb: Vec<u8> = image.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let input = engine.prepare_input(ImageSource::from_bytes(&rgb, (image.width, image.height))?)?;
    let words = engine.detect_words(&input)?;
    let lines = engine.find_text_lines(&input, &words);
    let mut areas = Vec::new();
    for line in engine.recognize_text(&input, &lines)?.iter().flatten() {
        let text = line.to_string();
        for (from, to) in sensitive_ranges(&text, wanted) {
            let boxes = line.chars().iter().skip(from).take(to - from).map(|c| c.rect);
            let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for b in boxes {
                area = [
                    area[0].min(b.left() as f64),
                    area[1].min(b.top() as f64),
                    area[2].max(b.right() as f64),
                    area[3].max(b.bottom() as f64),
                ];
            }
            if area[0] < area[2] {
                // A generous margin: a sliver of a letter can give it away.
                let pad = (area[3] - area[1]) * 0.35;
                let (w, h) = (image.width as f64, image.height as f64);
                areas.push([
                    ((area[0] - pad) / w).max(0.0),
                    ((area[1] - pad) / h).max(0.0),
                    ((area[2] + pad) / w).min(1.0),
                    ((area[3] + pad) / h).min(1.0),
                ]);
            }
        }
    }
    Ok(areas)
}

fn overlap(a: &Area, b: &Area) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn same_place(a: &Area, b: &Area) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.012)
}

fn similar(a: &Image, b: &Image) -> bool {
    let changed = a
        .data
        .chunks_exact(16)
        .zip(b.data.chunks_exact(16))
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 24 || a[1].abs_diff(b[1]) > 24)
        .count();
    changed < a.data.len() / 16 / 2000
}

/// Scan a recording and return a cover for everything found.
pub fn scan(
    finder: &Path,
    reader: &Path,
    video: &Path,
    wanted: Wanted,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<Vec<Overlay>> {
    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(rten::Model::load_file(finder)?),
        recognition_model: Some(rten::Model::load_file(reader)?),
        ..Default::default()
    })?;
    let mut frames = FrameSource::open(video, Some(1920), 1.0 / STEP)?;
    let duration = frames.duration();
    let count = (duration / STEP).ceil().max(1.0) as usize;
    let mut last: Option<(Image, Vec<Area>)> = None;
    let mut covers: Vec<(Area, f64, f64)> = Vec::new();
    for i in 0..count {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let t = i as f64 * STEP;
        let frame = frames.at(t)?;
        // Text recognition is slow; most frames of a screen recording repeat.
        let areas = match &last {
            Some((image, areas)) if similar(image, frame) => areas.clone(),
            _ => {
                let areas = read(&engine, frame, wanted)?;
                last = Some((frame.clone(), areas.clone()));
                areas
            }
        };
        for area in areas {
            // Cover the time around each sighting too.
            let (from, to) = ((t - STEP).max(0.0), (t + 2.0 * STEP).min(duration));
            match covers.iter_mut().find(|(a, _, end)| same_place(a, &area) && *end >= from) {
                Some(cover) => cover.2 = to,
                None => covers.push((area, from, to)),
            }
        }
        progress((i + 1) as f64 / count as f64);
    }
    // Two patterns can match the same text.
    let mut kept: Vec<(Area, f64, f64)> = Vec::new();
    for (area, from, to) in covers {
        match kept.iter_mut().find(|(a, f, t)| overlap(a, &area) && *f == from && *t == to) {
            Some((a, _, _)) => {
                *a = [a[0].min(area[0]), a[1].min(area[1]), a[2].max(area[2]), a[3].max(area[3])]
            }
            None => kept.push((area, from, to)),
        }
    }
    Ok(kept
        .into_iter()
        .map(|([x0, y0, x1, y1], start, end)| Overlay {
            kind: "hide".into(),
            start,
            end,
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
            source: "secret".into(),
            ..Overlay::default()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(line: &str) -> Vec<String> {
        sensitive_ranges(line, Wanted::default())
            .into_iter()
            .map(|(a, b)| line.chars().skip(a).take(b - a).collect())
            .collect()
    }

    #[test]
    fn secrets_are_found_and_ordinary_text_is_left_alone() {
        assert!(!hits("API key sk_live_51HxTq9ZbC3vJ8mKpLw2").is_empty());
        assert!(!hits("password: hunter2").is_empty());
        // As a real text recogniser read that same first key.
        assert!(hits("APIkey skiv_51x9ZCvmkpLw").iter().any(|h| h.contains("skiv_51x9ZCvmkpLw")));
        assert_eq!(hits("Mail ada@example.com now"), vec!["ada@example.com"]);
        assert_eq!(hits("Card 4242 4242 4242 4242 ok").len(), 1);
        assert!(hits("Card 4242 4242 4242 4243 ok").is_empty());
        for line in ["Open the dashboard and add a customer", "Total: 1,204,399 rows in 2026", "internationalization-support"] {
            assert!(hits(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn ranges_count_characters_not_bytes() {
        assert_eq!(sensitive_ranges("é a@b.co", Wanted::default()), vec![(2, 8)]);
    }
}
