//! Clicks and keys on Wayland, where no app is told about them.
//!
//! They can be read from the devices themselves, which Linux allows only for
//! members of the `input` group. Without that, a recording still has the
//! pointer's movement; only clicks and shortcuts are missing.

use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rdev::{Button, EventType, Key};

const DEVICES: &str = "/dev/input";
/// `struct input_event`: a time, then type, code and value.
const EVENT: usize = size_of::<libc::input_event>();
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const REL_WHEEL: u16 = 8;
const BTN_LEFT: u16 = 0x110;
const KEY_A: u16 = 30;

/// Devices this user may read, which have mouse buttons or letters.
fn open(folder: &Path) -> Vec<File> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter_map(|e| File::open(e.path()).ok())
        .filter(|f| has_key(f, BTN_LEFT) || has_key(f, KEY_A))
        .collect()
}

fn has_key(device: &File, code: u16) -> bool {
    let mut bits = [0u8; 96];
    // EVIOCGBIT(EV_KEY, 96)
    let request = (2u64 << 30) | ((bits.len() as u64) << 16) | ((b'E' as u64) << 8) | (0x20 + EV_KEY as u64);
    let got = unsafe { libc::ioctl(device.as_raw_fd(), request as _, bits.as_mut_ptr()) };
    got > 0 && bits[code as usize / 8] & (1 << (code % 8)) != 0
}

/// Whether clicks can be recorded.
pub fn can_see_clicks() -> bool {
    open(Path::new(DEVICES)).iter().any(|f| has_key(f, BTN_LEFT))
}

/// Pass on clicks, keys and scrolling until told to stop.
pub fn listen(stop: Arc<AtomicBool>, tell: fn(EventType)) {
    let devices = open(Path::new(DEVICES));
    if !devices.is_empty() {
        std::thread::spawn(move || read(devices, &stop, tell));
    }
}

fn read(mut devices: Vec<File>, stop: &AtomicBool, tell: impl Fn(EventType)) {
    let mut buffer = [0u8; EVENT * 32];
    while !stop.load(Ordering::Relaxed) && !devices.is_empty() {
        let mut waiting: Vec<libc::pollfd> = devices
            .iter()
            .map(|f| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 })
            .collect();
        let ready = unsafe { libc::poll(waiting.as_mut_ptr(), waiting.len() as _, 200) };
        if ready <= 0 {
            continue;
        }
        let mut index = 0;
        devices.retain_mut(|device| {
            let state = waiting[index].revents;
            index += 1;
            if state == 0 {
                return true;
            }
            // An unplugged device reads as an error or as empty.
            match device.read(&mut buffer) {
                Ok(n) if n > 0 => {
                    buffer[..n].chunks_exact(EVENT).filter_map(translate).for_each(&tell);
                    true
                }
                _ => false,
            }
        });
    }
}

fn translate(event: &[u8]) -> Option<EventType> {
    let tail = &event[EVENT - 8..];
    let kind = u16::from_ne_bytes([tail[0], tail[1]]);
    let code = u16::from_ne_bytes([tail[2], tail[3]]);
    let value = i32::from_ne_bytes([tail[4], tail[5], tail[6], tail[7]]);
    if kind == EV_REL && code == REL_WHEEL {
        return Some(EventType::Wheel { delta_x: 0, delta_y: value as i64 });
    }
    if kind != EV_KEY {
        return None;
    }
    let button = match code {
        0x110 => Some(Button::Left),
        0x111 => Some(Button::Right),
        0x112 => Some(Button::Middle),
        // Other buttons, touches and pens.
        0x100.. => return None,
        _ => None,
    };
    Some(match (button, value) {
        (Some(button), 0) => EventType::ButtonRelease(button),
        (Some(button), _) => EventType::ButtonPress(button),
        (None, 0) => EventType::KeyRelease(key(code)),
        // Two is a held key repeating.
        (None, _) => EventType::KeyPress(key(code)),
    })
}

