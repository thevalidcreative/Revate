//! Whole exports of a synthetic project, checked with ffprobe and by pixel.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use revate_lib::edit::{Clip, Cue, Edit, Overlay};
use revate_lib::export::{export, ExportSettings, Format, Quality};
use revate_lib::media::FrameSource;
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
        cursor_baked_in: false,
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
        Clip { start: 0.0, end: 1.0, speed: 1.0 },
        Clip { start: 1.5, end: 3.5, speed: 2.0 },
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
    let edit = Edit { clips: vec![Clip { start: 1.0, end: 2.0, speed: 1.0 }], ..Edit::default() };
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
