//! Drawing one finished frame.
//!
//! The preview and the export both call [`Renderer::render`]; the only thing
//! that differs is the canvas size. Every position is a fraction, so a small
//! preview is a faithful miniature of the 4K export.

pub mod art;
pub mod image;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use rayon::prelude::*;

use crate::ai::person::PersonFinder;
use crate::edit::{parse_color, project_file, Edit, Overlay, Zoom};
use crate::layout::{Layout, Rect, View};
use crate::media::FrameSource;
use crate::motion::{smoothstep, Motion, Pose};
use crate::plan::plan_zooms;
use crate::timeline::Timeline;
use crate::trail::Trail;
use art::{Pointer, TextStyle};
use image::{draw_sprite, grade, paint, place_rounded, rounded_distance, smear, transition, Image, Turn};

/// How long a click effect lasts, in seconds of finished video.
const CLICK_SECONDS: f64 = 0.55;
const KEY_SECONDS: f64 = 1.5;
/// How long moving into and out of a scene takes.
const SCENE_SECONDS: f64 = 0.7;
/// The recording's largest turn, in radians.
const MAX_TURN: f64 = 0.5;
/// Fraction of a frame the virtual shutter stays open at full motion blur.
const SHUTTER: f64 = 1.1;

/// The arrangement at one moment. Each part goes from 0 to 1 as it takes over.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Stage {
    /// Webcam fills the video.
    camera: f64,
    /// Recording and webcam side by side.
    split: f64,
    /// Webcam gone.
    screen: f64,
    turn: f64,
    tilt: f64,
}

pub struct Renderer {
    dir: PathBuf,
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
    /// Imported pictures by file name; `None` when one cannot be read.
    pictures: HashMap<String, Option<Image>>,
    title_bar: Option<Image>,
    has_camera: bool,
    person: PersonFinder,
    /// Length of the recording.
    duration: f64,
    /// The picture a transition starts from, and its time.
    held: Option<(f64, Image)>,
}

