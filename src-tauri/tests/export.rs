//! Whole exports of a synthetic project, checked with ffprobe and by pixel.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use revate_lib::audio::mix::mix;
use revate_lib::edit::{Clip, Cue, Edit, Line, Overlay, Scene};
use revate_lib::export::{export, ExportSettings, Format, Quality};
use revate_lib::media::FrameSource;
use revate_lib::timeline::Timeline;
use revate_lib::trail::Trail;
use revate_lib::utils::capture_meta::{write_capture_meta, CaptureMeta, PixelRect};
use revate_lib::utils::ffmpeg::ffmpeg;
use revate_lib::utils::ffprobe::probe;

/// Four seconds with a pointer trail, one click at 2 s, a voice and a webcam.
fn project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("revate-export-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let make = |args: &[&str], file: &str| {
        let ok = ffmpeg()
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .args(args)
            .arg(dir.join(file))
            .status()
            .unwrap()
            .success();
        assert!(ok, "{file}");
    };
    let x264 = ["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"];
    make(&[&["testsrc2=s=640x360:r=30:d=4"][..], &x264].concat(), "raw.mp4");
    make(&[&["color=red:s=320x240:r=30:d=4"][..], &x264].concat(), "camera.mp4");
    make(&["sine=frequency=300:duration=4", "-ac", "1"], "mic.wav");
    let meta = CaptureMeta {
        display: PixelRect::new(0, 0, 640, 360),
        primary_scale_factor: 1.0,
        region: None,
        fps: 30,
        cursor_baked_in: false, clicks_unknown: false, own_keys: Vec::new(),
    };
    write_capture_meta(&dir, &meta).unwrap();
    let mut events = String::new();
    for i in 0..120 {
        let t = i as f64 * 1000.0 / 60.0;
        events += &format!("{{\"t\":{t},\"type\":\"cursor_move\",\"data\":{{\"x\":{},\"y\":180}}}}\n", 100 + i * 2);
    }
    for (t, kind) in [(2000, "mouse_down"), (2100, "mouse_up")] {
        events += &format!("{{\"t\":{t},\"type\":\"{kind}\",\"data\":{{\"x\":338,\"y\":180,\"button\":\"left\"}}}}\n");
    }
    std::fs::write(dir.join("events.revents"), events).unwrap();
    dir
}

fn run(dir: &Path, edit: &Edit, format: Format, resolution: Option<u32>) -> PathBuf {
    let out = dir.join(format!("result.{}", format.extension()));
    let settings = ExportSettings { format, resolution, fps: 30, quality: Quality::Balanced };
    let mut last = 0.0;
    export(dir, edit, &settings, &out, &AtomicBool::new(false), |p| last = p).unwrap();
    assert_eq!(last, 1.0);
    let leftovers = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".part"))
        .count();
    assert_eq!(leftovers, 0);
    out
}

