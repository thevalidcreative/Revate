//! Lining recorded audio up with the video.

use std::path::Path;

use anyhow::{Context, Result};
use hound::{WavReader, WavSpec, WavWriter};

/// One recorded piece and where it belongs on the finished timeline.
pub struct Piece<'a> {
    pub path: &'a Path,
    /// Audio start minus video start for this segment, in seconds.
    pub offset: f64,
    /// How long the segment's video is, in seconds.
    pub duration: f64,
}

/// Join pieces into one 16-bit WAV that is exactly as long as the video.
/// Each piece is trimmed or padded, so an error in one never shifts the next.
pub fn assemble(pieces: &[Piece], output: &Path) -> Result<()> {
    let first = pieces.first().context("no audio to assemble")?;
    let spec = WavReader::open(first.path)?.spec();
    let out_spec = WavSpec {
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
        ..spec
    };
    let channels = spec.channels as i64;
    let mut writer = WavWriter::create(output, out_spec)?;
    for piece in pieces {
        let total = (piece.duration * spec.sample_rate as f64).round() as i64;
        let shift = (piece.offset * spec.sample_rate as f64).round() as i64;
        let mut written = 0i64;
        for _ in 0..shift.clamp(0, total) * channels {
            writer.write_sample(0i16)?;
        }
        written += shift.clamp(0, total);

        let mut reader = WavReader::open(piece.path)?;
        let matches = reader.spec().channels == spec.channels
            && reader.spec().sample_rate == spec.sample_rate;
        if matches {
            let skip = (-shift).max(0) * channels;
            let want = ((total - written) * channels).max(0);
            let mut copied = 0i64;
            for sample in reader.samples::<f32>().skip(skip as usize).take(want as usize) {
                let Ok(sample) = sample else { break };
                writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
                copied += 1;
            }
            // Keep channels aligned even if the file ends mid-frame.
            while copied % channels != 0 {
                writer.write_sample(0i16)?;
                copied += 1;
            }
            written += copied / channels;
        }
        for _ in 0..(total - written).max(0) * channels {
            writer.write_sample(0i16)?;
        }
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_are_padded_and_trimmed_onto_the_timeline() {
        let dir = std::env::temp_dir().join(format!("revate-track-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = WavSpec {
            channels: 1,
            sample_rate: 1000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let source = dir.join("in.wav");
        let mut w = WavWriter::create(&source, spec).unwrap();
        for _ in 0..1000 {
            w.write_sample(0.5f32).unwrap();
        }
        w.finalize().unwrap();

        let out = dir.join("out.wav");
        // Starts 100 ms late, then 200 ms early.
        assemble(
            &[
                Piece { path: &source, offset: 0.1, duration: 0.5 },
                Piece { path: &source, offset: -0.2, duration: 1.0 },
            ],
            &out,
        )
        .unwrap();
        let samples: Vec<i16> = WavReader::open(&out).unwrap().samples().map(|s| s.unwrap()).collect();
        assert_eq!(samples.len(), 1500);
        assert_eq!(samples[99], 0);
        assert!(samples[100] > 16_000 && samples[1299] > 16_000);
        assert_eq!(samples[1300], 0);
        std::fs::remove_dir_all(dir).ok();
    }
}
