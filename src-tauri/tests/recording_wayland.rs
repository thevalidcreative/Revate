//! Records a real Wayland desktop. Run by `scripts/test-wayland-desktop.sh`.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use revate_lib::capture::platform::ScreenSource;
use revate_lib::capture::portal::{Kind, Pointer};
use revate_lib::capture::session::{finish, Sources, Take, SCREEN_FILE};
use revate_lib::capture::still;
use revate_lib::capture::wayland::Cast;
use revate_lib::input::tracker::Tracker;
use revate_lib::media::FrameSource;
use revate_lib::trail::Trail;
use revate_lib::utils::capture_meta::{write_capture_meta, CaptureMeta, PixelRect};
use revate_lib::utils::clock::Clock;
use revate_lib::utils::ffprobe::probe;

#[test]
fn a_shared_screen_is_recorded_with_a_pause() {
    if std::env::var_os("REVATE_WAYLAND_TEST").is_none() {
        eprintln!("skipped: run scripts/test-wayland-desktop.sh");
        return;
    }
    let dir = std::env::temp_dir().join(format!("revate-wayland-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cast = Arc::new(Cast::ask(Kind::Screen).unwrap());
    assert_eq!((cast.width, cast.height), (1280, 720));
    let screen = PixelRect::new(0, 0, 1280, 720);
    let separate = cast.pointer == Pointer::Separate;
    let source = ScreenSource {
        display_index: 0,
        display_count: 1,
        display: screen,
        area: screen,
        fps: 30,
        draw_cursor: !separate,
        cast: Some(cast.clone()),
    };

    let picture = dir.join("still.png");
    still::take(&source, &picture).unwrap();
    assert_eq!(probe(&picture).unwrap().width, 1280);

    let clock = Arc::new(Clock::start());
    let tracker = separate.then(|| Tracker::start(&dir, clock.clone(), cast.pointer_position()).unwrap());
    write_capture_meta(
        &dir,
        &CaptureMeta {
            display: screen,
            primary_scale_factor: 1.0,
            region: None,
            fps: 30,
            cursor_baked_in: !separate,
            clicks_unknown: true, own_keys: Vec::new(),
        },
    )
    .unwrap();
    let sources = Sources { screen: source, camera: None, mic: None, system: None };
    let mut take = Take::start(&dir, sources, clock).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    take.pause().unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    take.resume().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!take.has_failed());
    take.stop().unwrap();
    if let Some(tracker) = tracker {
        tracker.stop().unwrap();
    }
    finish(&dir).unwrap();

    let info = probe(&dir.join(SCREEN_FILE)).unwrap();
    eprintln!("recorded {}x{} for {} ms", info.width, info.height, info.duration_ms);
    assert_eq!((info.width, info.height), (1280, 720));
    assert!((3400..=4900).contains(&info.duration_ms), "{} ms", info.duration_ms);

    // The desktop is not black, and it moves.
    let mut frames = FrameSource::open(&dir.join(SCREEN_FILE), None, 30.0).unwrap();
    let first = frames.at(0.5).unwrap().clone();
    let last = frames.at(2.2).unwrap().clone();
    assert!(first.data.chunks(4).any(|p| p[0] > 60));
    assert!(first.data != last.data, "the picture never changed");

    if separate {
        let trail = Trail::load(&dir);
        let xs: Vec<f64> = trail.moves.iter().map(|p| p.x).collect();
        let span = xs.iter().fold(0.0f64, |a, x| a.max(*x)) - xs.iter().fold(1.0f64, |a, x| a.min(*x));
        eprintln!("{} pointer positions across {span:.2}, shapes {:?}", xs.len(), trail.shapes);
        assert!(xs.len() > 20 && span > 0.2, "the pointer was not followed");
    }
    if std::env::var_os("REVATE_KEEP").is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
}
