//! Drawing one finished frame.
//!
//! The preview and the export both call [`Renderer::render`]; the only thing
//! that differs is the canvas size. Every position is a fraction, so a small
//! preview is a faithful miniature of the 4K export.

pub mod art;
pub mod image;

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;

use crate::edit::{parse_color, Edit, Overlay, Zoom};
use crate::layout::{Layout, Rect, View};
use crate::motion::{smoothstep, Motion, Pose};
use crate::plan::plan_zooms;
use crate::timeline::Timeline;
use crate::trail::Trail;
use art::{Pointer, TextStyle};
use image::{draw_sprite, paint, place_rounded, rounded_distance, smear, Image};

/// How long a click effect lasts, in seconds of finished video.
const CLICK_SECONDS: f64 = 0.55;
const KEY_SECONDS: f64 = 1.5;
/// Fraction of a frame the virtual shutter stays open at full motion blur.
const SHUTTER: f64 = 1.1;

pub struct Renderer {
    edit: Edit,
    pub layout: Layout,
    pub timeline: Timeline,
    trail: Trail,
    motion: Motion,
    /// Clicks and shortcuts on the finished timeline.
    clicks: Vec<(f64, f64, f64)>,
    shortcuts: Vec<(f64, String)>,
    frame_seconds: f64,
    background: Image,
    /// Background with the shadow for one position of the recording.
    base: Option<(Rect, Image)>,
    pointers: HashMap<(String, u32), Pointer>,
    sprites: HashMap<String, Image>,
}

/// The zooms in effect: planned from the clicks, or edited by hand.
pub fn active_zooms(edit: &Edit, trail: &Trail, duration: f64) -> Vec<Zoom> {
    match (edit.zoom.enabled, edit.zoom.auto) {
        (false, _) => Vec::new(),
        (true, true) => plan_zooms(trail, edit.zoom.strength, duration),
        (true, false) => edit.zoom.items.clone(),
    }
}

impl Renderer {
    /// `source` is the recording's size and `duration` its length in seconds.
    pub fn new(
        dir: &Path,
        edit: Edit,
        trail: Trail,
        source: (u32, u32),
        duration: f64,
        short_side: Option<u32>,
        fps: f64,
    ) -> Self {
        let edit = edit.sanitized(duration);
        let layout = Layout::new(&edit, source, short_side);
        let timeline = Timeline::new(&edit.clips);
        let zooms = active_zooms(&edit, &trail, duration);
        let motion = Motion::solve(&edit, &zooms, &trail, &timeline, &layout);
        let clicks = trail
            .clicks
            .iter()
            .filter_map(|c| Some((timeline.to_output(c.t)?, c.x, c.y)))
            .collect();
        let shortcuts = trail
            .shortcuts
            .iter()
            .filter_map(|s| Some((timeline.to_output(s.t)?, s.label.clone())))
            .collect();
        let background = background(dir, &edit, layout.width, layout.height);
        Self {
            edit,
            layout,
            timeline,
            trail,
            motion,
            clicks,
            shortcuts,
            frame_seconds: 1.0 / fps.max(1.0),
            background,
            base: None,
            pointers: HashMap::new(),
            sprites: HashMap::new(),
        }
    }

    pub fn duration(&self) -> f64 {
        self.timeline.duration()
    }

    /// Where the recording is on the canvas at `t`, zoom included.
    pub fn screen_rect(&self, t: f64) -> Rect {
        self.view(&self.motion.at(t)).rect(self.layout.screen)
    }

    fn view(&self, pose: &Pose) -> View {
        self.layout.view(pose.zoom, pose.pan)
    }

