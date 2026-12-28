//! The recorded pointer and keyboard trail in video terms: seconds, and
//! positions as fractions of the recorded frame.

use std::path::Path;

use crate::events::reader::read_session_events;
use crate::input::event::{InputEvent, InputEventKind};
use crate::layout::Rect;
use crate::utils::capture_meta::{read_capture_meta, CaptureMeta};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub t: f64,
    pub x: f64,
    pub y: f64,
}

/// A press and its release.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Click {
    pub t: f64,
    pub up: f64,
    pub x: f64,
    pub y: f64,
    /// What was clicked, once somebody has looked.
    pub target: Option<Rect>,
}

/// A shortcut such as `Ctrl + C`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    pub t: f64,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct Trail {
    pub moves: Vec<Point>,
    pub clicks: Vec<Click>,
    pub scrolls: Vec<f64>,
    pub keys: Vec<f64>,
    pub shortcuts: Vec<Shortcut>,
    /// When the pointer took each shape.
    pub shapes: Vec<(f64, String)>,
    /// When each window came to the front.
    pub focus: Vec<(f64, String, String)>,
    pub markers: Vec<f64>,
    /// Clicks could not be seen, so their absence means nothing.
    pub clicks_unknown: bool,
}

impl Trail {
    pub fn load(dir: &Path) -> Self {
        match read_capture_meta(dir) {
            Some(meta) if !meta.cursor_baked_in => {
                let mut out = Self::build(&read_session_events(dir).events, &meta);
                if let Some(targets) = crate::target::load(dir, out.clicks.len()) {
                    out.clicks.iter_mut().zip(targets).for_each(|(click, target)| click.target = target);
                }
                out
            }
            _ => Self::default(),
        }
    }

    /// Like [`Trail::load`], looking at what was clicked first if needed.
    pub fn complete(dir: &Path) -> Self {
        if let Err(error) = crate::target::ensure(dir) {
            eprintln!("[target] what was clicked is not known: {error:#}");
        }
        Self::load(dir)
    }

    pub fn build(events: &[InputEvent], meta: &CaptureMeta) -> Self {
        let mut out = Self { clicks_unknown: meta.clicks_unknown, ..Self::default() };
        let area = meta.source_rect();
        // Positions outside the recorded area are kept: the pointer should glide
        // off the edge, not vanish at it.
        let place = |x: f64, y: f64| {
            (
                (x * meta.primary_scale_factor - area.x as f64) / area.width.max(1) as f64,
                (y * meta.primary_scale_factor - area.y as f64) / area.height.max(1) as f64,
            )
        };
        let inside = |x: f64, y: f64| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
        let mut held: Vec<String> = Vec::new();
        for event in events {
            let t = event.t / 1000.0;
            if let Some(at) = event.position() {
                let (x, y) = place(at.x, at.y);
                out.moves.push(Point { t, x, y });
            }
            match &event.kind {
                InputEventKind::MouseDown { at, .. } => {
                    let (x, y) = place(at.x, at.y);
                    if inside(x, y) {
                        out.clicks.push(Click { t, up: t + 0.12, x, y, target: None });
                    }
                }
                InputEventKind::MouseUp { .. } => {
                    if let Some(click) = out.clicks.last_mut() {
                        click.up = click.up.max(t);
                    }
                }
                InputEventKind::Scroll { .. } => out.scrolls.push(t),
                InputEventKind::KeyDown { key } => {
                    let name = key.to_wire();
                    match modifier(&name) {
                        Some(modifier) => {
                            if !held.iter().any(|h| h == modifier) {
                                held.push(modifier.to_string());
                            }
                        }
                        None => {
                            out.keys.push(t);
                            let real = held.iter().any(|h| h != "Shift");
                            if real && !name.contains("Hidden") {
                                let mut parts = held.clone();
                                parts.push(pretty_key(&name));
                                let label = parts.join(" + ");
                                if meta.own_keys.iter().any(|own| same_keys(own, &parts)) {
                                    continue;
                                }
                                // A held key repeats; one badge is enough.
                                let repeat = out
                                    .shortcuts
                                    .last()
                                    .is_some_and(|s| s.label == label && t - s.t < 0.6);
                                if !repeat {
                                    out.shortcuts.push(Shortcut { t, label });
                                }
                            }
                        }
                    }
                }
                InputEventKind::KeyUp { key } => {
                    if let Some(modifier) = modifier(&key.to_wire()) {
                        held.retain(|h| h != modifier);
                    }
                }
                InputEventKind::CursorShape { shape } => out.shapes.push((t, shape.clone())),
                InputEventKind::WindowFocus { app, title } => {
                    out.focus.push((t, app.clone(), title.clone()))
                }
                InputEventKind::Marker => out.markers.push(t),
                InputEventKind::CursorMove { .. } => {}
            }
        }
        out
    }

    pub fn has_pointer(&self) -> bool {
        !self.moves.is_empty()
    }

