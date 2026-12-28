//! Recording a microphone or the system's own sound to WAV.
//!
//! Microphones go through `cpal` everywhere. System audio uses `cpal`'s
//! loopback on Windows and macOS (14.6 or newer), and the PulseAudio/PipeWire
//! monitor source on Linux, which `cpal` cannot open.
//!
//! Loopback devices deliver *nothing* while the computer is silent. Written as
//! they come, those gaps would pull every later sound forward, so the callback
//! compares what it has written with the clock and fills in the silence.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use hound::{WavSpec, WavWriter};

use crate::capture::process::{CaptureProcess, Captured};
use crate::utils::clock::SharedClock;

/// The id for "whatever the computer is playing".
pub const SYSTEM_DEFAULT: &str = "default";

/// Silence longer than this is treated as a gap rather than callback jitter.
const GAP_SECONDS: f64 = 0.12;

type Writer = WavWriter<std::io::BufWriter<std::fs::File>>;

struct Sink {
    writer: Option<Writer>,
    /// Clock time of the first sample.
    start_ms: Option<f64>,
    samples: u64,
    channels: u16,
    rate: u32,
}

impl Sink {
    fn accept(&mut self, now_ms: f64, count: usize) {
        let per_second = self.rate as f64 * self.channels as f64;
        let block_ms = count as f64 / per_second * 1000.0;
        let start = *self.start_ms.get_or_insert(now_ms - block_ms);
        let expected = ((now_ms - start - block_ms) / 1000.0 * per_second).max(0.0);
        let missing = expected - self.samples as f64;
        if missing > GAP_SECONDS * per_second {
            let frames = (missing / self.channels as f64) as u64;
            if let Some(writer) = &mut self.writer {
                for _ in 0..frames * self.channels as u64 {
                    let _ = writer.write_sample(0.0f32);
                }
            }
            self.samples += frames * self.channels as u64;
        }
        self.samples += count as u64;
    }
}

enum Backend {
    Stream { stop: Arc<AtomicBool>, handle: JoinHandle<Result<Captured>> },
    Process(CaptureProcess),
}

/// A running audio capture.
pub struct AudioCapture {
    backend: Backend,
    level: Arc<AtomicU32>,
}

impl AudioCapture {
    /// Record a microphone; `None` uses the system's default input.
    pub fn microphone(name: Option<&str>, output: &Path, clock: SharedClock) -> Result<Self> {
        Self::stream(name.map(str::to_string), false, output, clock)
    }

    /// Record the computer's own sound.
    pub fn system(id: &str, output: &Path, clock: SharedClock) -> Result<Self> {
        if cfg!(target_os = "linux") {
            let source = match id {
                SYSTEM_DEFAULT => "@DEFAULT_MONITOR@",
                other => other,
            };
            let mut cmd = crate::utils::ffmpeg::ffmpeg();
            cmd.args(["-hide_banner", "-loglevel", "error", "-f", "pulse", "-i", source])
                .args(["-ac", "2", "-ar", "48000", "-c:a", "pcm_f32le"]);
            let process = CaptureProcess::start(cmd, output, clock, Duration::from_secs(5))?;
            return Ok(Self { backend: Backend::Process(process), level: Default::default() });
        }
        let name = (id != SYSTEM_DEFAULT).then(|| id.to_string());
        Self::stream(name, true, output, clock)
    }

    fn stream(name: Option<String>, loopback: bool, output: &Path, clock: SharedClock) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (flag, meter, path) = (stop.clone(), level.clone(), output.to_path_buf());
        // cpal streams cannot move between threads, so one thread owns it all.
        let handle = std::thread::spawn(move || {
            run_stream(name, loopback, path, clock, flag, meter, ready_tx)
        });
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { backend: Backend::Stream { stop, handle }, level }),
            Ok(Err(message)) => Err(anyhow!(message)),
            Err(_) => Err(anyhow!("the audio thread stopped unexpectedly")),
        }
    }

    /// Peak level since the last call, 0–1. Zero where it is not measured.
    pub fn take_level(&self) -> f32 {
        f32::from_bits(self.level.swap(0, Ordering::Relaxed)).min(1.0)
    }

    pub fn stop(self) -> Result<Captured> {
        match self.backend {
            Backend::Process(process) => process.stop(),
            Backend::Stream { stop, handle } => {
                stop.store(true, Ordering::SeqCst);
                handle.join().map_err(|_| anyhow!("the audio thread crashed"))?
            }
        }
    }
}