    /// Draw the finished video at `t` from the recorded pictures for that time.
    pub fn render(&mut self, t: f64, screen: &Image, camera: Option<&Image>) -> Image {
        let pose = self.motion.at(t);
        let source_time = self.timeline.to_source(t);
        let view = self.view(&pose);
        let target = view.rect(self.layout.screen);

        let hidden = self.hide_regions(screen, source_time);
        let screen = hidden.as_ref().unwrap_or(screen);

        let mut canvas = self.base(target, view.scale);
        self.draw_screen(&mut canvas, screen, t, target, view.scale);
        self.draw_click_effects(&mut canvas, t, &view);
        self.draw_spotlight(&mut canvas, &pose, &view, source_time);
        self.draw_overlays(&mut canvas, source_time, &view);
        self.draw_pointer(&mut canvas, t, source_time, &pose);
        if let Some(camera) = camera {
            self.draw_camera(&mut canvas, camera, pose.zoom);
        }
        self.draw_keys(&mut canvas, t);
        self.draw_captions(&mut canvas, source_time);
        canvas
    }

    /// Blur, pixelate and hide regions, applied to the recording itself so that
    /// no later step can show what was underneath.
    fn hide_regions(&self, screen: &Image, t: f64) -> Option<Image> {
        let regions: Vec<&Overlay> = self
            .edit
            .overlays
            .iter()
            .filter(|o| matches!(o.kind.as_str(), "blur" | "pixelate" | "hide"))
            .filter(|o| t >= o.start && t < o.end)
            .collect();
        if regions.is_empty() {
            return None;
        }
        let mut out = screen.clone();
        for region in regions {
            obscure(&mut out, region);
        }
        Some(out)
    }

    fn radius(&self, scale: f64) -> f64 {
        if self.edit.frame.background == "none" {
            return 0.0;
        }
        self.edit.frame.radius * self.layout.screen.w.min(self.layout.screen.h) * scale
    }

    /// Background and shadow. Most frames have no camera motion, so the last
    /// result is kept.
    fn base(&mut self, target: Rect, scale: f64) -> Image {
        if let Some((rect, image)) = &self.base {
            if *rect == target {
                return image.clone();
            }
        }
        let mut canvas = self.background.clone();
        let strength = self.edit.frame.shadow;
        if strength > 0.0 && self.edit.frame.background != "none" {
            shadow(&mut canvas, target, self.radius(scale), 0.05 * self.short_side() * scale, strength);
        }
        self.base = Some((target, canvas.clone()));
        canvas
    }

    fn short_side(&self) -> f64 {
        self.layout.width.min(self.layout.height) as f64
    }

    fn draw_screen(&self, canvas: &mut Image, screen: &Image, t: f64, target: Rect, scale: f64) {
        let left = target.x.floor().max(0.0);
        let top = target.y.floor().max(0.0);
        let right = target.right().ceil().min(self.layout.width as f64);
        let bottom = target.bottom().ceil().min(self.layout.height as f64);
        if right - left < 1.0 || bottom - top < 1.0 {
            return;
        }
        let window = Rect { x: left, y: top, w: right - left, h: bottom - top };
        let sample = |at: Rect| self.sample_screen(screen, at, window);

        let blur = self.edit.zoom.motion_blur;
        let shutter = self.frame_seconds * SHUTTER * blur;
        let from = self.view(&self.motion.at(t - shutter / 2.0)).rect(self.layout.screen);
        let to = self.view(&self.motion.at(t + shutter / 2.0)).rect(self.layout.screen);
        let travel = [from.x - to.x, from.y - to.y, from.right() - to.right(), from.bottom() - to.bottom()]
            .iter()
            .fold(0.0f64, |m, d| m.max(d.abs()));
        let picture = if travel < 1.5 {
            sample(target)
        } else {
            let count = (travel / 1.5).ceil().clamp(2.0, 9.0) as usize;
            let mix = |a: f64, b: f64, k: f64| a + (b - a) * k;
            let layers: Vec<Image> = (0..count)
                .into_par_iter()
                .map(|i| {
                    let k = i as f64 / (count - 1) as f64;
                    sample(Rect {
                        x: mix(from.x, to.x, k),
                        y: mix(from.y, to.y, k),
                        w: mix(from.w, to.w, k),
                        h: mix(from.h, to.h, k),
                    })
                })
                .collect();
            average(&layers)
        };
        place_rounded(canvas, &picture, left as i64, top as i64, target, self.radius(scale));
    }

