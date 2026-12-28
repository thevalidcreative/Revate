//! Everything that moves, solved once for the whole video.
//!
//! The table runs on *output* time, so motion stays smooth across cuts and
//! sped-up parts, and any frame can be rendered without the ones before it.
//!
//! The pointer is smoothed with a window that looks both ways. A spring would
//! lag behind; this has no delay at all, and the window closes around every
//! click so the drawn pointer is exactly on target when the button goes down.

use crate::edit::{Edit, Zoom, CALM};
use crate::layout::Layout;
use crate::timeline::Timeline;
use crate::trail::Trail;

/// Rows per second of video.
const RATE: f64 = 120.0;

/// One moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Pointer position in the recorded frame, 0–1.
    pub x: f64,
    pub y: f64,
    /// 0 when there is no pointer to show.
    pub opacity: f64,
    /// 1 while the button is down.
    pub press: f64,
    pub zoom: f64,
    pub pan: (f64, f64),
}

const STILL: Pose = Pose { x: 0.5, y: 0.5, opacity: 0.0, press: 0.0, zoom: 1.0, pan: (0.5, 0.5) };

pub struct Motion {
    rows: Vec<Pose>,
}

pub fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A critically damped spring: the quickest approach without overshoot.
struct Spring {
    value: f64,
    velocity: f64,
}

impl Spring {
    fn at(value: f64) -> Self {
        Self { value, velocity: 0.0 }
    }

    /// Exact step, stable for any `dt`.
    fn step(&mut self, target: f64, omega: f64, dt: f64) -> f64 {
        let offset = self.value - target;
        let decay = (-omega * dt).exp();
        let drive = self.velocity + omega * offset;
        self.value = target + (offset + drive * dt) * decay;
        self.velocity = (self.velocity - omega * drive * dt) * decay;
        self.value
    }
}

/// Distance in seconds from `t` to the nearest press, 0 while one is held.
fn click_distance(trail: &Trail, t: f64) -> f64 {
    let next = trail.clicks.partition_point(|c| c.t <= t);
    let before = next.checked_sub(1).map_or(f64::MAX, |i| (t - trail.clicks[i].up).max(0.0));
    let after = trail.clicks.get(next).map_or(f64::MAX, |c| c.t - t);
    before.min(after)
}

fn smooth_position(trail: &Trail, t: f64, sigma: f64) -> Option<(f64, f64)> {
    // Dense enough to see every recorded sample (60 a second).
    const TAPS: i32 = 16;
    let sigma = sigma * smoothstep(click_distance(trail, t) / 0.3);
    if sigma < 0.004 {
        return trail.position(t);
    }
    let (mut x, mut y, mut total) = (0.0, 0.0, 0.0);
    for i in -TAPS..=TAPS {
        let k = i as f64 / TAPS as f64 * 2.2;
        let weight = (-0.5 * k * k).exp();
        let (px, py) = trail.position(t + k * sigma)?;
        x += px * weight;
        y += py * weight;
        total += weight;
    }
    Some((x / total, y / total))
}