fn key(code: u16) -> Key {
    use Key::*;
    const KEYS: [(u16, Key); 85] = [
        (1, Escape), (2, Num1), (3, Num2), (4, Num3), (5, Num4), (6, Num5), (7, Num6), (8, Num7),
        (9, Num8), (10, Num9), (11, Num0), (12, Minus), (13, Equal), (14, Backspace), (15, Tab),
        (16, KeyQ), (17, KeyW), (18, KeyE), (19, KeyR), (20, KeyT), (21, KeyY), (22, KeyU),
        (23, KeyI), (24, KeyO), (25, KeyP), (26, LeftBracket), (27, RightBracket), (28, Return),
        (29, ControlLeft), (30, KeyA), (31, KeyS), (32, KeyD), (33, KeyF), (34, KeyG), (35, KeyH),
        (36, KeyJ), (37, KeyK), (38, KeyL), (39, SemiColon), (40, Quote), (41, BackQuote),
        (42, ShiftLeft), (43, BackSlash), (44, KeyZ), (45, KeyX), (46, KeyC), (47, KeyV),
        (48, KeyB), (49, KeyN), (50, KeyM), (51, Comma), (52, Dot), (53, Slash), (54, ShiftRight),
        (56, Alt), (57, Space), (58, CapsLock), (59, F1), (60, F2), (61, F3), (62, F4), (63, F5),
        (64, F6), (65, F7), (66, F8), (67, F9), (68, F10), (69, NumLock), (70, ScrollLock),
        (86, IntlBackslash), (87, F11), (88, F12), (97, ControlRight), (99, PrintScreen),
        (100, AltGr), (102, Home), (103, UpArrow), (104, PageUp), (105, LeftArrow),
        (106, RightArrow), (107, End), (108, DownArrow), (109, PageDown), (111, Delete),
        (125, MetaLeft),
    ];
    KEYS.into_iter().find(|(c, _)| *c == code).map_or(Unknown(code as u32), |(_, key)| key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::sync::mpsc;

    fn event(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut out = vec![0; EVENT - 8];
        out.extend(kind.to_ne_bytes());
        out.extend(code.to_ne_bytes());
        out.extend(value.to_ne_bytes());
        out
    }

    /// The library's events cannot be compared, but print clearly.
    fn told(kind: u16, code: u16, value: i32) -> String {
        translate(&event(kind, code, value)).map_or("nothing".into(), |e| format!("{e:?}"))
    }

    #[test]
    fn device_events_become_clicks_and_keys() {
        assert_eq!(told(1, 0x110, 1), "ButtonPress(Left)");
        assert_eq!(told(1, 0x111, 0), "ButtonRelease(Right)");
        assert_eq!(told(1, 46, 1), "KeyPress(KeyC)");
        assert_eq!(told(1, 29, 0), "KeyRelease(ControlLeft)");
        assert!(told(2, 8, -1).starts_with("Wheel"));
        // Movement, the end of a report, and a finger touching the pad.
        assert_eq!(told(2, 0, 5), "nothing");
        assert_eq!(told(0, 0, 0), "nothing");
        assert_eq!(told(1, 0x14a, 1), "nothing");
    }

    #[test]
    fn devices_are_read_until_they_are_unplugged() {
        let mut ends = [0; 2];
        assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
        let (device, mut plug) = unsafe {
            (File::from(OwnedFd::from_raw_fd(ends[0])), File::from(OwnedFd::from_raw_fd(ends[1])))
        };
        plug.write_all(&[event(1, 0x110, 1), event(0, 0, 0), event(1, 0x110, 0)].concat()).unwrap();
        drop(plug);
        let (send, seen) = mpsc::channel();
        read(vec![device], &AtomicBool::new(false), |e| send.send(e).unwrap());
        drop(send);
        let seen: Vec<_> = seen.iter().map(|e| format!("{e:?}")).collect();
        assert_eq!(seen, ["ButtonPress(Left)", "ButtonRelease(Left)"]);
    }
}
