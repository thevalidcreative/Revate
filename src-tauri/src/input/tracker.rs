//! The input tracker: a background listener that records cursor, click and key
//! activity into `events.revents` for the duration of a take.
//!
//! # Why one long-lived listener
//!
//! `rdev::listen` blocks forever and offers no way to stop: on macOS it drives a
//! `CGEventTap` run loop that only unwinds when the thread exits. Spawning one
//! per recording would leak a tap (and its Accessibility grant) on every take.
//! So the listener is a **process-wide singleton**, started lazily the first
//! time a recording begins — which is also the moment we want macOS to show its
//! "…would like to control this computer" prompt — and it lives for the app's
//! lifetime. Recording is toggled by installing and removing an [`Active`]
//! writer; between takes the callback is a no-op.
//!
//! # Sampling
//!
//! The OS delivers `MouseMove` at the pointer's report rate, which is often well
//! above 60 Hz. Writing every event would triple the file size for detail the
//! planner cannot use, so cursor samples are throttled to 60 Hz. Clicks and keys
//! are always written, and a click is stamped with the last sampled position
//! (button events carry no coordinates of their own).
//!
//! # Permissions
//!
//! Without Accessibility permission `rdev::listen` fails to start. That is not
//! fatal: [`Tracker::start`] reports it, and the caller falls back to letting
//! FFmpeg burn the system cursor into the video instead of drawing its own.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Result};

use crate::events::log::EventWriter;
use crate::events::reader::EVENTS_FILE;
use crate::events::schema::{EventKind, KeyName, MouseButtonName, RawEvent};
use crate::input::event::ScreenPoint;
use crate::utils::clock::SharedClock;

/// Cursor samples are written at most this often (≈60 Hz).
const SAMPLE_INTERVAL: Duration = Duration::from_micros(16_666);

/// How often buffered bytes are pushed to disk during a take, so a hard kill
/// costs at most a second of trail.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// What the listener writes into while a take is running.
struct Active {
    /// Flipped by [`Tracker::stop`]; the callback checks it and goes quiet.
    stop: Arc<AtomicBool>,
    clock: SharedClock,
    writer: EventWriter,
    /// Last position seen, used to position button events.
    last: ScreenPoint,
    /// When the last cursor sample was written, for throttling.
    last_sample_ms: f64,
    last_flush_ms: f64,
    last_scroll_ms: f64,
    /// Events the OS dropped while we were not recording.
    dropped: u64,
    /// Ctrl/Alt/Meta keys currently held.
    held: std::collections::HashSet<String>,
}

/// The installed writer, if a take is in progress.
fn slot() -> &'static Mutex<Option<Active>> {
    static SLOT: OnceLock<Mutex<Option<Active>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Lock-free "a take is recording" gate for the tap callback.
///
/// The callback must be able to answer this question *without* touching the
/// writer mutex. When it checked the flag only after taking the lock, a moving
/// pointer (the tap fires at the pointer's report rate) kept re-acquiring that
/// mutex, and [`Tracker::stop`] — which needs it to close the file — was starved
/// indefinitely. That is what left a stopped take sitting on "Finishing…"
/// forever: the stop never got to run.
static RECORDING: AtomicBool = AtomicBool::new(false);

/// The pointer is a pen: its clicks and the keys for it are not part of the demo.
static DRAWING: AtomicBool = AtomicBool::new(false);

pub fn set_drawing(on: bool) {
    DRAWING.store(on, Ordering::SeqCst);
}

fn belongs_to_drawing(event: &rdev::EventType) -> bool {
    use rdev::EventType::*;
    matches!(event, ButtonPress(_) | ButtonRelease(_) | KeyPress(_) | Wheel { .. })
}