    /// The recorded position, interpolated. Long gaps hold still and then jump,
    /// because a pointer that sent no events was not moving.
    pub fn position(&self, t: f64) -> Option<(f64, f64)> {
        let next = self.moves.partition_point(|p| p.t <= t);
        let Some(before) = next.checked_sub(1).map(|i| self.moves[i]) else {
            return self.moves.first().map(|p| (p.x, p.y));
        };
        let Some(after) = self.moves.get(next) else {
            return Some((before.x, before.y));
        };
        let from = before.t.max(after.t - 0.1);
        if t <= from {
            return Some((before.x, before.y));
        }
        let k = (t - from) / (after.t - from).max(1e-6);
        Some((before.x + (after.x - before.x) * k, before.y + (after.y - before.y) * k))
    }

    pub fn shape(&self, t: f64) -> &str {
        let index = self.shapes.partition_point(|(at, _)| *at <= t);
        index.checked_sub(1).map_or("arrow", |i| self.shapes[i].1.as_str())
    }
}

/// Whichever was pressed first.
fn same_keys(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|key| b.contains(key))
}

/// A shortcut from the settings, such as `Control+Shift+Digit2`, as the keys of
/// a recording are named.
pub fn shown_keys(shortcut: &str) -> Vec<String> {
    let name = |key: &str| match key {
        "Super" => "Meta".to_string(),
        "Enter" => "Return".into(),
        "Period" => "Dot".into(),
        _ => match (key.strip_prefix("Digit"), key.strip_prefix("Arrow")) {
            (Some(digit), _) => format!("Num{digit}"),
            (_, Some(way)) => format!("{way}Arrow"),
            _ => key.to_string(),
        },
    };
    shortcut.split('+').map(name).map(|key| modifier(&key).map_or_else(|| pretty_key(&key), str::to_string)).collect()
}

fn modifier(name: &str) -> Option<&'static str> {
    let mac = cfg!(target_os = "macos");
    if name.contains("Control") {
        Some("Ctrl")
    } else if name.contains("Meta") {
        Some(if mac { "Cmd" } else if cfg!(windows) { "Win" } else { "Super" })
    } else if name.contains("Alt") {
        Some(if mac { "Option" } else { "Alt" })
    } else if name.contains("Shift") {
        Some("Shift")
    } else {
        None
    }
}

fn pretty_key(name: &str) -> String {
    let name = name.strip_prefix("char:").unwrap_or(name);
    let name = name.strip_prefix("named:").unwrap_or(name);
    let name = name.strip_prefix("Key").filter(|n| n.len() == 1).unwrap_or(name);
    let name = name.strip_prefix("Num").filter(|n| n.len() == 1).unwrap_or(name);
    match name {
        "Return" => "Enter".into(),
        "Escape" => "Esc".into(),
        "UpArrow" => "↑".into(),
        "DownArrow" => "↓".into(),
        "LeftArrow" => "←".into(),
        "RightArrow" => "→".into(),
        "Comma" => ",".into(),
        "Dot" => ".".into(),
        "Slash" => "/".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_steer_revate_are_not_shown() {
        let press = |key: &str| {
            ["ShiftLeft", "ControlLeft", key].map(|k| format!("{{\"t\":100,\"type\":\"key_down\",\"data\":{{\"key\":\"{k}\"}}}}\n")).concat()
        };
        let shown = |key: &str| {
            let own_keys = vec![shown_keys("Control+Shift+Digit5"), shown_keys("Control+Shift+KeyM")];
            let meta = CaptureMeta { own_keys, ..meta() };
            Trail::build(&parse_lines(&press(key)).events, &meta).shortcuts.len()
        };
        assert_eq!((shown("Num5"), shown("KeyM")), (0, 0));
        assert_eq!((shown("Num6"), shown("KeyN")), (1, 1));
    }

    use crate::events::reader::parse_lines;
    use crate::utils::capture_meta::PixelRect;

    pub fn meta() -> CaptureMeta {
        CaptureMeta {
            display: PixelRect::new(0, 0, 1000, 500),
            primary_scale_factor: 1.0,
            region: None,
            fps: 30,
            cursor_baked_in: false, clicks_unknown: false, own_keys: Vec::new(),
        }
    }

    #[test]
    fn positions_become_fractions_and_clicks_pair_up() {
        let log = parse_lines(
            "{\"t\":100,\"type\":\"cursor_move\",\"data\":{\"x\":500,\"y\":250}}\n\
             {\"t\":200,\"type\":\"mouse_down\",\"data\":{\"x\":500,\"y\":250,\"button\":\"left\"}}\n\
             {\"t\":900,\"type\":\"mouse_up\",\"data\":{\"x\":600,\"y\":250,\"button\":\"left\"}}\n",
        );
        let trail = Trail::build(&log.events, &meta());
        assert_eq!(trail.clicks, vec![Click { t: 0.2, up: 0.9, x: 0.5, y: 0.5, target: None }]);
        assert_eq!(trail.position(0.15), Some((0.5, 0.5)));
        assert_eq!(trail.position(5.0), Some((0.6, 0.5)));
    }

    #[test]
    fn a_still_pointer_does_not_drift_towards_its_next_move() {
        let trail = Trail {
            moves: vec![Point { t: 0.0, x: 0.0, y: 0.0 }, Point { t: 10.0, x: 1.0, y: 0.0 }],
            ..Trail::default()
        };
        assert_eq!(trail.position(5.0), Some((0.0, 0.0)));
        assert!((trail.position(9.95).unwrap().0 - 0.5).abs() < 1e-6);
    }
}
