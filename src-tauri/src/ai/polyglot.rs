//! Voices that speak many languages, for text as it is written.
//!
//! Supertonic by Supertone. It starts from noise and shapes it into speech over
//! a few steps.

use std::path::Path;

use anyhow::{Context, Result};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use unicode_normalization::UnicodeNormalization;

use super::{translate, Model};

/// Samples per second the model gives.
pub const RATE: u32 = 44_100;
/// How many samples one place in the sound's plan stands for.
const PLACE: usize = 512 * 6;
const DEPTH: usize = 24 * 6;
/// More steps sound cleaner and take longer.
const STEPS: usize = 8;
/// The voices are a little slow by nature.
const PACE: f32 = 1.05;
/// Longest piece spoken in one go, in characters.
const LONGEST: usize = 280;
/// Between pieces, in seconds.
const PAUSE: f32 = 0.25;

/// Languages the voices speak.
pub const LANGUAGES: [&str; 31] = [
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it", "lt",
    "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

macro_rules! supertonic {
    ($file:literal, $path:literal, $bytes:literal, $sha256:literal) => {
        Model {
            file: concat!("supertonic-3-", $file),
            url: concat!(
                "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/",
                $path,
                $file
            ),
            bytes: $bytes,
            sha256: $sha256,
        }
    };
}

pub const LENGTHS: Model = supertonic!("duration_predictor.onnx", "onnx/", 3_700_147, "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db");
pub const LETTERS: Model = supertonic!("unicode_indexer.json", "onnx/", 277_676, "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f");
const READER: Model = supertonic!("text_encoder.onnx", "onnx/", 36_416_150, "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff");
const SHAPER: Model = supertonic!("vector_estimator.onnx", "onnx/", 256_534_781, "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c");
const SOUNDER: Model = supertonic!("vocoder.onnx", "onnx/", 101_424_195, "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba");
pub const MODELS: [Model; 5] = [LENGTHS, LETTERS, READER, SHAPER, SOUNDER];

pub const VOICES: [(&str, Model); 10] = [
    ("woman1", supertonic!("F1.json", "voice_styles/", 292_046, "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2")),
    ("woman2", supertonic!("F2.json", "voice_styles/", 292_423, "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6")),
    ("woman3", supertonic!("F3.json", "voice_styles/", 290_794, "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab")),
    ("woman4", supertonic!("F4.json", "voice_styles/", 291_808, "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b")),
    ("woman5", supertonic!("F5.json", "voice_styles/", 291_479, "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d")),
    ("man1", supertonic!("M1.json", "voice_styles/", 291_748, "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b")),
    ("man2", supertonic!("M2.json", "voice_styles/", 292_055, "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50")),
    ("man3", supertonic!("M3.json", "voice_styles/", 290_198, "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b")),
    ("man4", supertonic!("M4.json", "voice_styles/", 291_522, "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303")),
    ("man5", supertonic!("M5.json", "voice_styles/", 291_469, "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2")),
];

/// How a voice sounds, and how it paces.
pub struct Style {
    sound: Tensor<f32>,
    pace: Tensor<f32>,
}

impl Style {
    pub fn load(models: &Path, voice: &Model) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct Part {
            dims: Vec<usize>,
            data: Vec<Vec<Vec<f32>>>,
        }
        #[derive(serde::Deserialize)]
        struct File {
            style_ttl: Part,
            style_dp: Part,
        }
        let file: File = serde_json::from_slice(&std::fs::read(models.join(voice.file))?)?;
        let tensor = |part: Part| Tensor::from_data(&part.dims, part.data.concat().concat());
        Ok(Self { sound: tensor(file.style_ttl), pace: tensor(file.style_dp) })
    }
}

/// Tells how long text takes to say, which is quick to find out.
pub struct Reckoner {
    model: rten::Model,
    letters: Vec<i32>,
}

impl Reckoner {
    pub fn load(models: &Path) -> Result<Self> {
        Ok(Self {
            model: open(models, &LENGTHS)?,
            letters: serde_json::from_slice(&std::fs::read(models.join(LETTERS.file))?)?,
        })
    }

    /// Seconds for all of a text.
    pub fn seconds(&self, style: &Style, text: &str, language: &str, speed: f32) -> Result<f32> {
        let pieces = pieces(text);
        let mut total = PAUSE * pieces.len().saturating_sub(1) as f32;
        for piece in &pieces {
            total += self.piece(style, &self.ids(piece, language), speed)?;
        }
        Ok(total)
    }

    fn ids(&self, text: &str, language: &str) -> Vec<i32> {
        format!("<{language}>{text}</{language}>")
            .chars()
            .map(|c| self.letters.get(c as usize).copied().unwrap_or(-1))
            .filter(|id| *id >= 0)
            .collect()
    }

    fn piece(&self, style: &Style, ids: &[i32], speed: f32) -> Result<f32> {
        let model = &self.model;
        let (text, mask) = text(ids);
        let inputs = vec![
            (model.node_id("text_ids")?, text.view().into()),
            (model.node_id("style_dp")?, style.pace.view().into()),
            (model.node_id("text_mask")?, mask.view().into()),
        ];
        Ok(run(model, inputs)?.to_vec().first().copied().context("no length")? / (PACE * speed))
    }
}

pub struct Speaker {
    reckoner: Reckoner,
    reader: rten::Model,
    shaper: rten::Model,
    sounder: rten::Model,
}

impl Speaker {
    pub fn load(models: &Path) -> Result<Self> {
        Ok(Self {
            reckoner: Reckoner::load(models)?,
            reader: open(models, &READER)?,
            shaper: open(models, &SHAPER)?,
            sounder: open(models, &SOUNDER)?,
        })
    }