/// Result of the one-time listener start, cached for the process lifetime.
///
/// `rdev::listen` returns nothing and only ever exits by panicking — which is
/// exactly what it does when macOS refuses to create the event tap, i.e. when
/// Accessibility permission has not been granted. So the tap is started on a
/// detached thread and its liveness is sampled: if that thread is already gone
/// moments later, permission is the problem, and we say so instead of leaving
/// the user with a recording that silently has no cursor trail.
fn ensure_listener() -> Result<(), String> {
    static STATE: OnceLock<Mutex<ListenerState>> = OnceLock::new();
    let state = STATE.get_or_init(|| Mutex::new(ListenerState::Unstarted));

    let mut guard = state.lock().unwrap();
    match &*guard {
        ListenerState::Running => return Ok(()),
        ListenerState::Denied(reason) => return Err(reason.clone()),
        ListenerState::Unstarted => {}
    }

    let failed = Arc::new(AtomicBool::new(false));
    let flag = failed.clone();
    std::thread::Builder::new()
        .name("revate-input-tap".into())
        .spawn(move || {
            // A panic here means the tap could not be created. Swallow it and let
            // the watchdog below notice, rather than unwinding through the app.
            let result = std::panic::catch_unwind(|| rdev::listen(handle_event));
            if result.is_err() {
                flag.store(true, Ordering::SeqCst);
            }
        })
        .map_err(|e| format!("could not start the input listener thread: {e}"))?;

    // `CGEventTapCreate` either succeeds and parks the thread in its run loop, or
    // fails immediately. A short settle is enough to tell the two apart without
    // making the first recording feel slow.
    std::thread::sleep(Duration::from_millis(200));
    if failed.load(Ordering::SeqCst) {
        *guard = ListenerState::Denied(denied_message());
        return Err(denied_message());
    }

    *guard = ListenerState::Running;
    Ok(())
}

/// How the singleton listener thread is doing.
enum ListenerState {
    Unstarted,
    Running,
    Denied(String),
}

fn denied_message() -> String {
    if cfg!(target_os = "macos") {
        "mouse effects are off for this recording. Allow Revate under System Settings → \
         Privacy & Security → Accessibility to turn them on"
    } else {
        "mouse effects are off for this recording because Revate could not read the pointer"
    }
    .to_string()
}


/// Handle to the running input tracker. Dropping it without calling
/// [`Tracker::stop`] leaves the writer installed; call `stop` (or use
/// `stop_on_drop`) when tearing a session down.
pub struct Tracker {
    /// Mirrors the `Active`'s flag so `stop` can flip it without the lock.
    stop: Arc<AtomicBool>,
}

impl Tracker {
    /// Begin recording input events for `dir`, writing `dir/events.revents`.
    ///
    /// `clock` is the shared origin — the same one the video was started
    /// against — so event timestamps line up with the video's `t = 0`.
    pub fn start(dir: &Path, clock: SharedClock, pointer: Option<(f64, f64)>) -> Result<Self> {
        let wayland = crate::capture::platform::is_wayland();
        if !wayland {
            ensure_listener().map_err(|message| anyhow!(message))?;
        }
        if slot().lock().unwrap().is_some() {
            return Err(anyhow!("input tracking is already running"));
        }

        let writer = EventWriter::create(&dir.join(EVENTS_FILE))?;
        let stop = Arc::new(AtomicBool::new(false));
        *slot().lock().unwrap() = Some(Active {
            stop: stop.clone(),
            clock,
            writer,
            last: pointer.map_or(ScreenPoint { x: 0.0, y: 0.0 }, |(x, y)| ScreenPoint { x, y }),
            last_sample_ms: f64::NEG_INFINITY,
            last_flush_ms: 0.0,
            last_scroll_ms: f64::NEG_INFINITY,
            dropped: 0,
            held: Default::default(),
        });
        // Opened only once the writer is in place, so the callback can never see
        // the gate open with nothing to write into.
        RECORDING.store(true, Ordering::SeqCst);
        if let Some((x, y)) = pointer {
            // A pointer that has not moved yet sends no event, but is on screen.
            record(|t| RawEvent::cursor_move(t, x, y));
        }
        #[cfg(target_os = "linux")]
        if wayland {
            super::evdev::listen(stop.clone(), handle);
        }
        spawn_watchers(stop.clone());

        Ok(Self { stop })
    }

