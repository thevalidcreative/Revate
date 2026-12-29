//! Records the real screen on any system, to prove the capture path works there.
//! Needs a desktop session and `REVATE_SCREEN_TEST=1`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use revate_lib::audio::capture::{microphones, system_sources};
use revate_lib::capture::platform::ScreenSource;
use revate_lib::capture::session::{finish, Sources, Take};
use revate_lib::capture::{camera, windows};
use revate_lib::utils::capture_meta::PixelRect;
use revate_lib::utils::clock::Clock;
use revate_lib::utils::ffprobe::probe;

const PAUSE: Duration = Duration::from_secs(4);

#[cfg(target_os = "linux")]
fn screen_size() -> (u32, u32) {
    use x11rb::connection::Connection;
    let (x, screen) = x11rb::connect(None).unwrap();
    let root = &x.setup().roots[screen];
    (root.width_in_pixels.into(), root.height_in_pixels.into())
}

#[cfg(windows)]
fn screen_size() -> (u32, u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    unsafe { (GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32) }
}

#[cfg(target_os = "macos")]
fn screen_size() -> (u32, u32) {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsWide(display: u32) -> usize;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
    }
    unsafe {
        let display = CGMainDisplayID();
        (CGDisplayPixelsWide(display) as u32, CGDisplayPixelsHigh(display) as u32)
    }
}

#[test]
fn the_real_screen_is_recorded_across_a_pause() {
    if std::env::var_os("REVATE_SCREEN_TEST").is_none() {
        eprintln!("skipped: REVATE_SCREEN_TEST is not set");
        return;
    }
    println!("microphones: {:?}", microphones());
    println!("system audio: {:?}", system_sources());
    println!("cameras: {:?}", camera::list());
    println!("windows: {:?}", windows::list());

    let (width, height) = screen_size();
    println!("screen: {width}x{height}");
    let screen = PixelRect::new(0, 0, width & !1, height & !1);
    let dir = std::env::temp_dir().join(format!("revate-any-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sources = Sources {
        screen: ScreenSource {
            display_index: 0,
            display_count: 1,
            display: screen,
            area: screen,
            fps: 30,
            draw_cursor: true,
            cast: None,
        },
        camera: None,
        mic: None,
        system: None,
    };
    // Starting and stopping takes as long as the computer needs, so the video is
    // compared with the time that was really spent on it.
    let started = Instant::now();
    let mut take = Take::start(&dir, sources, Arc::new(Clock::start())).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    take.pause().unwrap();
    let mut spent = started.elapsed();
    std::thread::sleep(PAUSE);
    let resumed = Instant::now();
    take.resume().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!take.has_failed());
    take.stop().unwrap();
    spent += resumed.elapsed();
    finish(&dir).unwrap();
    let video = probe(&dir.join("raw.mp4")).unwrap();
    println!("recorded {}x{} for {} ms in {spent:?}", video.width, video.height, video.duration_ms);
    assert_eq!((video.width, video.height), (screen.width, screen.height));
    // A few frames of leeway for rounding, far less than the pause.
    let most = spent.as_millis() as u64 + 200;
    assert!((1500..most).contains(&video.duration_ms), "the pause must not be in the video");
    std::fs::remove_dir_all(dir).ok();
}