#[test]
fn a_full_edit_exports_with_every_layer() {
    let dir = project("full");
    let mut edit = Edit::default();
    edit.clips = vec![
        Clip { start: 0.0, end: 1.0, ..Clip::default() },
        Clip { start: 1.5, end: 3.5, speed: 2.0, ..Clip::default() },
    ];
    edit.cursor.click_sound = true;
    edit.captions.cues = vec![Cue { start: 0.0, end: 4.0, text: "Hello there".into() }];
    edit.overlays = vec![Overlay { kind: "arrow".into(), end: 4.0, ..Overlay::default() }];
    let out = run(&dir, &edit, Format::Mp4, Some(360));
    let info = probe(&out).unwrap();
    assert_eq!((info.width, info.height), (640, 360));
    assert!(info.duration_ms.abs_diff(2000) < 80, "{} ms", info.duration_ms);
    assert!(info.has_audio);
    // The webcam is a red picture, bottom right.
    let mut frames = FrameSource::open(&out, None, 30.0).unwrap();
    let [r, g, _, _] = frames.at(0.5).unwrap().pixel(563, 302);
    assert!(r > 180 && g < 70, "no webcam: {r} {g}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_vertical_export_follows_the_pointer() {
    let dir = project("vertical");
    let mut edit = Edit::default();
    edit.frame.aspect = "9:16".into();
    edit.frame.fill = true;
    edit.camera.visible = false;
    let info = probe(&run(&dir, &edit, Format::Mp4, Some(360))).unwrap();
    assert_eq!((info.width, info.height), (360, 640));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_other_formats_work() {
    let dir = project("formats");
    let edit = Edit { clips: vec![Clip { start: 1.0, end: 2.0, ..Clip::default() }], ..Edit::default() };
    for format in [Format::Gif, Format::Webm, Format::Mov] {
        let info = probe(&run(&dir, &edit, format, Some(240))).unwrap();
        assert_eq!(info.height, 240, "{format:?}");
        assert!(info.duration_ms.abs_diff(1000) < 120, "{format:?}: {} ms", info.duration_ms);
        assert_eq!(info.has_audio, format != Format::Gif);
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_cancelled_export_leaves_nothing_behind() {
    let dir = project("cancel");
    let out = dir.join("result.mp4");
    let settings = ExportSettings { format: Format::Mp4, resolution: None, fps: 30, quality: Quality::Small };
    let cancel = AtomicBool::new(true);
    assert!(export(&dir, &Edit::default(), &settings, &out, &cancel, |_| {}).is_err());
    assert!(!out.exists());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn clicks_become_a_guide_and_a_demo() {
    let dir = project("pages");
    let mut edit = Edit::default();
    edit.captions.cues = vec![Cue { start: 1.5, end: 2.5, text: "Press </script> save".into() }];
    let guide = revate_lib::guide::write(&dir, &edit, "Demo", &dir.join("guide")).unwrap();
    assert!(std::fs::read_to_string(guide).unwrap().contains("Press &lt;/script&gt; save"));
    assert!(dir.join("guide/step-01.png").exists());

    let demo = revate_lib::guide::write_demo(&dir, &edit, "Demo", &dir.join("demo")).unwrap();
    let page = std::fs::read_to_string(demo).unwrap();
    assert_eq!(page.matches("</script>").count(), 1, "caption text must not end the script");
    // One screen before the click and one for the result.
    assert!(dir.join("demo/screen-02.png").exists() && !dir.join("demo/screen-03.png").exists());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn scenes_transitions_pictures_and_music_export_together() {
    let dir = project("scenes");
    // Music from any file with sound, pictures with see-through parts.
    let music = revate_lib::import::add_file(&dir, &dir.join("mic.wav"), "music").unwrap();
    let logo = dir.join("logo-original.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([0, 255, 0, 255])).save(&logo).unwrap();
    let logo = revate_lib::import::add_file(&dir, &logo, "picture").unwrap();
    let mut edit = Edit::default();
    edit.zoom.enabled = false;
    edit.clips = vec![
        Clip { start: 0.0, end: 1.5, muted: true, ..Clip::default() },
        Clip { start: 2.0, end: 4.0, transition: "push".into(), ..Clip::default() },
    ];
    edit.scenes = vec![Scene { start: 2.0, end: 4.0, layout: "camera".into(), ..Scene::default() }];
    edit.frame.window = "browser".into();
    edit.frame.title = "example.com".into();
    edit.audio.music = Some(music);
    edit.audio.mic = 0.0;
    edit.audio.music_volume = 1.0;
    edit.overlays = vec![Overlay {
        kind: "image".into(),
        end: 1.5,
        x: 0.4,
        y: 0.4,
        width: 0.2,
        height: 0.2,
        file: Some(logo),
        ..Overlay::default()
    }];
    let out = run(&dir, &edit, Format::Mp4, Some(360));
    let info = probe(&out).unwrap();
    assert!(info.has_audio && info.duration_ms.abs_diff(3500) < 80, "{info:?}");
    let mut frames = FrameSource::open(&out, None, 30.0).unwrap();
    let frame = frames.at(0.8).unwrap().clone();
    let green = frame.data.chunks_exact(4).filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60).count();
    assert!(green > 1500, "the picture is there: {green}");
    let p = frames.at(2.8).unwrap().pixel(320, 60);
    assert!(p[0] > 200 && p[1] < 60, "the webcam fills the video: {p:?}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn videos_and_pictures_can_be_imported() {
    let source = project("import-from");
    let film = run(&source, &Edit::default(), Format::Mp4, Some(240));
    let picture = source.join("shot.png");
    image::RgbaImage::from_pixel(321, 201, image::Rgba([9, 90, 200, 255])).save(&picture).unwrap();
    for (file, ms, sound) in [(&film, 4000, true), (&picture, 5000, false)] {
        let dir = std::env::temp_dir().join(format!("revate-imported-{}-{ms}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut last = 0.0;
        revate_lib::import::import(&dir, file, &AtomicBool::new(false), |p| last = p).unwrap();
        assert_eq!(last, 1.0);
        let info = probe(&revate_lib::export::screen_file(&dir).unwrap()).unwrap();
        assert!(info.duration_ms.abs_diff(ms) < 100, "{info:?}");
        assert_eq!(dir.join("mic.wav").exists(), sound);
        assert!(!Edit::load(&dir).name.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
    std::fs::remove_dir_all(source).ok();
}

#[test]
fn a_voiceover_plays_at_its_moment_after_cuts() {
    let dir = project("voiceover");
    let spec = hound::WavSpec { channels: 1, sample_rate: 24_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut line = hound::WavWriter::create(dir.join("spoken-test.wav"), spec).unwrap();
    for i in 0..12_000 {
        line.write_sample(((i as f32 * 0.2).sin() * 12_000.0) as i16).unwrap();
    }
    line.finalize().unwrap();
    let mut edit = Edit::default();
    edit.audio.mic = 0.0;
    edit.audio.system = 0.0;
    edit.clips = vec![
        Clip { start: 0.0, end: 1.0, ..Clip::default() },
        Clip { start: 2.0, end: 4.0, speed: 2.0, ..Clip::default() },
    ];
    let line = |start| Line { start, file: Some("spoken-test.wav".into()), length: 0.5, ..Line::default() };
    // The second was cut away, and the third has no sound yet.
    edit.voiceover = vec![line(2.6), line(1.2), Line { text: "Later".into(), ..Line::default() }];
    let timeline = Timeline::new(&edit.clips);
    let output = dir.join("mix.wav");
    assert!(mix(&dir, &edit, &timeline, &Trail::default(), &output).unwrap());
    let samples: Vec<i16> = hound::WavReader::open(&output).unwrap().into_samples().map(Result::unwrap).collect();
    let loud = |from: f64, to: f64| {
        let part = &samples[(from * 48_000.0) as usize * 2..(to * 48_000.0) as usize * 2];
        part.iter().map(|v| v.unsigned_abs()).max().unwrap()
    };
    // 2.6 s in the recording is 1.3 s in the video, and the line keeps its own pace.
    assert!(loud(0.0, 1.28) < 50 && loud(1.35, 1.75) > 5_000 && loud(1.85, 2.0) < 50);
    edit.voiceover.truncate(0);
    assert!(!mix(&dir, &edit, &timeline, &Trail::default(), &output).unwrap());
    std::fs::remove_dir_all(dir).ok();
}