    /// One of the `pieces` of a text, as sound.
    pub fn say(&self, style: &Style, piece: &str, language: &str, speed: f32) -> Result<Vec<f32>> {
        let ids = self.reckoner.ids(piece, language);
        let seconds = self.reckoner.piece(style, &ids, speed)?;
        let (text, text_mask) = text(&ids);
        let reader = &self.reader;
        let meaning = run(
            reader,
            vec![
                (reader.node_id("text_ids")?, text.view().into()),
                (reader.node_id("style_ttl")?, style.sound.view().into()),
                (reader.node_id("text_mask")?, text_mask.view().into()),
            ],
        )?;
        let samples = (seconds * RATE as f32) as usize;
        let places = samples.div_ceil(PLACE).max(1);
        let mut sound = Tensor::from_data(&[1, DEPTH, places], noise(DEPTH * places));
        let mask = NdTensor::from_data([1, 1, places], vec![1f32; places]);
        let total = NdTensor::from_data([1], vec![STEPS as f32]);
        let shaper = &self.shaper;
        for step in 0..STEPS {
            let step = NdTensor::from_data([1], vec![step as f32]);
            sound = run(
                shaper,
                vec![
                    (shaper.node_id("noisy_latent")?, sound.view().into()),
                    (shaper.node_id("text_emb")?, meaning.view().into()),
                    (shaper.node_id("style_ttl")?, style.sound.view().into()),
                    (shaper.node_id("text_mask")?, text_mask.view().into()),
                    (shaper.node_id("latent_mask")?, mask.view().into()),
                    (shaper.node_id("current_step")?, step.view().into()),
                    (shaper.node_id("total_step")?, total.view().into()),
                ],
            )?;
        }
        let mut out = run(&self.sounder, vec![(self.sounder.node_id("latent")?, sound.view().into())])?.to_vec();
        out.truncate(samples);
        Ok(out)
    }

    pub fn pause() -> Vec<f32> {
        vec![0.0; (PAUSE * RATE as f32) as usize]
    }
}

fn open(models: &Path, model: &Model) -> Result<rten::Model> {
    rten::Model::load_file(models.join(model.file)).context("the voice could not be loaded")
}

fn run(model: &rten::Model, inputs: Vec<(rten::NodeId, rten::ValueOrView)>) -> Result<Tensor<f32>> {
    Ok(model.run(inputs, model.output_ids(), None)?.swap_remove(0).try_into()?)
}

fn text(ids: &[i32]) -> (NdTensor<i32, 2>, NdTensor<f32, 3>) {
    let count = ids.len();
    (NdTensor::from_data([1, count], ids.to_vec()), NdTensor::from_data([1, 1, count], vec![1.0; count]))
}

/// The same every time, so the same words always sound the same.
fn noise(count: usize) -> Vec<f32> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    (0..count)
        .map(|_| ((-2.0 * random().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * random()).cos()) as f32)
        .collect()
}

/// Text cleaned up and cut where the voice can breathe.
pub fn pieces(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for sentence in translate::sentences(text) {
        let sentence = clean(&sentence);
        if !sentence.contains(char::is_alphanumeric) {
            continue;
        }
        let room = |piece: &String, more: &str| piece.chars().count() + more.chars().count() < LONGEST;
        match out.last_mut() {
            // Alone, very short sentences are often misspoken.
            Some(last) if room(last, &sentence) => {
                last.push(' ');
                last.push_str(&sentence);
            }
            _ => {
                // Only endless sentences are cut between words.
                let mut piece = String::new();
                for word in sentence.split(' ') {
                    if !piece.is_empty() && !room(&piece, word) {
                        out.push(std::mem::take(&mut piece));
                    }
                    if !piece.is_empty() {
                        piece.push(' ');
                    }
                    piece.push_str(word);
                }
                out.push(piece);
            }
        }
    }
    out
}

/// Only signs the voices know, taken apart the way they learned them.
fn clean(text: &str) -> String {
    let mut out = String::new();
    for c in text.nfkd() {
        match c {
            '–' | '—' | '‑' => out.push('-'),
            '“' | '”' | '«' | '»' | '„' => out.push('"'),
            '‘' | '’' | '´' | '`' => out.push('\''),
            '_' | '[' | ']' | '|' | '/' | '#' | '→' | '←' | '<' | '>' | '\\' | '*' => out.push(' '),
            '\u{2600}'..='\u{27bf}' | '\u{1f000}'..='\u{1faff}' | '\u{fe0f}' | '©' => {}
            c => out.push(c),
        }
    }
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for sign in [",", ".", "!", "?", ";", ":"] {
        out = out.replace(&format!(" {sign}"), sign);
    }
    if out.ends_with(|c: char| c.is_alphanumeric()) {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cleaned_for_the_voices() {
        assert_eq!(clean("Ouvrez « Fichier » 🎉 / l’onglet"), "Ouvrez \" Fichier \" l'onglet.");
        assert_eq!(clean("Añade"), "An\u{303}ade.");
        assert_eq!(clean("Oui !"), "Oui!");
    }

    #[test]
    fn long_text_is_cut_and_short_sentences_stay_together() {
        assert_eq!(pieces("Hola. Haz clic aquí. ..."), [clean("Hola. Haz clic aquí.")]);
        let long = "palabra ".repeat(100);
        let cut = pieces(&long);
        assert!(cut.len() == 3 && cut.iter().all(|p| p.chars().count() <= LONGEST), "{cut:?}");
        assert!(pieces("...").is_empty());
    }

    #[test]
    fn noise_is_even_and_repeats() {
        let values = noise(20_000);
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let spread = values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32;
        assert!(mean.abs() < 0.03 && (spread - 1.0).abs() < 0.05, "{mean} {spread}");
        assert_eq!(values, noise(20_000));
    }
}
