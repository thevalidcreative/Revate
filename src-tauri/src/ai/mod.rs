//! Assistants that run entirely on this computer.
//!
//! Nothing recorded ever leaves the machine. The only network use is fetching a
//! model once, from a pinned address, checked against a known fingerprint.

pub mod activity;
pub mod pairs;
pub mod person;
pub mod polyglot;
pub mod reader;
pub mod secrets;
pub mod speech;
pub mod translate;
pub mod voice;
pub mod words;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

/// A downloadable model file.
#[derive(Debug, Clone, Copy)]
pub struct Model {
    pub file: &'static str,
    url: &'static str,
    pub bytes: u64,
    sha256: &'static str,
}

macro_rules! whisper {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/",
            $file
        )
    };
}

macro_rules! ocr {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/robertknight/ocrs/resolve/df0edd170279ab971b53e094c627255a87e1a503/",
            $file
        )
    };
}

pub const SPEECH_FAST: Model = Model {
    file: "ggml-tiny.bin",
    url: whisper!("ggml-tiny.bin"),
    bytes: 77_691_713,
    sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
};
pub const SPEECH_BALANCED: Model = Model {
    file: "ggml-base.bin",
    url: whisper!("ggml-base.bin"),
    bytes: 147_951_465,
    sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
};
pub const SPEECH_BEST: Model = Model {
    file: "ggml-large-v3-turbo-q5_0.bin",
    url: whisper!("ggml-large-v3-turbo-q5_0.bin"),
    bytes: 574_041_195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};
pub const TEXT_FINDER: Model = Model {
    file: "text-detection-ssfbcj81.rten",
    url: ocr!("text-detection-ssfbcj81.rten"),
    bytes: 2_523_564,
    sha256: "614aafabf27c94d386f7aa036c967c2e47e4b9938fa11531ca8f5698c1ca4c36",
};
pub const TEXT_READER: Model = Model {
    file: "text-rec-checkpoint-s52qdbqt.rten",
    url: ocr!("text-rec-checkpoint-s52qdbqt.rten"),
    bytes: 9_716_444,
    sha256: "606d9a0414c6b73c99df75b707c11c70d1c8b12e1d4f900922e185fc37bfca65",
};

/// The model's path, downloading it first if needed. `progress` receives 0–1.
pub fn ensure(model: &Model, folder: &Path, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<PathBuf> {
    let path = folder.join(model.file);
    if path.metadata().is_ok_and(|m| m.len() == model.bytes) {
        return Ok(path);
    }
    std::fs::create_dir_all(folder)?;
    let temp = folder.join(format!("{}.part", model.file));
    let mut response = ureq::get(model.url)
        .call()
        .context("the model could not be downloaded; check the internet connection")?;
    let mut body = response.body_mut().with_config().limit(model.bytes + 1).reader();
    let mut file = std::fs::File::create(&temp)?;
    let mut digest = Sha256::new();
    let mut done = 0u64;
    let mut chunk = vec![0u8; 1 << 17];
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            std::fs::remove_file(&temp).ok();
            bail!("cancelled");
        }
        let n = body.read(&mut chunk).context("the download was interrupted")?;
        if n == 0 {
            break;
        }
        digest.update(&chunk[..n]);
        file.write_all(&chunk[..n])?;
        done += n as u64;
        progress(done as f64 / model.bytes as f64);
    }
    drop(file);
    let hash: String = digest.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if hash != model.sha256 {
        std::fs::remove_file(&temp).ok();
        bail!("the downloaded model was damaged; please try again");
    }
    std::fs::rename(&temp, &path)?;
    Ok(path)
}

/// Get several models, skipping any that are there already or named twice.
pub fn ensure_all(models: &[&Model], folder: &Path, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<()> {
    let mut missing: Vec<&Model> = Vec::new();
    for model in models {
        let there = folder.join(model.file).metadata().is_ok_and(|m| m.len() == model.bytes);
        if !there && !missing.iter().any(|m| m.file == model.file) {
            missing.push(model);
        }
    }
    let total = missing.iter().map(|m| m.bytes).sum::<u64>() as f64;
    let mut done = 0;
    for model in missing {
        ensure(model, folder, cancel, |part| progress((done as f64 + part * model.bytes as f64) / total))?;
        done += model.bytes;
    }
    Ok(())
}