    /// The part of the recording seen through `window` when it is laid out at `at`.
    fn sample_screen(&self, screen: &Image, at: Rect, window: Rect) -> Image {
        let crop = self.layout.crop;
        let (sw, sh) = (screen.width as f64, screen.height as f64);
        let (kx, ky) = (crop.w * sw / at.w, crop.h * sh / at.h);
        let area = Rect {
            x: crop.x * sw + (window.x - at.x) * kx,
            y: crop.y * sh + (window.y - at.y) * ky,
            w: window.w * kx,
            h: window.h * ky,
        };
        screen.resample(area, window.w as u32, window.h as u32)
    }

    fn draw_click_effects(&self, canvas: &mut Image, t: f64, view: &View) {
        let effect = self.edit.cursor.click_effect.as_str();
        if effect == "none" || !self.edit.cursor.visible {
            return;
        }
        let color = parse_color(&self.edit.cursor.color);
        let unit = self.pointer_size(view.scale);
        for (at, x, y) in &self.clicks {
            let age = (t - at) / CLICK_SECONDS;
            if !(0.0..1.0).contains(&age) {
                continue;
            }
            let (px, py) = self.layout.place(*x, *y);
            let (px, py) = view.point(px, py);
            let grow = 1.0 - (1.0 - age).powi(3);
            let fade = 1.0 - smoothstep(age);
            let radius = unit * (0.25 + 0.95 * grow);
            let reach = radius + unit * 0.4;
            let bounds = Rect { x: px - reach, y: py - reach, w: reach * 2.0, h: reach * 2.0 };
            match effect {
                "pulse" => paint(canvas, bounds, color, |x, y| {
                    let d = (x - px).hypot(y - py);
                    (radius - d + 0.5).clamp(0.0, 1.0) * fade * 0.5
                }),
                "burst" => {
                    let width = unit * 0.075 * (1.0 - age * 0.6);
                    paint(canvas, bounds, color, |x, y| {
                        let (dx, dy) = (x - px, y - py);
                        let d = dx.hypot(dy);
                        let step = std::f64::consts::TAU / 8.0;
                        let angle = dy.atan2(dx);
                        let off = (angle - (angle / step).round() * step).sin().abs() * d;
                        let along = (d - radius * 0.72).abs() - radius * 0.22;
                        (0.5 - (off - width).max(along)).clamp(0.0, 1.0) * fade
                    });
                }
                _ => {
                    let width = unit * 0.09 * (1.0 - age * 0.7);
                    // A light edge keeps the ring visible on its own colour.
                    paint(canvas, bounds, [255, 255, 255], |x, y| {
                        let d = ((x - px).hypot(y - py) - radius).abs();
                        (width * 1.7 - d + 0.5).clamp(0.0, 1.0) * fade * 0.6
                    });
                    paint(canvas, bounds, color, |x, y| {
                        let d = ((x - px).hypot(y - py) - radius).abs();
                        (width - d + 0.5).clamp(0.0, 1.0) * fade * 0.95
                    });
                }
            }
        }
    }

    fn draw_spotlight(&self, canvas: &mut Image, pose: &Pose, view: &View, t: f64) {
        let full = Rect { x: 0.0, y: 0.0, w: canvas.width as f64, h: canvas.height as f64 };
        if self.edit.cursor.spotlight && self.edit.cursor.visible && self.trail.has_pointer() {
            let (x, y) = self.layout.place(pose.x, pose.y);
            let (x, y) = view.point(x, y);
            let radius = self.short_side() * 0.17 * view.scale.sqrt();
            let strength = 0.55 * pose.opacity;
            if strength > 0.01 {
                paint(canvas, full, [0, 0, 0], |px, py| {
                    smoothstep(((px - x).hypot(py - y) - radius) / (radius * 0.35)) * strength
                });
            }
        }
        for overlay in self.visible_overlays(t).filter(|o| o.kind == "spotlight") {
            let (rect, fade) = (self.overlay_rect(overlay, view), overlay_fade(overlay, t));
            let soft = self.short_side() * 0.01;
            paint(canvas, full, [0, 0, 0], |px, py| {
                smoothstep(rounded_distance(px, py, rect, soft * 1.5) / soft) * 0.6 * fade
            });
        }
    }

