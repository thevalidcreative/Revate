//! Speaking text aloud, for voiceovers.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, ensure, Context, Result};
use hound::{SampleFormat, WavSpec, WavWriter};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::words::Pronouncer;
use super::Model;

/// Samples per second the model gives, and the files have.
pub const RATE: u32 = 24_000;
/// Numbers that describe a voice, for each length of text.
const STYLE: usize = 256;
const LONGEST_TEXT: usize = 5_000;

macro_rules! kokoro {
    ($($path:literal)+) => {
        concat!(
            "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231/",
            $($path),+
        )
    };
}

macro_rules! misaki {
    ($file:literal) => {
        concat!(
            "https://raw.githubusercontent.com/hexgrad/misaki/fba1236595f2d2bf21d414ba6e57d25256afada3/misaki/data/",
            $file
        )
    };
}

pub const SPEAKER: Model = Model {
    file: "kokoro-82m-v1.0-fp16.onnx",
    url: kokoro!("onnx/model_fp16.onnx"),
    bytes: 163_234_740,
    sha256: "ba4527a874b42b21e35f468c10d326fdff3c7fc8cac1f85e9eb6c0dfc35c334a",
};
pub const DICTIONARY: Model = Model {
    file: "us_gold.json",
    url: misaki!("us_gold.json"),
    bytes: 3_000_469,
    sha256: "dc414872a49a28ae6c141463d502fd945f3b2fde040484fdc47d00cc4612686f",
};
pub const DICTIONARY_MORE: Model = Model {
    file: "us_silver.json",
    url: misaki!("us_silver.json"),
    bytes: 3_099_517,
    sha256: "de8f67be911bb6c659187b4a65fd966b6a30e56350e0f790d763210b053ac475",
};

macro_rules! voice {
    ($name:literal, $file:literal, $sha256:literal) => {
        ($name, Model { file: concat!("voice-", $file), url: kokoro!("voices/" $file), bytes: 522_240, sha256: $sha256 })
    };
}

/// The voices, best first. The first is used when a name is not known.
pub const VOICES: [(&str, Model); 7] = [
    voice!("heart", "af_heart.bin", "d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b"),
    voice!("bella", "af_bella.bin", "f69d836209b78eb8c66e75e3cda491e26ea838a3674257e9d4e5703cbaf55c8b"),
    voice!("sarah", "af_sarah.bin", "4409fbc125afabacc615d94db5398d847006a737b0247d6892b7a9a0007a2f0a"),
    voice!("nicole", "af_nicole.bin", "cd2191ab31b914ed7b318416b0e4440fdf392ddad9106a060819aa600a64f59a"),
    voice!("michael", "am_michael.bin", "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1"),
    voice!("fenrir", "am_fenrir.bin", "c27989f741f7ee34d273a39d8a595cc0837d35f5ced9a29b7cc162614616df43"),
    voice!("puck", "am_puck.bin", "fcf73c989033e9233e0b98713eca600c8c74dcc1614b37009d5450ff4a2274a0"),
];

fn voice(name: &str) -> &'static Model {
    VOICES.iter().find(|(known, _)| *known == name).map_or(&VOICES[0].1, |(_, model)| model)
}

/// The model's number for each sound.
fn token(sound: char) -> Option<i32> {
    const SOUNDS: &str = ";:,.!?—…()“” AIOTWYbdfhijklmnpstuvwzæðŋɐɑɔəɛɜɡɪɹʃʊʌʒʤʧˈˌθᵊᵻ";
    const NUMBERS: [i32; 59] = [
        1, 2, 3, 4, 5, 6, 9, 10, 12, 13, 14, 15, 16, 24, 25, 31, 36, 39, 41, 44, 46, 48, 50, 51, 52, 53, 54, 55, 56,
        58, 61, 62, 63, 64, 65, 68, 72, 81, 112, 70, 69, 76, 83, 86, 87, 92, 102, 123, 131, 135, 138, 147, 82, 133,
        156, 157, 119, 42, 177,
    ];
    SOUNDS.chars().position(|c| c == sound).map(|i| NUMBERS[i])
}

