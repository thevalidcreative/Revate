//! Records a real X11 desktop. Needs `xdotool` and `REVATE_SCREEN_TEST=1`;
//! `scripts/test-linux-desktop.sh` starts a virtual desktop and runs it.
#![cfg(target_os = "linux")]

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use revate_lib::capture::platform::ScreenSource;
use revate_lib::capture::session::{finish, Sources, Take};
use revate_lib::events::reader::read_session_events;
use revate_lib::input::event::InputEventKind;
use revate_lib::input::tracker::Tracker;
use revate_lib::utils::capture_meta::PixelRect;
use revate_lib::utils::clock::Clock;
use revate_lib::utils::ffprobe::probe;

fn xdo(args: &str) {
    let ok = Command::new("xdotool").args(args.split(' ')).status().unwrap().success();
    assert!(ok, "xdotool {args}");
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn a_real_desktop_is_recorded_with_pause_sound_and_pointer() {
    if std::env::var_os("REVATE_SCREEN_TEST").is_none() {
        eprintln!("skipped: REVATE_SCREEN_TEST is not set");
        return;
    }
    let windows = revate_lib::capture::windows::list();
    let terminal = windows.iter().find(|w| w.app == "XTerm").expect("the terminal is listed");
    assert!(terminal.rect.x >= 100 && terminal.rect.width > 500, "{:?}", terminal.rect);

    let dir = std::env::temp_dir().join(format!("revate-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let screen = PixelRect::new(0, 0, 1280, 720);
    let clock = Arc::new(Clock::start());
    let tracker = Tracker::start(&dir, clock.clone(), Some((5.0, 5.0))).unwrap();
    let sources = Sources {
        screen: ScreenSource {
            display_index: 0,
            display_count: 1,
            display: screen,
            area: PixelRect::new(0, 0, 1280, 700),
            fps: 30,
            draw_cursor: false,
            cast: None,
        },
        camera: None,
        mic: None,
        system: Some("default".into()),
    };
    let mut take = Take::start(&dir, sources, clock).unwrap();
    assert!(take.warnings.is_empty(), "{:?}", take.warnings);

    xdo("mousemove 300 300 click 1");
    wait(900);
    xdo("key ctrl+c");
    xdo("type secret");
    tracker.set_paused(true);
    take.pause().unwrap();
    wait(1500);
    xdo("mousemove 900 100 click 1");
    tracker.set_paused(false);
    take.resume().unwrap();
    xdo("mousemove 640 360 click 1");
    tracker.mark();
    wait(900);
    assert!(!take.has_failed());
    take.stop().unwrap();
    tracker.stop().unwrap();
    finish(&dir).unwrap();

    let video = probe(&dir.join("raw.mp4")).unwrap();
    assert_eq!((video.width, video.height), (1280, 700));
    assert!((1500..4500).contains(&video.duration_ms), "{} ms", video.duration_ms);
    let sound = hound::WavReader::open(dir.join("system.wav")).unwrap();
    let sound_ms = sound.duration() as u64 * 1000 / sound.spec().sample_rate as u64;
    assert!(sound_ms.abs_diff(video.duration_ms) < 60, "{sound_ms} vs {}", video.duration_ms);

    let events = read_session_events(&dir).events;
    let clicks: Vec<_> = events.iter().filter(|e| e.is_click()).collect();
    // The click made while paused must not be there.
    assert_eq!(clicks.len(), 2, "{events:?}");
    assert_eq!(clicks[1].position().map(|p| (p.x, p.y)), Some((640.0, 360.0)));
    assert!(clicks[1].t < video.duration_ms as f64);
    assert!(events.iter().any(|e| matches!(e.kind, InputEventKind::Marker)));

    let raw = std::fs::read_to_string(dir.join("events.revents")).unwrap();
    for letter in ["KeyS", "KeyE", "KeyR", "KeyT", "char:S", "char:E"] {
        assert!(!raw.contains(letter), "typed text was stored: {letter}");
    }
    assert!(!dir.join("segments").exists());
    std::fs::remove_dir_all(dir).ok();
}