/// The zooms in effect: planned from the clicks, or edited by hand.
pub fn active_zooms(edit: &Edit, trail: &Trail, duration: f64) -> Vec<Zoom> {
    match (edit.zoom.enabled, edit.zoom.auto) {
        (false, _) => Vec::new(),
        (true, true) => plan_zooms(trail, edit.zoom.strength, edit.zoom.smart, duration),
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
        let title_bar = (layout.screen.y > layout.outer.y).then(|| {
            let frame = &edit.frame;
            // Drawn twice as large, so it stays sharp while zoomed in.
            let height = (layout.screen.y - layout.outer.y) * 2.0;
            art::title_bar(&frame.window, frame.light_window, &frame.title, layout.outer.w * 2.0, height)
        });
        Self {
            dir: dir.to_path_buf(),
            pictures: HashMap::new(),
            title_bar,
            has_camera: dir.join(crate::capture::session::CAMERA_FILE).exists(),
            held: None,
            person: PersonFinder::default(),
            duration,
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
        self.view(t).rect(self.layout.screen)
    }

    fn view(&self, t: f64) -> View {
        let pose = self.motion.at(t);
        let split = self.stage(self.timeline.to_source(t)).split;
        if split <= 0.0 {
            return self.layout.view(pose.zoom, pose.pan);
        }
        // Side by side leaves no room to zoom, so zooms ease out meanwhile.
        // Then shrink and move the picture until the recording fits its half.
        let view = self.layout.view(1.0 + (pose.zoom - 1.0) * (1.0 - split), pose.pan);
        let (room, _) = self.halves();
        let now = view.rect(self.layout.outer);
        let scale = 1.0 + ((room.w / now.w).min(room.h / now.h) - 1.0) * split;
        let middle = |start: f64, size: f64, room_start: f64, room_size: f64| {
            let from = start + size / 2.0;
            from + (room_start + room_size / 2.0 - from) * split
        };
        let left = middle(now.x, now.w, room.x, room.w) - now.w * scale / 2.0;
        let top = middle(now.y, now.h, room.y, room.h) - now.h * scale / 2.0;
        let total = view.scale * scale;
        View {
            scale: total,
            x: self.layout.outer.x - left / total,
            y: self.layout.outer.y - top / total,
        }
    }

    /// Where the recording and the webcam go when they are side by side.
    fn halves(&self) -> (Rect, Rect) {
        let (w, h) = (self.layout.width as f64, self.layout.height as f64);
        let gap = self.short_side() * 0.045;
        if w >= h {
            let camera = (w * 0.27).max(h * 0.36);
            let screen = w - camera - 3.0 * gap;
            // The webcam is as tall as the recording beside it, but not a sliver.
            let outer = self.layout.outer;
            let tall = (outer.h * (screen / outer.w).min((h - 2.0 * gap) / outer.h)).max(camera * 1.1);
            (
                Rect { x: gap, y: gap, w: screen, h: h - 2.0 * gap },
                Rect { x: 2.0 * gap + screen, y: (h - tall) / 2.0, w: camera, h: tall },
            )
        } else {
            let half = (h - 3.0 * gap) / 2.0;
            (
                Rect { x: gap, y: gap, w: w - 2.0 * gap, h: half },
                Rect { x: gap, y: 2.0 * gap + half, w: w - 2.0 * gap, h: half },
            )
        }
    }

    fn stage(&self, source_time: f64) -> Stage {
        let mut stage = Stage::default();
        let Some(scene) = self.edit.scenes.iter().find(|s| source_time >= s.start && (source_time < s.end || s.end > self.duration - 0.05)) else {
            return stage;
        };
        let length = SCENE_SECONDS.min((scene.end - scene.start) / 2.0).max(0.01);
        // Nothing to glide from at the very start, or to at the very end.
        let enter = if scene.start < 0.05 { 1.0 } else { smoothstep((source_time - scene.start) / length) };
        let last = scene.end > self.duration - 0.05;
        let leave = if last { 1.0 } else { smoothstep((scene.end - source_time) / length) };
        let weight = enter.min(leave);
        stage.turn = scene.turn * weight;
        stage.tilt = scene.tilt * weight;
        if self.has_camera {
            match scene.layout.as_str() {
                "camera" => stage.camera = weight,
                "split" => stage.split = weight,
                "screen" => stage.screen = weight,
                _ => {}
            }
        }
        stage
    }

    /// The finished picture at `t`, transitions included, straight from the
    /// recording.
    pub fn frame(&mut self, t: f64, screen: &mut FrameSource, camera: Option<&mut FrameSource>) -> Result<Image> {
        let mut camera = camera;
        let Some(passage) = self.timeline.passage(t) else {
            self.held = None;
            return self.frame_at(t, screen, camera);
        };
        let from = match self.held.take() {
            Some((at, image)) if at == passage.from => image,
            _ => self.frame_at(passage.from, screen, camera.as_deref_mut())?,
        };
        let to = self.frame_at(t, screen, camera)?;
        let out = transition(&from, &to, &passage.kind, passage.progress);
        self.held = Some((passage.from, from));
        Ok(out)
    }

    fn frame_at(&mut self, t: f64, screen: &mut FrameSource, camera: Option<&mut FrameSource>) -> Result<Image> {
        let at = self.timeline.to_source(t);
        let camera = camera.map(|c| c.at(at)).transpose()?;
        Ok(self.render(t, screen.at(at)?, camera))
    }

    /// Draw the finished video at `t` from the recorded pictures for that time.
    pub fn render(&mut self, t: f64, screen: &Image, camera: Option<&Image>) -> Image {
        let pose = self.motion.at(t);
        let source_time = self.timeline.to_source(t);
        let view = self.view(t);
        let outer = view.rect(self.layout.outer);
        let stage = self.stage(source_time);
        let turned = stage.turn.abs() + stage.tilt.abs() > 0.004;

        let hidden = self.hide_regions(screen, source_time);
        let screen = hidden.as_ref().unwrap_or(screen);

        // Turning the recording turns everything drawn on it, but not the
        // background, so then its shadow is cast afterwards.
        let mut canvas = if turned { self.background.clone() } else { self.base(outer, view.scale) };
        self.draw_screen(&mut canvas, screen, t, &view);
        self.draw_click_effects(&mut canvas, t, &view);
        self.draw_spotlight(&mut canvas, &pose, &view, source_time);
        self.draw_overlays(&mut canvas, source_time, &view);
        self.draw_pointer(&mut canvas, t, source_time, &pose);
        if turned {
            canvas = self.turn(&canvas, outer, view.scale, &stage);
        }
        if let Some(camera) = camera {
            let remove = self.edit.camera.background == "remove";
            let changed = if remove || self.edit.camera.background == "blur" {
                // Only as large as it will be shown.
                let (w, h) = (camera.width as f64, camera.height as f64);
                let needed = if stage.camera > 0.0 || stage.split > 0.0 {
                    (self.layout.width as f64 / w).max(self.layout.height as f64 / h)
                } else {
                    self.short_side() * self.edit.camera.size / w.min(h)
                };
                let small = (needed < 0.9).then(|| {
                    let whole = Rect { x: 0.0, y: 0.0, w, h };
                    camera.resample(whole, (w * needed).ceil().max(2.0) as u32, (h * needed).ceil().max(2.0) as u32)
                });
                self.person
                    .apply(small.as_ref().unwrap_or(camera), remove)
                    .map_err(|error| eprintln!("[render] the webcam background stays: {error}"))
                    .ok()
            } else {
                None
            };
            let cut_out = remove && changed.is_some();
            self.draw_camera(&mut canvas, changed.as_deref().unwrap_or(camera), pose.zoom, &stage, cut_out);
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

    /// See the flat picture from an angle.
    fn turn(&self, flat: &Image, outer: Rect, scale: f64, stage: &Stage) -> Image {
        let (w, h) = (flat.width as f64, flat.height as f64);
        let (turn, tilt) = (stage.turn * MAX_TURN, stage.tilt * MAX_TURN);
        // While zoomed in, the recording runs off the canvas. Come closer by as
        // much as the far side recedes, or its missing part would show.
        let covers = |size: f64, canvas: f64| smoothstep((size / canvas - 0.96) / 0.2);
        let far = |angle: f64, size: f64| (1.0 + size / 2.0 * angle.abs().sin() / (1.7 * w.max(h))) / angle.cos();
        let needed = far(turn, w).max(far(tilt, h));
        let grow = 1.0 + (needed * needed - 1.0) * covers(outer.w, w).max(covers(outer.h, h));
        let mut out = self.background.clone();
        let radius = self.radius(scale);
        let size = 0.05 * self.short_side() * scale;
        let strength = if self.edit.frame.background == "none" { 0.0 } else { self.edit.frame.shadow };
        Turn::new(turn, tilt, (w, h), grow).draw(&mut out, flat, outer, radius, |x, y| {
            shade(x, y, outer, radius, size, strength)
        });
        out
    }

    fn short_side(&self) -> f64 {
        self.layout.width.min(self.layout.height) as f64
    }

    fn draw_screen(&self, canvas: &mut Image, screen: &Image, t: f64, view: &View) {
        let target = view.rect(self.layout.screen);
        let outer = view.rect(self.layout.outer);
        let radius = self.radius(view.scale);
        self.draw_title_bar(canvas, outer, target, radius);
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
        let from = self.view(t - shutter / 2.0).rect(self.layout.screen);
        let to = self.view(t + shutter / 2.0).rect(self.layout.screen);
        let travel = [from.x - to.x, from.y - to.y, from.right() - to.right(), from.bottom() - to.bottom()]
            .iter()
            .fold(0.0f64, |m, d| m.max(d.abs()));
        let mut picture = if travel < 1.5 {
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
        grade(&mut picture, &self.edit.frame.grade);
        place_rounded(canvas, &picture, left as i64, top as i64, outer, radius);
        let border = self.edit.frame.border;
        if border > 0.0 && self.edit.frame.background != "none" {
            let width = self.short_side() * 0.012 * border * view.scale;
            let color = parse_color(&self.edit.frame.border_color);
            let inner = Rect { x: outer.x + width, y: outer.y + width, w: outer.w - 2.0 * width, h: outer.h - 2.0 * width };
            paint(canvas, outer, color, |x, y| {
                if x > inner.x + radius && x < inner.right() - radius && y > inner.y && y < inner.bottom() {
                    return 0.0;
                }
                let d = rounded_distance(x, y, outer, radius);
                (0.5 - d).clamp(0.0, 1.0) * (d + width + 0.5).clamp(0.0, 1.0)
            });
        }
    }

    fn draw_title_bar(&self, canvas: &mut Image, outer: Rect, screen: Rect, radius: f64) {
        let Some(bar) = &self.title_bar else { return };
        let left = outer.x.floor().max(0.0);
        let top = outer.y.floor().max(0.0);
        let right = outer.right().ceil().min(self.layout.width as f64);
        // One pixel under the recording, so no line shows between them.
        let bottom = (screen.y.ceil() + 1.0).min(self.layout.height as f64);
        if right - left < 1.0 || bottom - top < 1.0 {
            return;
        }
        let (kx, ky) = (bar.width as f64 / outer.w, bar.height as f64 / (screen.y - outer.y));
        let area =
            Rect { x: (left - outer.x) * kx, y: (top - outer.y) * ky, w: (right - left) * kx, h: (bottom - top) * ky };
        let picture = bar.resample(area, (right - left) as u32, (bottom - top) as u32);
        place_rounded(canvas, &picture, left as i64, top as i64, outer, radius);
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
                    let text = if overlay.animation == "type" {
                        typed(&overlay.text, t - overlay.start)
                    } else {
                        overlay.text.clone()
                    };
                    // Growing sprites are quantised too.
                    let grow = if overlay.animation == "pop" { pop(t - overlay.start) } else { 1.0 };
                    let size = (size * grow * 2.0).round().max(8.0) / 2.0;
                    let key = format!("t{size}|{}|{}|{text}", overlay.style, overlay.color);
                    let sprite = self.sprite(key, || {
                        art::text(
                            &text,
                            &TextStyle {
                                size,
                                color: &overlay.color,
                                look: &overlay.style,
                                max_width: (rect.w * grow).max(size * 3.0),
                                word: None,
                            },
                        )
                    });
                    let x = rect.x + (rect.w - sprite.width as f64) / 2.0;
                    let y = rect.y + (rect.h - sprite.height as f64) / 2.0;
                    let rise = if overlay.animation == "slide" { 2.2 } else { 0.3 };
                    let fade = if overlay.animation == "type" { fade.max(((overlay.end - t) / 0.2).min(1.0)) } else { fade };
                    draw_sprite(canvas, sprite, x, y + (1.0 - fade) * size * rise, fade);
                }
                "image" => {
                    let Some(name) = overlay.file.clone() else { continue };
                    let dir = &self.dir;
                    let picture = self
                        .pictures
                        .entry(name.clone())
                        .or_insert_with(|| load_sprite(&project_file(dir, &name)?));
                    let Some(picture) = picture else { continue };
                    let grow = if overlay.animation == "pop" { pop(t - overlay.start) } else { 1.0 };
                    let (pw, ph) = (picture.width as f64, picture.height as f64);
                    let fit = (rect.w / pw).min(rect.h / ph) * grow;
                    let (w, h) = ((pw * fit).round().clamp(1.0, 8192.0), (ph * fit).round().clamp(1.0, 8192.0));
                    let key = format!("i{w}x{h}|{name}");
                    let whole = Rect { x: 0.0, y: 0.0, w: pw, h: ph };
                    if !self.sprites.contains_key(&key) {
                        let scaled = picture.resample(whole, w as u32, h as u32);
                        self.sprite(key.clone(), || scaled);
                    }
                    let x = rect.x + (rect.w - w) / 2.0;
                    let y = rect.y + (rect.h - h) / 2.0;
                    let rise = if overlay.animation == "slide" { h * 0.3 } else { 0.0 };
                    draw_sprite(canvas, &self.sprites[&key], x, y + (1.0 - fade) * rise, fade);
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
        let size = (self.pointer_size(self.view(t).scale) * press).clamp(4.0, 1024.0);
        // Half-pixel steps: invisible, but lets a zoom reuse its sprites.
        let key = (shape.to_string(), (size * 2.0).round() as u32);
        if self.pointers.len() > 200 && !self.pointers.contains_key(&key) {
            self.pointers.clear();
        }
        let cursor = &self.edit.cursor;
        if !self.pointers.contains_key(&key) {
            let pointer = art::pointer(&cursor.style, &cursor.color, &key.0, key.1 as f64 / 2.0);
            self.pointers.insert(key.clone(), pointer);
        }
        let pointer = &self.pointers[&key];
        let layout = &self.layout;
        let motion = &self.motion;
        let place = |at: f64| {
            let pose = motion.at(at);
            let (x, y) = layout.place(pose.x, pose.y);
            let (x, y) = self.view(at).point(x, y);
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

    fn draw_camera(&self, canvas: &mut Image, camera: &Image, zoom: f64, stage: &Stage, cut_out: bool) {
        let look = &self.edit.camera;
        // An otherwise hidden webcam grows out of its corner for its scenes.
        let presence = if look.visible { 1.0 - stage.screen } else { stage.camera.max(stage.split) };
        if presence < 0.02 {
            return;
        }
        let shrink = if look.shrink_on_zoom { 1.0 - 0.3 * (zoom - 1.0).clamp(0.0, 1.0) } else { 1.0 };
        let size = (self.short_side() * look.size * shrink * presence).round().max(8.0);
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
        let mix = |a: f64, b: f64, k: f64| a + (b - a) * k;
        let (goal, goal_radius, k) = if stage.camera > 0.0 {
            (Rect { x: 0.0, y: 0.0, w: cw, h: ch }, 0.0, stage.camera)
        } else {
            (self.halves().1, self.radius(1.0).max(self.short_side() * 0.012), stage.split)
        };
        let left = mix(x, goal.x, k).round();
        let top = mix(y, goal.y, k).round();
        let shape = Rect {
            x: left,
            y: top,
            w: (mix(x + size, goal.right(), k).round() - left).max(2.0),
            h: (mix(y + size, goal.bottom(), k).round() - top).max(2.0),
        };
        let radius = mix(radius, goal_radius, k);
        let size = shape.w.min(shape.h);
        if look.shadow > 0.0 && stage.camera < 0.98 && !cut_out {
            shadow(canvas, shape, radius, size * 0.12, look.shadow);
        }
        // Cover the shape without stretching.
        let (w, h) = (camera.width as f64, camera.height as f64);
        let scale = (shape.w / w).max(shape.h / h);
        let (aw, ah) = (shape.w / scale, shape.h / scale);
        let area = Rect { x: (w - aw) / 2.0, y: (h - ah) / 2.0, w: aw, h: ah };
        let mut picture = camera.resample(area, shape.w as u32, shape.h as u32);
        grade(&mut picture, &look.grade);
        if look.mirror {
            let stride = picture.stride();
            for row in picture.data.chunks_exact_mut(stride) {
                let (pixels, _) = row.as_chunks_mut::<4>();
                pixels.reverse();
            }
        }
        if cut_out {
            // No bubble: just the person, standing on the video.
            draw_sprite(canvas, &picture, shape.x, shape.y, 1.0);
            return;
        }
        place_rounded(canvas, &picture, shape.x as i64, shape.y as i64, shape, radius);
        if look.border > 0.0 && stage.camera < 0.98 {
            let width = size * 0.05 * look.border * (1.0 - stage.camera);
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

/// How big something popping up is, with a little overshoot.
fn pop(age: f64) -> f64 {
    let k = (age / 0.38).clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * k.powi(3) + 1.7 * k.powi(2)
}

/// The part of a text that has been typed so far.
fn typed(text: &str, age: f64) -> String {
    text.chars().take((age * 22.0) as usize + 1).collect()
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

/// How dark the shadow of `shape` is at a point.
fn shade(x: f64, y: f64, shape: Rect, radius: f64, size: f64, strength: f64) -> f64 {
    let cast = Rect { y: shape.y + size * 0.35, ..shape };
    let d = rounded_distance(x, y, cast, radius);
    let k = ((d + size * 0.3) / size.max(1e-6)).max(0.0);
    (-1.6 * k * k).exp() * 0.62 * strength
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
        shade(x, y, shape, radius, size, strength)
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
        "image" => match frame.image.as_deref().and_then(|name| load_picture(&project_file(dir, name)?)) {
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

/// Read a picture for drawing on top, keeping what is see-through.
fn load_sprite(path: &Path) -> Option<Image> {
    let picture = ::image::open(path).ok()?.to_rgba8();
    let (width, height) = picture.dimensions();
    let mut data = picture.into_raw();
    for pixel in data.chunks_exact_mut(4) {
        let a = pixel[3] as u32;
        for c in &mut pixel[..3] {
            *c = (*c as u32 * a / 255) as u8;
        }
    }
    Some(Image { width, height, data })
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
    use crate::edit::Scene;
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
            clicks: vec![Click { t: 1.0, up: 1.1, x: 0.5, y: 0.5, target: None }],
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

    fn with_scene(layout: &str, turn: f64) -> Renderer {
        let mut edit = Edit::default();
        edit.cursor.visible = false;
        edit.zoom.enabled = false;
        edit.scenes = vec![Scene { start: 1.0, end: 4.0, layout: layout.into(), turn, ..Scene::default() }];
        let mut out = renderer(edit);
        out.has_camera = true;
        out
    }

    #[test]
    fn scenes_rearrange_the_webcam_and_give_it_back() {
        let screen = Image::filled(640, 360, [0, 0, 0, 255]);
        let camera = Image::filled(320, 240, [250, 0, 0, 255]);
        let red = |image: &Image| {
            let count = image.data.chunks_exact(4).filter(|p| p[0] > 240 && p[1] < 10 && p[2] < 10).count();
            count as f64 / (640.0 * 360.0)
        };
        let mut full = with_scene("camera", 0.0);
        let bubble = red(&full.render(0.5, &screen, Some(&camera)));
        assert!(bubble > 0.01 && bubble < 0.1, "{bubble}");
        assert!(red(&full.render(2.5, &screen, Some(&camera))) > 0.99);
        assert_eq!(red(&full.render(4.5, &screen, Some(&camera))), bubble);
        let side = red(&with_scene("split", 0.0).render(2.5, &screen, Some(&camera)));
        assert!(side > 0.1 && side < 0.35, "{side}");
        assert_eq!(red(&with_scene("screen", 0.0).render(2.5, &screen, Some(&camera))), 0.0);
    }

    #[test]
    fn side_by_side_never_overlaps_even_while_zoomed() {
        for (aspect, fill) in [("source", false), ("9:16", true), ("1:1", false)] {
            let mut edit = Edit::default();
            edit.frame.aspect = aspect.into();
            edit.frame.fill = fill;
            edit.zoom.auto = false;
            edit.zoom.items = vec![Zoom { start: 0.5, end: 4.5, level: 2.5, ..Zoom::default() }];
            edit.scenes = vec![Scene { start: 1.0, end: 4.0, layout: "split".into(), ..Scene::default() }];
            let mut renderer = renderer(edit);
            renderer.has_camera = true;
            let screen = renderer.view(2.5).rect(renderer.layout.outer);
            let (room, camera) = renderer.halves();
            assert!(screen.x >= room.x - 0.1 && screen.right() <= room.right() + 0.1, "{aspect}: {screen:?} {room:?}");
            assert!(screen.y >= room.y - 0.1 && screen.bottom() <= room.bottom() + 0.1, "{aspect}: {screen:?}");
            assert!(screen.right() <= camera.x || screen.bottom() <= camera.y);
        }
    }

    #[test]
    fn a_turned_recording_is_taller_on_its_near_side() {
        let screen = Image::filled(640, 360, [255, 255, 255, 255]);
        let out = with_scene("normal", 0.8).render(2.5, &screen, None);
        let height = |x: u32| (0..360).filter(|y| out.pixel(x, *y)[..3].iter().all(|v| *v > 250)).count();
        assert!(height(80).abs_diff(height(560)) > 15, "{} {}", height(80), height(560));
    }

    #[test]
    fn a_window_frame_is_drawn_above_the_recording() {
        let mut edit = Edit::default();
        edit.cursor.visible = false;
        edit.zoom.enabled = false;
        edit.frame.window = "mac".into();
        let screen = Image::filled(640, 360, [0, 0, 255, 255]);
        let mut renderer = renderer(edit);
        let (outer, inner) = (renderer.layout.outer, renderer.layout.screen);
        let out = renderer.render(0.5, &screen, None);
        let bar = out.pixel(320, ((outer.y + inner.y) / 2.0) as u32);
        assert!(bar[2] < 80 && bar[0].abs_diff(0x24) < 6, "{bar:?}");
        assert_eq!(out.pixel(320, 200), [0, 0, 255, 255]);
    }
}