    fn visible_overlays(&self, t: f64) -> impl Iterator<Item = &Overlay> {
        self.edit.overlays.iter().filter(move |o| t >= o.start && t < o.end)
    }

    fn overlay_rect(&self, overlay: &Overlay, view: &View) -> Rect {
        let (x0, y0) = self.layout.place(overlay.x, overlay.y);
        let (x1, y1) = self.layout.place(overlay.x + overlay.width, overlay.y + overlay.height);
        let (x, y) = view.point(x0.min(x1), y0.min(y1));
        Rect { x, y, w: (x1 - x0).abs() * view.scale, h: (y1 - y0).abs() * view.scale }
    }

    fn draw_overlays(&mut self, canvas: &mut Image, t: f64, view: &View) {
        let overlays: Vec<Overlay> = self.visible_overlays(t).cloned().collect();
        for overlay in overlays {
            let rect = self.overlay_rect(&overlay, view);
            let fade = overlay_fade(&overlay, t);
            let line = self.short_side() * 0.0055 * view.scale;
            match overlay.kind.as_str() {
                "box" => {
                    let color = parse_color(&overlay.color);
                    let outer = Rect {
                        x: rect.x - line,
                        y: rect.y - line,
                        w: rect.w + 2.0 * line,
                        h: rect.h + 2.0 * line,
                    };
                    paint(canvas, outer, color, |x, y| {
                        let d = rounded_distance(x, y, rect, line * 2.5).abs() - line / 2.0;
                        (0.5 - d).clamp(0.0, 1.0) * fade
                    });
                }
                "arrow" => {
                    let dx = rect.w * overlay.width.signum();
                    let dy = rect.h * overlay.height.signum();
                    let (sprite, margin) = art::arrow(dx, dy, &overlay.color, line * 1.5);
                    draw_sprite(canvas, &sprite, rect.x - margin, rect.y - margin, fade);
                }
                "text" => {
                    let size = (rect.h * 0.55).clamp(6.0, 600.0);
                    // Quantised, so a slow zoom reuses sprites.
                    let size = (size * 2.0).round() / 2.0;
                    let key = format!("t{size}|{}|{}", overlay.color, overlay.text);
                    let sprite = self.sprite(key, || {
                        art::text(
                            &overlay.text,
                            &TextStyle {
                                size,
                                color: &overlay.color,
                                look: "box",
                                max_width: rect.w.max(size * 3.0),
                                word: None,
                            },
                        )
                    });
                    let x = rect.x + (rect.w - sprite.width as f64) / 2.0;
                    let y = rect.y + (rect.h - sprite.height as f64) / 2.0;
                    draw_sprite(canvas, sprite, x, y + (1.0 - fade) * size * 0.3, fade);
                }
                _ => {}
            }
        }
    }

    fn sprite(&mut self, key: String, make: impl FnOnce() -> Image) -> &Image {
        // Captions of a long video would otherwise pile up.
        if self.sprites.len() > 64 && !self.sprites.contains_key(&key) {
            self.sprites.clear();
        }
        self.sprites.entry(key).or_insert_with(make)
    }

    /// Pixel size of the pointer's 32-unit grid.
    fn pointer_size(&self, scale: f64) -> f64 {
        let base = self.layout.screen.w.min(self.layout.screen.h / 0.5625) * 0.0165;
        base * self.edit.cursor.size * scale
    }

