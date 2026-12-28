//! The finished sound: voice, computer audio, voiceover, music and click sounds,
//! cut and sped up to match the video. The preview plays the same file the export uses.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::ai::voice;
use crate::capture::session::{MIC_FILE, SYSTEM_FILE};
use crate::edit::{project_file, Edit};
use crate::timeline::Timeline;
use crate::trail::Trail;
use crate::utils::ffmpeg::ffmpeg;
use crate::utils::ffprobe::probe;

const RATE: u32 = 48_000;
/// Voices are unintelligible beyond this speed, so faster parts are silent.
const FASTEST_AUDIBLE: f64 = 2.5;

const VOICE_FILTER: &str = "highpass=f=75,afftdn=nr=14:nf=-38:tn=1,\
    acompressor=threshold=-22dB:ratio=3:attack=6:release=140:makeup=2,\
    loudnorm=I=-16:TP=-1.5:LRA=11";

/// Whether a project has any sound to mix.
pub fn has_sound(dir: &Path) -> bool {
    dir.join(MIC_FILE).exists() || dir.join(SYSTEM_FILE).exists() || muxed(dir).is_some()
}

/// Recordings from before separate tracks were kept have sound only in here.
fn muxed(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("final.mp4");
    probe(&path).ok().filter(|info| info.has_audio).map(|_| path)
}