fn device_label(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// Names of the available microphones.
pub fn microphones() -> Result<Vec<String>> {
    let mut names = Vec::new();
    for device in cpal::default_host().input_devices().context("could not list microphones")? {
        // ALSA offers dozens of plug-in aliases that cannot actually record.
        if device.default_input_config().is_err() {
            continue;
        }
        if let Some(name) = device_label(&device) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    Ok(names)
}

/// Sources that carry the computer's own sound, as `(id, label)`.
pub fn system_sources() -> Vec<(String, String)> {
    let mut out = vec![(SYSTEM_DEFAULT.to_string(), "Computer audio".to_string())];
    if cfg!(target_os = "linux") {
        let listed = std::process::Command::new("pactl").args(["list", "short", "sources"]).output();
        let Ok(listed) = listed else { return out };
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            if let Some(name) = line.split('\t').nth(1).filter(|n| n.ends_with(".monitor")) {
                out.push((name.to_string(), name.trim_end_matches(".monitor").to_string()));
            }
        }
    } else if let Ok(devices) = cpal::default_host().output_devices() {
        out.extend(devices.filter_map(|d| device_label(&d)).map(|n| (n.clone(), n)));
    }
    out
}

fn run_stream(
    name: Option<String>,
    loopback: bool,
    path: PathBuf,
    clock: SharedClock,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    ready: Sender<Result<(), String>>,
) -> Result<Captured> {
    let (stream, sink) = match open(name, loopback, &path, clock.clone(), level) {
        Ok(opened) => opened,
        Err(error) => {
            let _ = ready.send(Err(format!("{error:#}")));
            return Err(error);
        }
    };
    let opened_at = clock.now_ms();
    let _ = ready.send(Ok(()));
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    let mut sink = sink.lock().unwrap();
    if let Some(writer) = sink.writer.take() {
        writer.finalize().context("could not finish the audio file")?;
    }
    Ok(Captured { path, start_ms: sink.start_ms.unwrap_or(opened_at) })
}

fn open(
    name: Option<String>,
    loopback: bool,
    path: &Path,
    clock: SharedClock,
    level: Arc<AtomicU32>,
) -> Result<(cpal::Stream, Arc<Mutex<Sink>>)> {
    let host = cpal::default_host();
    let device = match (&name, loopback) {
        (None, false) => host.default_input_device().context("no microphone was found")?,
        (None, true) => host.default_output_device().context("no audio output was found")?,
        (Some(wanted), _) => {
            let matches = |d: &cpal::Device| device_label(d).as_deref() == Some(wanted);
            let found = if loopback {
                host.output_devices()?.find(matches)
            } else {
                host.input_devices()?.find(matches)
            };
            found.with_context(|| format!("\"{wanted}\" is not connected any more"))?
        }
    };
    let supported = if loopback {
        device.default_output_config()
    } else {
        device.default_input_config()
    }
    .context("the audio device did not report a usable format")?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let spec = WavSpec {
        channels: config.channels,
        sample_rate: config.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let sink = Arc::new(Mutex::new(Sink {
        writer: Some(WavWriter::create(path, spec)?),
        start_ms: None,
        samples: 0,
        channels: config.channels,
        rate: config.sample_rate,
    }));
    let shared = (sink.clone(), clock, level);
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, shared)?,
        SampleFormat::I16 => build::<i16>(&device, &config, shared)?,
        SampleFormat::U16 => build::<u16>(&device, &config, shared)?,
        SampleFormat::I32 => build::<i32>(&device, &config, shared)?,
        SampleFormat::U8 => build::<u8>(&device, &config, shared)?,
        other => bail!("the audio format {other} is not supported"),
    };
    stream.play().context("could not start the audio device")?;
    Ok((stream, sink))
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    (sink, clock, level): (Arc<Mutex<Sink>>, SharedClock, Arc<AtomicU32>),
) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let now = clock.now_ms();
            let mut sink = sink.lock().unwrap();
            sink.accept(now, data.len());
            let mut peak = f32::from_bits(level.load(Ordering::Relaxed));
            if let Some(writer) = &mut sink.writer {
                for &sample in data {
                    let value: f32 = f32::from_sample(sample);
                    peak = peak.max(value.abs());
                    let _ = writer.write_sample(value);
                }
            }
            level.store(peak.to_bits(), Ordering::Relaxed);
        },
        |error| eprintln!("[audio] {error}"),
        None,
    )?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink() -> Sink {
        Sink { writer: None, start_ms: None, samples: 0, channels: 2, rate: 48_000 }
    }

    #[test]
    fn steady_blocks_insert_no_silence() {
        let mut sink = sink();
        for i in 1..=100 {
            sink.accept(i as f64 * 10.0, 960);
        }
        assert_eq!(sink.samples, 96_000);
        assert_eq!(sink.start_ms, Some(0.0));
    }

    #[test]
    fn a_silent_stretch_is_filled_so_later_sound_stays_in_place() {
        let mut sink = sink();
        sink.accept(10.0, 960);
        sink.accept(1010.0, 960);
        assert_eq!(sink.samples, 96_960);
    }
}