    fn draw_pointer(&mut self, canvas: &mut Image, t: f64, source_time: f64, pose: &Pose) {
        if !self.edit.cursor.visible || pose.opacity < 0.01 || !self.trail.has_pointer() {
            return;
        }
        let shape = if self.edit.cursor.shapes { self.trail.shape(source_time) } else { "arrow" };
        let press = if self.edit.cursor.press { 1.0 - 0.16 * pose.press } else { 1.0 };
        let size = (self.pointer_size(pose.zoom) * press).clamp(4.0, 1024.0);
        // Half-pixel steps: invisible, but lets a zoom reuse its sprites.
        let key = (shape.to_string(), (size * 2.0).round() as u32);
        if self.pointers.len() > 200 && !self.pointers.contains_key(&key) {
            self.pointers.clear();
        }
        let cursor = &self.edit.cursor;
        let pointer = self
            .pointers
            .entry(key.clone())
            .or_insert_with(|| art::pointer(&cursor.style, &cursor.color, &key.0, key.1 as f64 / 2.0));

        let layout = &self.layout;
        let motion = &self.motion;
        let place = |at: f64| {
            let pose = motion.at(at);
            let (x, y) = layout.place(pose.x, pose.y);
            let (x, y) = layout.view(pose.zoom, pose.pan).point(x, y);
            (x - pointer.hot.0, y - pointer.hot.1)
        };
        let shutter = self.frame_seconds * SHUTTER * cursor.motion_blur;
        let (a, b) = (place(t - shutter / 2.0), place(t + shutter / 2.0));
        let travel = (a.0 - b.0).hypot(a.1 - b.1);
        // A jump across a cut is not movement.
        if travel < 2.0 || travel > layout.width as f64 * 0.3 {
            let (x, y) = place(t);
            draw_sprite(canvas, &pointer.image, x, y, pose.opacity);
        } else {
            let count = (travel / 1.2).ceil().clamp(3.0, 40.0) as usize;
            let places: Vec<(f64, f64)> = (0..count)
                .map(|i| place(t + shutter * (i as f64 / (count - 1) as f64 - 0.5)))
                .collect();
            let (sprite, x, y) = smear(&pointer.image, &places);
            draw_sprite(canvas, &sprite, x, y, pose.opacity);
        }
    }

    fn draw_camera(&self, canvas: &mut Image, camera: &Image, zoom: f64) {
        let look = &self.edit.camera;
        if !look.visible {
            return;
        }
        let shrink = if look.shrink_on_zoom { 1.0 - 0.3 * (zoom - 1.0).clamp(0.0, 1.0) } else { 1.0 };
        let size = (self.short_side() * look.size * shrink).round().max(8.0);
        let (cw, ch) = (canvas.width as f64, canvas.height as f64);
        let edge = self.short_side() * 0.02;
        let limit = |centre: f64, span: f64| {
            let low = edge + size / 2.0;
            centre.clamp(low.min(span / 2.0), (span - low).max(span / 2.0)) - size / 2.0
        };
        let (x, y) = (limit(look.x * cw, cw).round(), limit(look.y * ch, ch).round());
        let radius = match look.shape.as_str() {
            "circle" => size / 2.0,
            "rounded" => size * 0.2,
            _ => 0.0,
        };
        let shape = Rect { x, y, w: size, h: size };
        if look.shadow > 0.0 {
            shadow(canvas, shape, radius, size * 0.12, look.shadow);
        }
        let (w, h) = (camera.width as f64, camera.height as f64);
        let side = w.min(h);
        let area = Rect { x: (w - side) / 2.0, y: (h - side) / 2.0, w: side, h: side };
        let mut picture = camera.resample(area, size as u32, size as u32);
        if look.mirror {
            let stride = picture.stride();
            for row in picture.data.chunks_exact_mut(stride) {
                let (pixels, _) = row.as_chunks_mut::<4>();
                pixels.reverse();
            }
        }
        place_rounded(canvas, &picture, x as i64, y as i64, shape, radius);
        if look.border > 0.0 {
            let width = size * 0.05 * look.border;
            paint(canvas, shape, parse_color(&look.border_color), |px, py| {
                let d = rounded_distance(px, py, shape, radius);
                (0.5 - d).clamp(0.0, 1.0) * (d + width + 0.5).clamp(0.0, 1.0)
            });
        }
    }