fn run(mut cmd: Command) -> Result<()> {
    let out = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .context("could not start FFmpeg")?;
    if !out.status.success() {
        bail!("the sound could not be mixed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The cleaned-up voice track, made once per recording.
fn enhanced_voice(dir: &Path) -> Result<PathBuf> {
    let output = dir.join("mic-enhanced.wav");
    if output.metadata().is_ok_and(|m| m.len() > 44) {
        return Ok(output);
    }
    let temp = dir.join("mic-enhanced.part.wav");
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(dir.join(MIC_FILE))
        .args(["-af", VOICE_FILTER, "-ar", "48000", "-c:a", "pcm_s16le"])
        .arg(&temp);
    run(cmd)?;
    std::fs::rename(&temp, &output)?;
    Ok(output)
}

/// Mix everything into `output` (WAV), exactly as long as the video. Returns
/// false, writing nothing, when the video has no sound.
pub fn mix(dir: &Path, edit: &Edit, timeline: &Timeline, trail: &Trail, output: &Path) -> Result<bool> {
    if edit.audio.muted {
        return Ok(false);
    }
    let music = edit.audio.music.as_deref().and_then(|name| project_file(dir, name));
    let music = music.filter(|path| path.exists() && edit.audio.music_volume > 0.0);
    let mut inputs: Vec<(PathBuf, f64)> = Vec::new();
    let mic = dir.join(MIC_FILE);
    let system = dir.join(SYSTEM_FILE);
    if mic.exists() && edit.audio.mic > 0.0 {
        let voice = if edit.audio.enhance_voice {
            // Too little sound to analyse is no reason to lose the voice.
            enhanced_voice(dir).unwrap_or(mic)
        } else {
            mic
        };
        inputs.push((voice, edit.audio.mic));
    }
    if system.exists() && edit.audio.system > 0.0 {
        inputs.push((system.clone(), edit.audio.system));
    }
    if inputs.is_empty() && !dir.join(MIC_FILE).exists() {
        inputs.extend(muxed(dir).map(|path| (path, edit.audio.mic)));
    }

    // The voice, when there is one, comes first.
    let has_voice = inputs.first().is_some_and(|(path, _)| *path != system);

    let effects = output.with_extension("clicks.wav");
    let has_effects = write_click_sounds(edit, timeline, trail, &effects)?;
    let narration = output.with_extension("voiceover.wav");
    let has_narration = write_voiceover(dir, edit, timeline, &narration)?;
    if inputs.is_empty() && !has_effects && !has_narration && music.is_none() {
        return Ok(false);
    }

    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    let mut graph = String::new();
    let mut labels = String::new();
    let clips: Vec<_> = timeline.clips().collect();
    for (i, (path, volume)) in inputs.iter().enumerate() {
        cmd.arg("-i").arg(path);
        graph.push_str(&format!(
            "[{i}:a]aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,volume={volume:.3},asplit={}",
            clips.len()
        ));
        for c in 0..clips.len() {
            graph.push_str(&format!("[s{i}_{c}]"));
        }
        graph.push(';');
        for (c, clip) in clips.iter().enumerate() {
            let length = (clip.end - clip.start) / clip.speed;
            let tempo = if clip.muted {
                format!("atempo={:.4},volume=0,", clip.speed.clamp(0.5, 100.0))
            } else if clip.speed == 1.0 {
                String::new()
            } else if clip.speed > FASTEST_AUDIBLE {
                format!("atempo={:.4},volume=0,", clip.speed)
            } else {
                let half = clip.speed.sqrt();
                format!("atempo={half:.5},atempo={half:.5},")
            };
            // Millisecond fades keep the cuts from clicking.
            let fade = 0.006f64.min(length / 2.0);
            graph.push_str(&format!(
                "[s{i}_{c}]atrim={:.5}:{:.5},asetpts=PTS-STARTPTS,{tempo}apad,atrim=duration={length:.5},\
                 afade=t=in:d={fade:.4},afade=t=out:st={:.5}:d={fade:.4}[c{i}_{c}];",
                clip.start,
                clip.end,
                (length - fade).max(0.0),
            ));
        }
        for c in 0..clips.len() {
            graph.push_str(&format!("[c{i}_{c}]"));
        }
        graph.push_str(&format!("concat=n={}:v=0:a=1[m{i}];", clips.len()));
        labels.push_str(&format!("[m{i}]"));
    }
    let mut count = inputs.len();
    if has_effects {
        cmd.arg("-i").arg(&effects);
        labels.push_str(&format!("[{count}:a]"));
        count += 1;
    }
    // Whoever speaks, recorded or not, turns the music down.
    let mut speakers: Vec<&str> = Vec::new();
    if has_voice {
        speakers.push("[m0]");
    }
    if has_narration {
        cmd.arg("-i").arg(&narration);
        graph.push_str(&format!(
            "[{count}:a]aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,volume={:.3}[spoken];",
            edit.audio.voiceover,
        ));
        labels.push_str("[spoken]");
        speakers.push("[spoken]");
        count += 1;
    }
    if let Some(music) = music {
        cmd.args(["-stream_loop", "-1", "-i"]).arg(music);
        let length = timeline.duration();
        let fade = 2f64.min(length / 3.0);
        graph.push_str(&format!(
            "[{count}:a]aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,atrim=duration={length:.5},\
             volume={:.3},afade=t=in:d={:.3},afade=t=out:st={:.3}:d={fade:.3}[music];",
            edit.audio.music_volume,
            fade / 4.0,
            length - fade,
        ));
        if edit.audio.duck && !speakers.is_empty() {
            for (i, speaker) in speakers.iter().enumerate() {
                graph.push_str(&format!("{speaker}asplit[voice{i}][key{i}];"));
                labels = labels.replacen(speaker, &format!("[voice{i}]"), 1);
            }
            let keys: String = (0..speakers.len()).map(|i| format!("[key{i}]")).collect();
            graph.push_str(&format!(
                "{keys}amix=inputs={}:normalize=0:duration=longest,apad[key];\
                 [music][key]sidechaincompress=threshold=0.015:ratio=2.5:attack=60:release=700[ducked];",
                speakers.len(),
            ));
            labels.push_str("[ducked]");
        } else {
            labels.push_str("[music]");
        }
        count += 1;
    }
    graph.push_str(&format!(
        "{labels}amix=inputs={count}:normalize=0:duration=longest,alimiter=limit=0.95:level=0,\
         apad,atrim=duration={:.5}[out]",
        timeline.duration()
    ));
    // Hundreds of clips would not fit on a Windows command line.
    let script = output.with_extension("graph.txt");
    std::fs::write(&script, graph)?;
    cmd.arg("-filter_complex_script").arg(&script);
    cmd.args(["-map", "[out]", "-ar", "48000", "-c:a", "pcm_s16le"]).arg(output);
    let result = run(cmd);
    std::fs::remove_file(&script).ok();
    std::fs::remove_file(&effects).ok();
    std::fs::remove_file(&narration).ok();
    result.map(|()| true)
}

/// Write every spoken line where it belongs. Returns false when there are none.
fn write_voiceover(dir: &Path, edit: &Edit, timeline: &Timeline, path: &Path) -> Result<bool> {
    if edit.audio.voiceover <= 0.0 {
        return Ok(false);
    }
    let rate = voice::RATE as f64;
    let mut samples = vec![0i16; (timeline.duration() * rate) as usize + 1];
    let mut found = false;
    for line in &edit.voiceover {
        let Some(sound) = line.file.as_deref().and_then(|name| project_file(dir, name)) else { continue };
        let Some(start) = timeline.line_start(line) else { continue };
        let Ok(sound) = WavReader::open(&sound) else { continue };
        for (slot, value) in samples.iter_mut().skip((start * rate) as usize).zip(sound.into_samples::<i16>()) {
            *slot = slot.saturating_add(value?);
        }
        found = true;
    }
    if found {
        let spec =
            WavSpec { channels: 1, sample_rate: voice::RATE, bits_per_sample: 16, sample_format: SampleFormat::Int };
        let mut writer = WavWriter::create(path, spec)?;
        for value in samples {
            writer.write_sample(value)?;
        }
        writer.finalize()?;
    }
    Ok(found)
}

/// Write the click and key sounds. Returns false when there are none.
fn write_click_sounds(edit: &Edit, timeline: &Timeline, trail: &Trail, path: &Path) -> Result<bool> {
    let cursor = &edit.cursor;
    let mut hits: Vec<(f64, Vec<f32>)> = Vec::new();
    if cursor.click_sound {
        for click in &trail.clicks {
            hits.extend(timeline.to_output(click.t).map(|t| (t, tick(&cursor.sound, 2600.0, 0.9))));
            hits.extend(timeline.to_output(click.up).map(|t| (t, tick(&cursor.sound, 3500.0, 0.45))));
        }
    }
    if cursor.key_sound {
        for (i, key) in trail.keys.iter().enumerate() {
            // Real keys never sound identical.
            let pitch = 1100.0 + (i * 7919 % 13) as f32 * 45.0;
            hits.extend(timeline.to_output(*key).map(|t| (t, tick(&cursor.sound, pitch, 0.5))));
        }
    }
    if hits.is_empty() || cursor.sound_volume <= 0.0 {
        return Ok(false);
    }
    let mut samples = vec![0f32; (timeline.duration() * RATE as f64) as usize + 1];
    for (t, sound) in hits {
        let start = (t * RATE as f64) as usize;
        for (slot, value) in samples.iter_mut().skip(start).zip(sound) {
            *slot += value * cursor.sound_volume as f32;
        }
    }
    let spec = WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)?;
    for value in samples {
        writer.write_sample((value.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(true)
}

/// A short tick: a damped tone with a little noise at the start.
fn tick(style: &str, pitch: f32, level: f32) -> Vec<f32> {
    // How much hiss there is, how low it sounds and how fast it dies away.
    let (hissing, pitch, decay) = match style {
        "soft" => (0.12, pitch * 0.4, 0.8),
        "pop" => (0.0, pitch * 0.22, 0.45),
        _ => (0.45, pitch, 1.0),
    };
    let mut noise = 0x2545_f491u32;
    (0..(RATE as usize / 25))
        .map(|i| {
            let t = i as f32 / RATE as f32;
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hiss = (noise as f32 / u32::MAX as f32 * 2.0 - 1.0) * (-t * 900.0 * decay).exp();
            let tone = (t * pitch * std::f32::consts::TAU).sin() * (-t * 420.0 * decay).exp();
            let body = (t * pitch * 0.31 * std::f32::consts::TAU).sin() * (-t * 260.0 * decay).exp();
            (hiss * hissing + tone * 0.35 + body * 0.4) * level * 0.7
        })
        .collect()
}