    /// Stop or restart collecting without closing the trail.
    pub fn set_paused(&self, paused: bool) {
        RECORDING.store(!paused, Ordering::SeqCst);
    }

    /// Mark this moment.
    pub fn mark(&self) {
        record(RawEvent::marker);
    }

    /// Stop recording, flush and close the file.
    ///
    /// Returns the number of events written, which the caller logs — a take with
    /// an empty trail is worth knowing about, because it usually means the
    /// permission was never granted.
    pub fn stop(self) -> Result<u64> {
        // Close the lock-free gate *first*. From here on the tap callback returns
        // without ever touching the writer mutex, which is what guarantees the
        // `slot()` lock below can be taken promptly no matter how fast the
        // pointer is moving.
        RECORDING.store(false, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);

        let Some(mut active) = slot().lock().unwrap().take() else {
            return Ok(0);
        };
        active.writer.flush()?;
        let written = active.writer.written();
        drop(active);

        if written == 0 {
            eprintln!("[input] no events were recorded — was the pointer used at all?");
        }
        Ok(written)
    }

    /// Stop on drop, for the paths that unwind on error.
    pub fn stop_on_drop(self) {
        let _ = self.stop();
    }
}

/// Write one event into the running take, stamped with the take's clock.
fn record(make: impl FnOnce(f64) -> RawEvent) {
    if !RECORDING.load(Ordering::Relaxed) {
        return;
    }
    if let Some(active) = slot().lock().ok().as_mut().and_then(|g| g.as_mut()) {
        let event = make(active.clock.now_ms());
        let _ = active.writer.write(&event);
    }
}