    fn draw_keys(&mut self, canvas: &mut Image, t: f64) {
        if !self.edit.show_keys {
            return;
        }
        let Some((at, label)) = self
            .shortcuts
            .iter()
            .rev()
            .find(|(at, _)| t >= *at && t < at + KEY_SECONDS)
            .cloned()
        else {
            return;
        };
        let age = t - at;
        let fade = smoothstep(age / 0.12) * (1.0 - smoothstep((age - KEY_SECONDS + 0.3) / 0.3));
        let size = self.short_side() * 0.026;
        let raise = if self.edit.captions.visible && !self.edit.captions.cues.is_empty() { 0.2 } else { 0.1 };
        let y = canvas.height as f64 - self.short_side() * raise;
        let x = canvas.width as f64 / 2.0;
        let sprite = self.sprite(format!("k{label}"), || art::keys(&label, size));
        let (w, h) = (sprite.width as f64, sprite.height as f64);
        draw_sprite(canvas, sprite, x - w / 2.0, y - h / 2.0 + (1.0 - fade) * h * 0.2, fade);
    }

    fn draw_captions(&mut self, canvas: &mut Image, t: f64) {
        let look = &self.edit.captions;
        if !look.visible {
            return;
        }
        let Some(cue) = look.cues.iter().find(|c| t >= c.start && t < c.end) else { return };
        let word = (look.style == "highlight").then(|| spoken_word(&cue.text, (t - cue.start) / (cue.end - cue.start)));
        let size = self.short_side() * 0.042 * look.size;
        let (text, style, color, y) = (cue.text.clone(), look.style.clone(), look.color.clone(), look.y);
        let max_width = canvas.width as f64 * 0.82;
        let sprite = self.sprite(format!("c{word:?}{text}"), || {
            art::text(&text, &TextStyle { size, color: &color, look: &style, max_width, word })
        });
        let (w, h) = (sprite.width as f64, sprite.height as f64);
        let top = (canvas.height as f64 * y - h / 2.0).clamp(0.0, (canvas.height as f64 - h).max(0.0));
        let left = (canvas.width as f64 - w) / 2.0;
        draw_sprite(canvas, sprite, left.round(), top.round(), 1.0);
    }
}

/// Which word is being said, assuming longer words take longer.
fn spoken_word(text: &str, progress: f64) -> usize {
    let words: Vec<usize> = text.split_whitespace().map(|w| w.chars().count() + 2).collect();
    let total: usize = words.iter().sum();
    let mut left = progress.clamp(0.0, 1.0) * total as f64;
    for (i, length) in words.iter().enumerate() {
        left -= *length as f64;
        if left < 0.0 {
            return i;
        }
    }
    words.len().saturating_sub(1)
}

fn overlay_fade(overlay: &Overlay, t: f64) -> f64 {
    smoothstep((t - overlay.start) / 0.2).min(smoothstep((overlay.end - t) / 0.2))
}

fn average(layers: &[Image]) -> Image {
    let Some(first) = layers.first() else { return Image::new(1, 1) };
    let mut out = Image::new(first.width, first.height);
    let count = layers.len() as u16;
    let stride = first.stride();
    out.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
        let mut sums = vec![0u16; stride];
        for layer in layers {
            for (sum, value) in sums.iter_mut().zip(&layer.data[y * stride..(y + 1) * stride]) {
                *sum += *value as u16;
            }
        }
        for (value, sum) in row.iter_mut().zip(&sums) {
            *value = (sum / count) as u8;
        }
    });
    out
}

/// A soft shadow under a rounded rectangle.
fn shadow(canvas: &mut Image, shape: Rect, radius: f64, size: f64, strength: f64) {
    let cast = Rect { y: shape.y + size * 0.35, ..shape };
    let reach = size * 2.2;
    let bounds = Rect {
        x: cast.x - reach,
        y: cast.y - reach,
        w: cast.w + 2.0 * reach,
        h: cast.h + 2.0 * reach,
    };
    // Nothing under the shape itself will be seen; skipping it saves most of the work.
    let deep = -(radius + 2.0);
    paint(canvas, bounds, [0, 0, 0], |x, y| {
        let inside = (shape.x - x).max(x - shape.right()).max(shape.y - y).max(y - shape.bottom());
        if inside < deep {
            return 0.0;
        }
        let d = rounded_distance(x, y, cast, radius);
        let k = ((d + size * 0.3) / size).max(0.0);
        (-1.6 * k * k).exp() * 0.62 * strength
    });
}

