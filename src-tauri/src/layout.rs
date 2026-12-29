//! Where the recording sits on the finished picture.

use crate::edit::Edit;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
}

/// The camera: `scale` about the canvas point `(x, y)` shown at the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}

impl View {
    pub fn point(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x) * self.scale, (y - self.y) * self.scale)
    }

    pub fn rect(&self, r: Rect) -> Rect {
        let (x, y) = self.point(r.x, r.y);
        Rect { x, y, w: r.w * self.scale, h: r.h * self.scale }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    /// The kept part of the recording, as fractions of its frame.
    pub crop: Rect,
    /// Where that part is drawn before any zoom, in canvas pixels.
    pub screen: Rect,
    /// The recording with the window drawn around it, if any.
    pub outer: Rect,
    /// Everything the camera may show; larger than the canvas in fill mode.
    pub world: Rect,
}

impl Layout {
    /// `short_side` is the output resolution (1080 for "1080p"); `None` keeps
    /// the recording's own.
    pub fn new(edit: &Edit, source: (u32, u32), short_side: Option<u32>) -> Self {
        let [cx, cy, cw, ch] = edit.frame.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let crop = Rect { x: cx, y: cy, w: cw, h: ch };
        let kept = (source.0 as f64 * cw, source.1 as f64 * ch);
        let content = kept.0 / kept.1.max(1.0);
        let fill = edit.frame.fill;
        // Height of the window's title bar, in widths of the recording. There
        // is no room for one when the recording fills the canvas.
        let bar = match edit.frame.window.as_str() {
            _ if fill || edit.frame.background == "none" => 0.0,
            "mac" | "windows" => 0.03,
            "browser" => 0.042,
            _ => 0.0,
        };
        let framed = 1.0 / (1.0 / content + bar);
        let aspect = match edit.frame.aspect.split_once(':') {
            Some((a, b)) => match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(a), Ok(b)) if a > 0.0 && b > 0.0 => a / b,
                _ => content,
            },
            None => content,
        };
        let short = short_side.map_or(kept.0.min(kept.1), f64::from).max(64.0);
        let even = |v: f64| ((v / 2.0).round() as u32 * 2).clamp(16, 8192);
        let (width, height) = if aspect >= 1.0 {
            (even(short * aspect), even(short))
        } else {
            (even(short), even(short / aspect))
        };
        let (w, h) = (width as f64, height as f64);

        let bare = edit.frame.background == "none";
        let pad = if bare { 0.0 } else { edit.frame.padding * w.min(h) };
        let room = Rect { x: pad, y: pad, w: w - 2.0 * pad, h: h - 2.0 * pad };
        let wider = framed > room.w / room.h;
        // Fit touches the room on its tight side, fill on its loose side.
        let (sw, sh) = if wider != fill {
            (room.w, room.w / framed)
        } else {
            (room.h * framed, room.h)
        };
        let outer = Rect { x: (w - sw) / 2.0, y: (h - sh) / 2.0, w: sw, h: sh };
        let screen = Rect { y: outer.y + bar * sw, h: sh - bar * sw, ..outer };
        let left = (screen.x - pad).min(0.0);
        let top = (screen.y - pad).min(0.0);
        let world = Rect { x: left, y: top, w: w - 2.0 * left, h: h - 2.0 * top };
        Self { width, height, crop, screen, outer, world }
    }

    /// A position in the recorded frame, on the un-zoomed canvas.
    pub fn place(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.screen.x + (x - self.crop.x) / self.crop.w * self.screen.w,
            self.screen.y + (y - self.crop.y) / self.crop.h * self.screen.h,
        )
    }

    /// True when the canvas cannot show the whole recording at once.
    pub fn pans(&self) -> bool {
        self.world.w > self.width as f64 + 1.0 || self.world.h > self.height as f64 + 1.0
    }

    /// The view for a zoom level and a pan of 0–1 on each axis. Because pan is
    /// relative to the slack, no combination can show anything outside the world.
    pub fn view(&self, zoom: f64, pan: (f64, f64)) -> View {
        let slack_x = (self.world.w - self.width as f64 / zoom).max(0.0);
        let slack_y = (self.world.h - self.height as f64 / zoom).max(0.0);
        View {
            scale: zoom,
            x: self.world.x + slack_x * pan.0,
            y: self.world.y + slack_y * pan.1,
        }
    }

    /// The pan that centres canvas point `(x, y)` as far as the world allows.
    pub fn pan_to(&self, zoom: f64, x: f64, y: f64) -> (f64, f64) {
        let axis = |target: f64, start: f64, world: f64, canvas: f64| {
            let slack = world - canvas / zoom;
            if slack <= 1e-6 {
                0.5
            } else {
                ((target - canvas / zoom / 2.0 - start) / slack).clamp(0.0, 1.0)
            }
        };
        (
            axis(x, self.world.x, self.world.w, self.width as f64),
            axis(y, self.world.y, self.world.h, self.height as f64),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(aspect: &str, fill: bool, padding: f64) -> Edit {
        let mut edit = Edit::default();
        edit.frame.aspect = aspect.into();
        edit.frame.fill = fill;
        edit.frame.padding = padding;
        edit
    }

    #[test]
    fn a_landscape_recording_fits_into_a_vertical_canvas() {
        let layout = Layout::new(&edit("9:16", false, 0.0), (1920, 1080), Some(1080));
        assert_eq!((layout.width, layout.height), (1080, 1920));
        assert!((layout.screen.w - 1080.0).abs() < 0.01 && layout.screen.h < 620.0);
        assert!(!layout.pans());
    }

    #[test]
    fn fill_covers_the_canvas_and_can_pan() {
        let layout = Layout::new(&edit("9:16", true, 0.0), (1920, 1080), Some(1080));
        assert!((layout.screen.h - 1920.0).abs() < 0.01 && layout.screen.w > 3400.0);
        assert!(layout.pans());
        let left = layout.view(1.0, (0.0, 0.5)).rect(layout.screen);
        let right = layout.view(1.0, (1.0, 0.5)).rect(layout.screen);
        assert!(left.x.abs() < 0.01);
        assert!((right.right() - 1080.0).abs() < 0.01);
    }

    #[test]
    fn a_window_leaves_the_recording_undistorted() {
        let mut edit = edit("16:9", false, 0.1);
        edit.frame.window = "browser".into();
        let layout = Layout::new(&edit, (1920, 1080), Some(1080));
        assert!((layout.screen.w / layout.screen.h - 16.0 / 9.0).abs() < 0.001);
        assert!(layout.screen.y > layout.outer.y + 40.0);
        assert!((layout.screen.bottom() - layout.outer.bottom()).abs() < 0.01);
    }

    #[test]
    fn the_camera_centres_a_point_but_never_leaves_the_world() {
        let layout = Layout::new(&edit("source", false, 0.0), (1920, 1080), None);
        let centre = layout.pan_to(2.0, 960.0, 540.0);
        assert_eq!(layout.view(2.0, centre).point(960.0, 540.0), (960.0, 540.0));
        assert_eq!(layout.pan_to(2.0, 0.0, 0.0), (0.0, 0.0));
    }
}