/// Moments when the pointer was really used, for hiding it in between.
fn busy_times(trail: &Trail) -> Vec<f64> {
    let mut out: Vec<f64> = trail
        .moves
        .windows(2)
        .filter(|w| (w[0].x - w[1].x).hypot(w[0].y - w[1].y) > 0.0015)
        .map(|w| w[1].t)
        .chain(trail.clicks.iter().flat_map(|c| [c.t, c.up]))
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

impl Motion {
    pub fn solve(edit: &Edit, zooms: &[Zoom], trail: &Trail, timeline: &Timeline, layout: &Layout) -> Self {
        let count = (timeline.duration() * RATE).ceil() as usize + 2;
        let sigma = edit.cursor.smoothing * 0.17;
        let omega = 3.0 + 9.0 * edit.zoom.speed;
        let busy = if edit.cursor.hide_idle { busy_times(trail) } else { Vec::new() };
        let dt = 1.0 / RATE;

        let mut rows = Vec::with_capacity(count);
        let mut zoom = Spring::at(1.0);
        let (mut pan_x, mut pan_y) = (Spring::at(0.5), Spring::at(0.5));
        let mut focus = layout.place(0.5, 0.5);
        let mut current: Option<usize> = None;
        for i in 0..count {
            let source = timeline.to_source(i as f64 * dt);
            let mut pose = STILL;
            let pointer = smooth_position(trail, source, sigma);
            if let Some((x, y)) = pointer {
                (pose.x, pose.y, pose.opacity) = (x, y, 1.0);
                if edit.cursor.hide_idle {
                    pose.opacity = idle_opacity(&busy, source);
                }
                let since = click_distance(trail, source);
                pose.press = 1.0 - smoothstep(since / 0.09);
            }

            let active = zooms.iter().position(|z| source >= z.start && source < z.end);
            let level = active.map_or(1.0, |a| zooms[a].level).max(1.0);
            let entering = active.is_some() && active != current;
            if let (true, Some(a)) = (entering, active) {
                focus = layout.place(zooms[a].x, zooms[a].y);
            }
            let follow = match active {
                Some(a) => zooms[a].follow,
                None => layout.pans(),
            };
            if let (true, Some((x, y))) = (follow, pointer) {
                // Only chase the pointer once it leaves the calm middle part.
                let (px, py) = layout.place(x, y);
                let calm = active.map_or(CALM, |a| zooms[a].calm);
                let calm_x = layout.width as f64 / level * calm;
                let calm_y = layout.height as f64 / level * calm;
                focus.0 = focus.0.clamp(px - calm_x, px + calm_x);
                focus.1 = focus.1.clamp(py - calm_y, py + calm_y);
            }
            let jump = active != current
                && (active.is_some_and(|a| zooms[a].instant)
                    || (active.is_none() && current.is_some_and(|c| zooms[c].instant)));
            current = active;
            if active.is_some() || layout.pans() || i == 0 {
                let target = layout.pan_to(level, focus.0, focus.1);
                // Panning is invisible while nothing is zoomed, so start in place.
                let hidden = !layout.pans() && zoom.value < 1.01;
                if hidden || jump || i == 0 {
                    (pan_x, pan_y) = (Spring::at(target.0), Spring::at(target.1));
                }
                pan_x.step(target.0, omega, dt);
                pan_y.step(target.1, omega, dt);
            }
            if jump {
                zoom = Spring::at(level);
            }
            pose.zoom = zoom.step(level, omega, dt).max(1.0);
            pose.pan = (pan_x.value.clamp(0.0, 1.0), pan_y.value.clamp(0.0, 1.0));
            rows.push(pose);
        }
        Self { rows }
    }

    /// The pose at an output time, interpolated between rows.
    pub fn at(&self, t: f64) -> Pose {
        let position = (t.max(0.0) * RATE).min((self.rows.len().max(1) - 1) as f64);
        let index = position as usize;
        let Some(a) = self.rows.get(index) else { return STILL };
        let Some(b) = self.rows.get(index + 1) else { return *a };
        // Do not smear the pointer across a cut.
        if (a.x - b.x).hypot(a.y - b.y) > 0.2 {
            return *a;
        }
        let k = position - index as f64;
        let mix = |a: f64, b: f64| a + (b - a) * k;
        Pose {
            x: mix(a.x, b.x),
            y: mix(a.y, b.y),
            opacity: mix(a.opacity, b.opacity),
            press: mix(a.press, b.press),
            zoom: mix(a.zoom, b.zoom),
            pan: (mix(a.pan.0, b.pan.0), mix(a.pan.1, b.pan.1)),
        }
    }
}

fn idle_opacity(busy: &[f64], t: f64) -> f64 {
    let next = busy.partition_point(|b| *b <= t);
    let since = next.checked_sub(1).map_or(f64::MAX, |i| t - busy[i]);
    let until = busy.get(next).map_or(f64::MAX, |b| b - t);
    let leaving = 1.0 - smoothstep((since - 1.8) / 0.4);
    let arriving = 1.0 - smoothstep((until - 0.05) / 0.3);
    leaving.max(arriving)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Clip;
    use crate::trail::{Click, Point};

    fn setup(edit: &Edit) -> (Layout, Timeline) {
        let clip = Clip { end: 10.0, ..Clip::default() };
        (Layout::new(edit, (1920, 1080), None), Timeline::new(&[clip]))
    }

    fn line_trail() -> Trail {
        Trail {
            moves: (0..100)
                .map(|i| Point { t: i as f64 / 60.0, x: i as f64 / 100.0, y: if i % 2 == 0 { 0.5 } else { 0.51 } })
                .collect(),
            clicks: vec![Click { t: 1.0, up: 1.1, x: 0.6, y: 0.5, target: None }],
            ..Trail::default()
        }
    }

    #[test]
    fn smoothing_removes_shake_without_lag_and_clicks_stay_exact() {
        let edit = Edit::default();
        let (layout, timeline) = setup(&edit);
        let motion = Motion::solve(&edit, &[], &line_trail(), &timeline, &layout);
        let mid = motion.at(0.5);
        assert!((mid.x - 0.30).abs() < 0.01, "lagging: {}", mid.x);
        assert!((mid.y - 0.505).abs() < 0.002, "still shaking: {}", mid.y);
        let click = motion.at(1.0);
        assert!((click.x - 0.6).abs() < 0.002);
        assert!(click.press > 0.9);
    }

    #[test]
    fn the_camera_eases_in_and_returns() {
        let edit = Edit::default();
        let (layout, timeline) = setup(&edit);
        let zoom = Zoom { start: 1.0, end: 4.0, level: 2.0, ..Zoom::default() };
        let motion = Motion::solve(&edit, &[zoom], &Trail::default(), &timeline, &layout);
        assert_eq!(motion.at(0.9).zoom, 1.0);
        assert!(motion.at(3.9).zoom > 1.97);
        assert!(motion.at(9.0).zoom < 1.01);
        let mut last = motion.at(0.0).zoom;
        for i in 1..1200 {
            let now = motion.at(i as f64 / 120.0).zoom;
            assert!((now - last).abs() < 0.04, "jump at {i}");
            last = now;
        }
    }

    #[test]
    fn an_instant_zoom_jumps_both_ways() {
        let edit = Edit::default();
        let (layout, timeline) = setup(&edit);
        let zoom = Zoom { start: 1.0, end: 4.0, level: 2.0, instant: true, ..Zoom::default() };
        let motion = Motion::solve(&edit, &[zoom], &Trail::default(), &timeline, &layout);
        assert_eq!((motion.at(0.95).zoom, motion.at(1.05).zoom), (1.0, 2.0));
        assert_eq!((motion.at(3.95).zoom, motion.at(4.05).zoom), (2.0, 1.0));
    }

    #[test]
    fn an_unused_pointer_fades_out() {
        let edit = Edit::default();
        let (layout, timeline) = setup(&edit);
        let motion = Motion::solve(&edit, &[], &line_trail(), &timeline, &layout);
        assert_eq!(motion.at(1.0).opacity, 1.0);
        assert!(motion.at(6.0).opacity < 0.01);
    }
}