/// Destroy what a region shows.
fn obscure(image: &mut Image, region: &Overlay) {
    let (w, h) = (image.width as f64, image.height as f64);
    let (left, right) = (region.x.min(region.x + region.width), region.x.max(region.x + region.width));
    let (top, bottom) = (region.y.min(region.y + region.height), region.y.max(region.y + region.height));
    let x0 = (left * w).floor().clamp(0.0, w) as usize;
    let y0 = (top * h).floor().clamp(0.0, h) as usize;
    let x1 = (right * w).ceil().clamp(0.0, w) as usize;
    let y1 = (bottom * h).ceil().clamp(0.0, h) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = image.stride();
    let (bw, bh) = (x1 - x0, y1 - y0);
    let mut patch = Image::new(bw as u32, bh as u32);
    for y in 0..bh {
        let from = (y0 + y) * stride + x0 * 4;
        patch.data[y * bw * 4..(y + 1) * bw * 4].copy_from_slice(&image.data[from..from + bw * 4]);
    }
    let covered = match region.kind.as_str() {
        "blur" => patch.blur(((bw.min(bh) as f64 * 0.16).max(h * 0.008)) as usize),
        // One flat colour: unlike blur or pixels, nothing is left to recover.
        "hide" => {
            let mut sum = [0u64; 3];
            for pixel in patch.data.chunks_exact(4) {
                for c in 0..3 {
                    sum[c] += pixel[c] as u64;
                }
            }
            let n = (bw * bh) as u64;
            Image::filled(bw as u32, bh as u32, [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255])
        }
        _ => {
            let block = (h * 0.018).max(4.0);
            let small = (((bw as f64 / block).ceil() as u32).max(1), ((bh as f64 / block).ceil() as u32).max(1));
            let all = Rect { x: 0.0, y: 0.0, w: bw as f64, h: bh as f64 };
            let tiny = patch.resample(all, small.0, small.1);
            let mut out = Image::new(bw as u32, bh as u32);
            for y in 0..bh {
                for x in 0..bw {
                    let pixel = tiny.pixel(
                        (x as u32 * small.0 / bw as u32).min(small.0 - 1),
                        (y as u32 * small.1 / bh as u32).min(small.1 - 1),
                    );
                    out.data[(y * bw + x) * 4..(y * bw + x) * 4 + 4].copy_from_slice(&pixel);
                }
            }
            out
        }
    };
    for y in 0..bh {
        let to = (y0 + y) * stride + x0 * 4;
        image.data[to..to + bw * 4].copy_from_slice(&covered.data[y * bw * 4..(y + 1) * bw * 4]);
    }
}

fn background(dir: &Path, edit: &Edit, width: u32, height: u32) -> Image {
    let frame = &edit.frame;
    let [r, g, b] = parse_color(&frame.color);
    let mut image = match frame.background.as_str() {
        "none" => Image::filled(width, height, [0, 0, 0, 255]),
        "color" => return Image::filled(width, height, [r, g, b, 255]),
        "image" => match frame.image.as_deref().and_then(|name| load_picture(&dir.join(name))) {
            Some(picture) => {
                // Cover the canvas, like a desktop wallpaper.
                let (pw, ph) = (picture.width as f64, picture.height as f64);
                let scale = (width as f64 / pw).max(height as f64 / ph);
                let (w, h) = (width as f64 / scale, height as f64 / scale);
                picture.resample(Rect { x: (pw - w) / 2.0, y: (ph - h) / 2.0, w, h }, width, height)
            }
            None => art::gradient(&frame.gradient, width, height),
        },
        _ => art::gradient(&frame.gradient, width, height),
    };
    if frame.blur > 0.0 {
        image = image.blur((frame.blur * width.min(height) as f64 * 0.04) as usize);
    }
    image
}