/// Watch what the OS has no events for: the pointer's shape and the front window.
fn spawn_watchers(stop: Arc<AtomicBool>) {
    let flag = stop.clone();
    std::thread::spawn(move || {
        let mut probe = super::shape::ShapeProbe::new();
        let mut last = None;
        while !flag.load(Ordering::Relaxed) {
            if RECORDING.load(Ordering::Relaxed) {
                let shape = probe.current();
                if shape.is_some() && shape != last {
                    last = shape;
                    record(|t| RawEvent::shape(t, shape.unwrap_or("arrow")));
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }
    });
    std::thread::spawn(move || {
        let mut last = None;
        while !stop.load(Ordering::Relaxed) {
            if RECORDING.load(Ordering::Relaxed) {
                let front = crate::capture::windows::active();
                if front.is_some() && front != last {
                    let (app, title) = front.clone().unwrap_or_default();
                    last = front;
                    record(|t| RawEvent::focus(t, app, title));
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// The `rdev` callback. Runs on the listener thread for the app's lifetime.
///
/// `rdev` hands us a wrapper `Event`; the timestamp it carries is its own
/// (wall-clock), so we re-stamp against our clock instead — that is what keeps
/// the trail on the same timeline as the video.
fn handle_event(event: rdev::Event) {
    handle(event.event_type);
}

/// The pointer moved, as told by the screen being shared.
#[cfg(target_os = "linux")]
pub fn pointer_at(x: f64, y: f64) {
    handle(rdev::EventType::MouseMove { x, y });
}

fn handle(event: rdev::EventType) {
    // Cheap rejection first, with no lock. Once a take has stopped there is
    // nothing to write, and bailing out here is what stops a live pointer from
    // starving `Tracker::stop` of the writer mutex (see `RECORDING`).
    if !RECORDING.load(Ordering::Relaxed) {
        return;
    }

    if DRAWING.load(Ordering::Relaxed) && belongs_to_drawing(&event) {
        return;
    }

    // Never let a panic in here kill the tap thread; a poisoned lock is treated
    // as "no recording", which is the safe answer.
    let Ok(mut guard) = slot().lock() else {
        return;
    };
    let Some(active) = guard.as_mut() else {
        return;
    };
    if active.stop.load(Ordering::Relaxed) {
        return;
    }

    let now = active.clock.now_ms();
    let Some(event) = to_raw(event, active, now) else {
        active.dropped += 1;
        return;
    };

    if let Err(e) = active.writer.write(&event) {
        // A failing disk should not spin the callback; report once and go quiet.
        eprintln!("[input] failed to append an event: {e}");
        active.stop.store(true, Ordering::SeqCst);
        return;
    }
    active.last_sample_ms = now;
    if now - active.last_flush_ms >= FLUSH_EVERY.as_millis() as f64 {
        active.last_flush_ms = now;
        let _ = active.writer.flush();
    }
}

/// Translate one platform event, updating the cached cursor position.
fn to_raw(event: rdev::EventType, active: &mut Active, now: f64) -> Option<RawEvent> {
    let last = active.last;
    match event {
        rdev::EventType::MouseMove { x, y } => {
            let at = ScreenPoint { x, y };
            let moved = (at.x - last.x).abs() > 0.01 || (at.y - last.y).abs() > 0.01;
            if moved {
                active.last = at;
            }
            // Throttle, but never swallow the first sample of a take.
            if moved && now - active.last_sample_ms < SAMPLE_INTERVAL.as_millis() as f64 {
                return None;
            }
            Some(RawEvent::cursor_move(now, at.x, at.y))
        }
        rdev::EventType::ButtonPress(button) => Some(RawEvent::button(
            now,
            EventKind::MouseDown,
            button_name(button),
            last.x,
            last.y,
        )),
        rdev::EventType::ButtonRelease(button) => Some(RawEvent::button(
            now,
            EventKind::MouseUp,
            button_name(button),
            last.x,
            last.y,
        )),
        rdev::EventType::KeyPress(key) => {
            let name = format!("{key:?}");
            if is_modifier(&name) {
                active.held.insert(name.clone());
            }
            let key = private_key(&name, !active.held.is_empty());
            Some(RawEvent::key(now, EventKind::KeyDown, key))
        }
        rdev::EventType::KeyRelease(key) => {
            let name = format!("{key:?}");
            let shortcut = !active.held.is_empty();
            active.held.remove(&name);
            Some(RawEvent::key(now, EventKind::KeyUp, private_key(&name, shortcut)))
        }
        // Scrolling is not part of the schema and not interesting to zoom on.
        // Returning `None` here means "throttled away", which is exactly the
        // accounting we want — it does not inflate the dropped counter's meaning.
        rdev::EventType::Wheel { .. } => {
            // Only "something scrolled here", for pacing; at most ten a second.
            if now - active.last_scroll_ms < 100.0 {
                return None;
            }
            active.last_scroll_ms = now;
            Some(RawEvent::scroll(now, last.x, last.y))
        }
    }
}

fn button_name(button: rdev::Button) -> MouseButtonName {
    match button {
        rdev::Button::Left => MouseButtonName::Left,
        rdev::Button::Right => MouseButtonName::Right,
        rdev::Button::Middle => MouseButtonName::Middle,
        _ => MouseButtonName::Unknown,
    }
}

/// Keys that turn a key press into a shortcut. Shift alone does not: it is part
/// of ordinary typing.
fn is_modifier(name: &str) -> bool {
    ["Control", "Meta", "Alt"].iter().any(|m| name.starts_with(m))
}

/// The key name that is safe to store.
///
/// A list of letter keys *is* the text that was typed, passwords included. So a
/// character is only named as part of a shortcut; otherwise the file just says
/// that some key was pressed, which is all the sounds and pacing need.
fn private_key(name: &str, shortcut: bool) -> KeyName {
    const HARMLESS: [&str; 24] = [
        "Return", "Escape", "Tab", "Space", "Backspace", "Delete", "UpArrow", "DownArrow",
        "LeftArrow", "RightArrow", "Home", "End", "PageUp", "PageDown", "ShiftLeft", "ShiftRight",
        "ControlLeft", "ControlRight", "MetaLeft", "MetaRight", "Alt", "AltGr", "CapsLock", "Insert",
    ];
    let function = name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok();
    if shortcut || function || HARMLESS.contains(&name) {
        KeyName::from_platform(name)
    } else {
        KeyName::Named("Hidden".into())
    }
}

/// Best-effort flush of anything still buffered, for the error paths.
pub fn flush_active() {
    if let Ok(mut guard) = slot().lock() {
        if let Some(active) = guard.as_mut() {
            let _ = active.writer.flush();
            let _ = std::io::stderr().flush();
        }
    }
}

/// Serialises the tests that drive the process-wide listener state.
///
/// `RECORDING` and the writer `slot()` are global by design (the tap thread is a
/// process-lifetime singleton), so tests that install a writer have to take turns
/// — otherwise they race each other and report phantom passes or failures.
#[cfg(test)]
static LISTENER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::clock::Clock;
    use std::time::Instant;

    /// A throwaway `Active` whose writer goes to the void, so the pure
    /// translation step can be tested without touching the OS listener.
    fn active(last: ScreenPoint, last_sample_ms: f64) -> Active {
        Active {
            stop: Arc::new(AtomicBool::new(false)),
            clock: Arc::new(Clock::start()),
            writer: EventWriter::create(Path::new("/dev/null")).unwrap(),
            last,
            last_sample_ms,
            last_flush_ms: 0.0,
            dropped: 0,
            held: Default::default(),
            last_scroll_ms: f64::NEG_INFINITY,
        }
    }

    #[test]
    fn mouse_move_updates_the_cached_position() {
        let mut state = active(ScreenPoint { x: 5.0, y: 5.0 }, f64::NEG_INFINITY);
        let event = to_raw(
            rdev::EventType::MouseMove { x: 40.0, y: 60.0 },
            &mut state,
            10.0,
        )
        .unwrap();
        assert_eq!(state.last, ScreenPoint { x: 40.0, y: 60.0 });
        let data = event.data.unwrap();
        assert_eq!((data.x, data.y), (Some(40.0), Some(60.0)));
        assert_eq!(event.kind, EventKind::CursorMove);
    }

    #[test]
    fn a_pen_moves_but_does_not_click_or_type() {
        use rdev::EventType::*;
        assert!(belongs_to_drawing(&ButtonPress(rdev::Button::Left)) && belongs_to_drawing(&KeyPress(rdev::Key::Num1)));
        // Letting go of the shortcut that took the pen out has to be noticed.
        assert!(!belongs_to_drawing(&MouseMove { x: 1.0, y: 1.0 }) && !belongs_to_drawing(&KeyRelease(rdev::Key::ShiftLeft)));
    }

    #[test]
    fn rapid_moves_are_throttled_to_60hz() {
        let mut state = active(ScreenPoint { x: 0.0, y: 0.0 }, 100.0);
        // 5 ms after the last write: inside the 16.6 ms window, so dropped.
        assert!(to_raw(rdev::EventType::MouseMove { x: 10.0, y: 10.0 }, &mut state, 105.0).is_none());
        // 20 ms after the last write: kept.
        assert!(to_raw(rdev::EventType::MouseMove { x: 20.0, y: 20.0 }, &mut state, 120.0).is_some());
    }

    #[test]
    fn clicks_are_never_throttled_and_carry_the_last_position() {
        let mut state = active(ScreenPoint { x: 100.0, y: 200.0 }, 100.0);
        let down = to_raw(rdev::EventType::ButtonPress(rdev::Button::Left), &mut state, 101.0).unwrap();
        let up = to_raw(rdev::EventType::ButtonRelease(rdev::Button::Left), &mut state, 150.0).unwrap();
        assert_eq!(down.kind, EventKind::MouseDown);
        assert_eq!(up.kind, EventKind::MouseUp);
        let data = down.data.unwrap();
        assert_eq!((data.x, data.y), (Some(100.0), Some(200.0)));
        assert_eq!(data.button, Some(MouseButtonName::Left));
    }

    #[test]
    fn maps_platform_button_names() {
        assert_eq!(button_name(rdev::Button::Left), MouseButtonName::Left);
        assert_eq!(button_name(rdev::Button::Middle), MouseButtonName::Middle);
        assert_eq!(button_name(rdev::Button::Unknown(9)), MouseButtonName::Unknown);
    }

    /// The regression that left a stopped take hanging on "Finishing…".
    ///
    /// The tap callback used to take the writer mutex before checking whether a
    /// take was still running, so a moving pointer kept re-acquiring it and
    /// starved `Tracker::stop` of the lock it needs to close the file. Holding
    /// the lock here reproduces the contention; the callback must still return
    /// promptly because it rejects on the lock-free gate.
    #[test]
    fn the_tap_callback_never_contends_for_the_writer_lock_when_idle() {
        let _serialised = LISTENER_TEST_LOCK.lock().unwrap();
        RECORDING.store(false, Ordering::SeqCst);

        // Hold the writer lock for the duration, as a busy callback would.
        let held = slot().lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            for _ in 0..100 {
                handle_event(rdev::Event {
                    time: std::time::SystemTime::now(),
                    name: None,
                    event_type: rdev::EventType::MouseMove { x: 1.0, y: 2.0 },
                });
            }
            let _ = tx.send(());
        });

        let returned = rx.recv_timeout(Duration::from_secs(5)).is_ok();
        drop(held);
        assert!(
            returned,
            "the tap callback blocked on the writer lock when no take was running"
        );
    }

    /// `stop` must be able to take the writer lock promptly, and must leave the
    /// gate closed afterwards so the callback stays out of the way.
    #[test]
    fn stopping_closes_the_gate_and_releases_the_writer() {
        let _serialised = LISTENER_TEST_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("revate-tracker-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // Install a writer by hand rather than via `Tracker::start`, which would
        // need a live OS event tap.
        let stop = Arc::new(AtomicBool::new(false));
        *slot().lock().unwrap() = Some(Active {
            stop: stop.clone(),
            clock: Arc::new(Clock::start()),
            writer: EventWriter::create(&dir.join(EVENTS_FILE)).unwrap(),
            last: ScreenPoint { x: 0.0, y: 0.0 },
            last_sample_ms: f64::NEG_INFINITY,
            last_flush_ms: 0.0,
            dropped: 0,
            held: Default::default(),
            last_scroll_ms: f64::NEG_INFINITY,
        });
        RECORDING.store(true, Ordering::SeqCst);

        // A realistic stop: the tap thread is hammering the callback the whole
        // time, exactly as it is during a real take with a moving pointer.
        let tapping = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    handle_event(rdev::Event {
                        time: std::time::SystemTime::now(),
                        name: None,
                        event_type: rdev::EventType::MouseMove { x: 5.0, y: 5.0 },
                    });
                }
            })
        };

        let started = Instant::now();
        stop.store(true, Ordering::SeqCst);
        RECORDING.store(false, Ordering::SeqCst);
        let taken = slot().lock().unwrap().take();
        let elapsed = started.elapsed();

        tapping.join().unwrap();
        assert!(taken.is_some(), "the writer should have been taken");
        assert!(
            elapsed < Duration::from_secs(2),
            "taking the writer took {elapsed:?} — the tap is starving the stop"
        );
        assert!(!RECORDING.load(Ordering::SeqCst), "the gate must be closed");

        std::fs::remove_dir_all(&dir).ok();
    }
}