/// Something to say.
#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    pub text: String,
    #[serde(default = "first")]
    pub voice: String,
    #[serde(default = "normal")]
    pub speed: f64,
}

fn first() -> String {
    VOICES[0].0.into()
}

fn normal() -> f64 {
    1.0
}

/// A sound file in the project folder, and its length in seconds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spoken {
    pub file: String,
    pub length: f64,
}

impl Request {
    /// The same words in the same voice always get the same file.
    fn file(&self) -> String {
        let key = format!("1|{}|{:.2}|{}", voice(&self.voice).file, self.speed, self.text.trim());
        let hash: String = Sha256::digest(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
        format!("spoken-{hash}.wav")
    }

    fn check(&mut self) -> Result<()> {
        ensure!(self.text.contains(char::is_alphanumeric), "there is nothing to say; type some words first");
        ensure!(self.text.chars().count() <= LONGEST_TEXT, "that is too long for one line; split it into several");
        self.speed = if self.speed.is_finite() { self.speed.clamp(0.5, 2.0) } else { 1.0 };
        Ok(())
    }
}

fn existing(dir: &Path, file: String) -> Option<Spoken> {
    let sound = hound::WavReader::open(dir.join(&file)).ok()?;
    let length = sound.duration() as f64 / sound.spec().sample_rate as f64;
    (length > 0.0).then_some(Spoken { file, length })
}

/// Speak each request into the project folder, downloading what that needs into
/// `models` first. Both callbacks receive 0–1.
pub fn narrate(
    dir: &Path,
    models: &Path,
    mut requests: Vec<Request>,
    cancel: &AtomicBool,
    mut download: impl FnMut(f64),
    mut progress: impl FnMut(f64),
) -> Result<Vec<Spoken>> {
    for request in &mut requests {
        request.check()?;
    }
    let missing: Vec<&Request> = requests.iter().filter(|r| existing(dir, r.file()).is_none()).collect();
    if !missing.is_empty() {
        let mut needed = vec![&SPEAKER, &DICTIONARY, &DICTIONARY_MORE];
        for request in &missing {
            let model = voice(&request.voice);
            if !needed.iter().any(|m| m.file == model.file) {
                needed.push(model);
            }
        }
        let total: u64 = needed.iter().map(|m| m.bytes).sum();
        let mut done = 0;
        for model in &needed {
            super::ensure(model, models, cancel, |part| {
                download((done as f64 + part * model.bytes as f64) / total as f64)
            })?;
            done += model.bytes;
        }
        progress(0.0);

        let path = |model: &Model| models.join(model.file);
        let pronouncer = Pronouncer::load(&[&path(&DICTIONARY), &path(&DICTIONARY_MORE)])?;
        let speaker = rten::Model::load_file(path(&SPEAKER)).context("the voice could not be loaded")?;
        let jobs: Vec<Vec<String>> = missing.iter().map(|r| pronouncer.pronounce(&r.text)).collect();
        let total = jobs.iter().flatten().map(String::len).sum::<usize>().max(1);
        let mut done = 0;
        for (request, pieces) in missing.iter().zip(&jobs) {
            let style = style(&path(voice(&request.voice)))?;
            let mut sound = Vec::new();
            for piece in pieces {
                if cancel.load(Ordering::Relaxed) {
                    bail!("cancelled");
                }
                sound.extend(say(&speaker, &style, piece, request.speed as f32)?);
                done += piece.len();
                progress(done as f64 / total as f64);
            }
            save(&dir.join(request.file()), finish(sound)?)?;
        }
    }
    requests
        .iter()
        .map(|request| existing(dir, request.file()).context("the voiceover could not be saved"))
        .collect()
}

fn style(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).context("the voice could not be loaded")?;
    Ok(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

fn say(model: &rten::Model, styles: &[f32], sounds: &str, speed: f32) -> Result<Vec<f32>> {
    let mut tokens = vec![0];
    tokens.extend(sounds.chars().filter_map(token));
    tokens.push(0);
    // Each voice has a style for every length, so short lines are not rushed.
    let row = (tokens.len() - 2).min(styles.len() / STYLE - 1);
    let style = NdTensor::from_data([1, STYLE], styles[row * STYLE..(row + 1) * STYLE].to_vec());
    let tokens = NdTensor::from_data([1, tokens.len()], tokens);
    let speed = NdTensor::from_data([1], vec![speed]);
    let inputs = vec![
        (model.node_id("input_ids")?, tokens.view().into()),
        (model.node_id("style")?, style.view().into()),
        (model.node_id("speed")?, speed.view().into()),
    ];
    let mut outputs = model.run(inputs, model.output_ids(), None)?;
    let sound: Tensor<f32> = outputs.swap_remove(0).try_into()?;
    Ok(sound.to_vec())
}

/// Trim the silence around speech and bring it to an even loudness.
fn finish(sound: Vec<f32>) -> Result<Vec<f32>> {
    let loud = |v: &f32| v.abs() > 0.01;
    let room = RATE as usize / 20;
    let (Some(first), Some(last)) = (sound.iter().position(loud), sound.iter().rposition(loud)) else {
        bail!("nothing could be said from that text");
    };
    let sound = &sound[first.saturating_sub(room)..(last + room).min(sound.len())];
    let spoken: Vec<f32> = sound.iter().copied().filter(|v| loud(v)).collect();
    let level = (spoken.iter().map(|v| v * v).sum::<f32>() / spoken.len() as f32).sqrt();
    let peak = spoken.iter().fold(0f32, |peak, v| peak.max(v.abs()));
    let gain = (0.14 / level).min(0.9 / peak);
    Ok(sound.iter().map(|v| v * gain).collect())
}

fn save(path: &Path, sound: Vec<f32>) -> Result<()> {
    let temp = path.with_extension("part.wav");
    let spec = WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: SampleFormat::Int };
    let mut writer = WavWriter::create(&temp, spec)?;
    for value in sound {
        writer.write_sample((value.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str, voice: &str, speed: f64) -> Request {
        Request { text: text.into(), voice: voice.into(), speed }
    }

    #[test]
    fn files_are_reused_only_for_the_same_words_and_voice() {
        let file = request("Hello", "heart", 1.0).file();
        assert_eq!(file, request(" Hello ", "heart", 1.0).file());
        assert_ne!(file, request("Hello!", "heart", 1.0).file());
        assert_ne!(file, request("Hello", "puck", 1.0).file());
        assert_ne!(file, request("Hello", "heart", 1.2).file());
    }

    #[test]
    fn every_sound_has_a_number() {
        assert_eq!((token(';'), token(' '), token('ᵻ'), token('ʤ')), (Some(1), Some(16), Some(177), Some(82)));
        assert_eq!(token('T'), Some(36));
        assert_eq!(token('ˈ'), Some(156));
        assert_eq!(token('Q'), None);
    }

    #[test]
    fn empty_lines_are_refused() {
        assert!(request("  ...", "heart", 1.0).check().is_err());
        let mut fast = request("Go", "heart", 90.0);
        fast.check().unwrap();
        assert_eq!(fast.speed, 2.0);
    }

    #[test]
    fn silence_is_trimmed_and_loudness_evened() {
        let mut sound = vec![0.0; RATE as usize];
        sound.extend((0..RATE).map(|i| (i as f32 * 0.05).sin() * 0.05));
        sound.extend(vec![0.0; RATE as usize]);
        let done = finish(sound).unwrap();
        assert!((done.len() as f64 / RATE as f64 - 1.1).abs() < 0.02);
        assert!(done.iter().fold(0f32, |p, v| p.max(*v)) > 0.15);
        assert!(finish(vec![0.0; 100]).is_err());
    }
}