/// Read a PNG or JPEG as an opaque picture.
pub fn load_picture(path: &Path) -> Option<Image> {
    let picture = ::image::open(path).ok()?.to_rgba8();
    let (width, height) = picture.dimensions();
    let mut data = picture.into_raw();
    for pixel in data.chunks_exact_mut(4) {
        let a = pixel[3] as u32;
        for c in &mut pixel[..3] {
            *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
        pixel[3] = 255;
    }
    Some(Image { width, height, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trail::{Click, Point};

    fn checker(w: u32, h: u32) -> Image {
        let mut image = Image::new(w, h);
        for (i, pixel) in image.data.chunks_exact_mut(4).enumerate() {
            let on = (i as u32 % w / 8 + i as u32 / w / 8) % 2 == 0;
            pixel.copy_from_slice(&if on { [240, 240, 240, 255] } else { [40, 40, 40, 255] });
        }
        image
    }

    fn trail() -> Trail {
        Trail {
            moves: vec![Point { t: 0.0, x: 0.2, y: 0.2 }, Point { t: 1.0, x: 0.5, y: 0.5 }],
            clicks: vec![Click { t: 1.0, up: 1.1, x: 0.5, y: 0.5 }],
            ..Trail::default()
        }
    }

    fn renderer(edit: Edit) -> Renderer {
        Renderer::new(Path::new("/nowhere"), edit, trail(), (640, 360), 5.0, Some(360), 30.0)
    }

    #[test]
    fn a_plain_edit_shows_the_recording_untouched() {
        let mut edit = Edit::default();
        edit.frame.background = "none".into();
        edit.cursor.visible = false;
        edit.zoom.enabled = false;
        let screen = checker(640, 360);
        let out = renderer(edit).render(0.5, &screen, None);
        assert_eq!((out.width, out.height), (640, 360));
        assert_eq!(out.pixel(100, 100), screen.pixel(100, 100));
        assert_eq!(out.pixel(500, 300), screen.pixel(500, 300));
    }

    #[test]
    fn a_click_draws_its_ring_in_the_chosen_colour() {
        let mut edit = Edit::default();
        edit.frame.background = "none".into();
        edit.zoom.enabled = false;
        edit.cursor.color = "#ff0000".into();
        edit.cursor.size = 4.0;
        let screen = Image::filled(640, 360, [0, 0, 0, 255]);
        let red = |image: &Image| image.data.chunks_exact(4).filter(|p| p[0] > 120 && p[1] < 60).count();
        let mut renderer = renderer(edit);
        assert_eq!(red(&renderer.render(0.5, &screen, None)), 0);
        assert!(red(&renderer.render(1.15, &screen, None)) > 40);
    }

    #[test]
    fn hidden_regions_leave_nothing_to_recover() {
        let mut edit = Edit::default();
        edit.frame.background = "none".into();
        edit.cursor.visible = false;
        edit.zoom.enabled = false;
        edit.overlays = vec![Overlay {
            kind: "hide".into(),
            end: 5.0,
            x: 0.25,
            y: 0.25,
            width: 0.5,
            height: 0.5,
            ..Overlay::default()
        }];
        let out = renderer(edit).render(1.0, &checker(640, 360), None);
        let first = out.pixel(200, 120);
        for (x, y) in [(180, 100), (320, 180), (460, 260)] {
            assert_eq!(out.pixel(x, y), first);
        }
        assert_ne!(out.pixel(20, 20), out.pixel(28, 20));
    }

    #[test]
    fn preview_and_export_sizes_show_the_same_picture() {
        let screen = checker(640, 360);
        let make = |side| {
            Renderer::new(Path::new("/nowhere"), Edit::default(), trail(), (640, 360), 5.0, Some(side), 30.0)
        };
        let (mut small, mut large) = (make(180), make(720));
        let a = small.render(1.6, &screen, None);
        let b = large.render(1.6, &screen, None);
        let all = Rect { x: 0.0, y: 0.0, w: b.width as f64, h: b.height as f64 };
        let b = b.resample(all, a.width, a.height);
        let error: u64 = a.data.iter().zip(&b.data).map(|(x, y)| x.abs_diff(*y) as u64).sum();
        assert!((error as f64 / a.data.len() as f64) < 9.0, "mean error {}", error as f64 / a.data.len() as f64);
    }
}
