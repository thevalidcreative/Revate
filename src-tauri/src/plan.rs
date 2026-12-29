//! Turning the trail into an edit: where to zoom, and what to speed up.

use crate::edit::{Clip, Zoom, CALM};
use crate::layout::Rect;
use crate::target::{union, LARGEST};
use crate::trail::{Click, Point, Trail};

/// Zoom in this long before the click, so the camera has arrived by then.
const ZOOM_LEAD: f64 = 0.55;
const ZOOM_TAIL: f64 = 1.4;
/// Clicks this close in time belong to one zoom, if one view can hold them.
const GROUP_SECONDS: f64 = 3.0;
/// Room around a click when nobody knows what was clicked.
const POINT: f64 = 0.07;
/// How much of the view the framed thing takes up.
const FILL: f64 = 0.88;
/// With the whole thing in view, only a pointer near the edge moves it.
const FRAMED_CALM: f64 = 0.42;
/// Zooming out and straight back in is tiring; stay in and pan instead.
const MIN_REST: f64 = 1.0;

/// Plan zooms that frame what the user worked on.
///
/// Clicks near each other in time and place become one zoom, sized so that all
/// of them fit; typing keeps it open. With `smart`, what was clicked is framed
/// as a whole. The very last click is normally the one on the stop button, so
/// nothing zooms for it.
pub fn plan_zooms(trail: &Trail, strength: f64, smart: bool, duration: f64) -> Vec<Zoom> {
    struct Group {
        first: f64,
        last: f64,
        area: Rect,
        framed: bool,
    }
    let mut groups: Vec<Group> = Vec::new();
    let guessed = if trail.clicks_unknown { rests(trail) } else { Vec::new() };
    for click in trail.clicks.iter().chain(&guessed).filter(|c| c.t > 0.3 && c.t < duration - 0.7) {
        let target = click.target.filter(|_| smart);
        let point = Rect { x: click.x - POINT, y: click.y - POINT, w: 2.0 * POINT, h: 2.0 * POINT };
        if let Some(group) = groups.last_mut() {
            // Typing after a click still belongs to that click.
            for key in &trail.keys {
                if *key > group.last && *key < click.t && *key - group.last < 2.0 {
                    group.last = *key;
                }
            }
            // Rather show two clicks together roughly than bounce between them.
            let areas = [target.unwrap_or(point), point].map(|area| union(group.area, area));
            let together = areas.into_iter().find(|a| a.w <= LARGEST && a.h <= LARGEST);
            if let (true, Some(area)) = (click.t - group.last <= GROUP_SECONDS, together) {
                group.area = area;
                group.last = click.up.max(click.t);
                group.framed |= target.is_some();
                continue;
            }
        }
        groups.push(Group {
            first: click.t,
            last: click.up,
            area: target.unwrap_or(point),
            framed: target.is_some(),
        });
    }
    if let Some(group) = groups.last_mut() {
        for key in &trail.keys {
            if *key > group.last && *key - group.last < 2.0 {
                group.last = *key;
            }
        }
    }

    let mut zooms: Vec<Zoom> = Vec::new();
    for group in groups {
        let level = (FILL / group.area.w.max(group.area.h).max(0.01)).clamp(1.35, 1.9);
        let start = (group.first - ZOOM_LEAD).max(0.0);
        if let Some(previous) = zooms.last_mut() {
            if start - previous.end < MIN_REST {
                previous.end = start;
            }
        }
        zooms.push(Zoom {
            start,
            end: (group.last + ZOOM_TAIL).min(duration),
            level: (1.0 + (level - 1.0) * strength).clamp(1.0, 5.0),
            follow: true,
            x: group.area.x + group.area.w / 2.0,
            y: group.area.y + group.area.h / 2.0,
            instant: false,
            calm: if group.framed { FRAMED_CALM } else { CALM },
        });
    }
    zooms.retain(|z| z.end - z.start > 0.2);
    zooms
}

/// Where the pointer went and stayed a moment, which is nearly always where it
/// clicked.
fn rests(trail: &Trail) -> Vec<Click> {
    const STILL: f64 = 0.012;
    const STAY: f64 = 0.45;
    const TRAVEL: f64 = 0.08;
    let mut out: Vec<Click> = Vec::new();
    let Some(mut from) = trail.moves.first().copied() else { return out };
    let mut left = from;
    let end = trail.moves.last().map_or(0.0, |p| p.t) + STAY;
    for point in &trail.moves {
        if (point.x - from.x).hypot(point.y - from.y) <= STILL {
            continue;
        }
        settle(&mut out, from, point.t, &mut left, STAY, TRAVEL);
        from = *point;
    }
    settle(&mut out, from, end, &mut left, STAY, TRAVEL);
    out
}

/// Note a stay at `at` until `until`, if it was long and far from the last one.
fn settle(out: &mut Vec<Click>, at: Point, until: f64, left: &mut Point, stay: f64, travel: f64) {
    let inside = (0.0..=1.0).contains(&at.x) && (0.0..=1.0).contains(&at.y);
    if inside && until - at.t >= stay && (at.x - left.x).hypot(at.y - left.y) >= travel {
        out.push(Click { t: at.t, up: at.t + 0.1, x: at.x, y: at.y, target: None });
        *left = at;
    }
}

/// Seconds per step of the pacing analysis.
pub const PACE_STEP: f64 = 0.1;

/// What [`plan_pace`] knows about each step besides the trail.
#[derive(Debug, Clone, Default)]
pub struct Activity {
    /// The picture changed noticeably.
    pub changing: Vec<bool>,
    /// Someone was talking.
    pub speech: Vec<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Pace {
    Normal,
    Typing,
    Waiting,
    Still,
}

impl Pace {
    /// Speed, and how long it has to last to be worth changing.
    fn rule(self) -> (f64, f64) {
        match self {
            Pace::Normal => (1.0, 0.0),
            Pace::Typing => (2.0, 2.5),
            Pace::Waiting => (4.0, 1.5),
            Pace::Still => (8.0, 1.0),
        }
    }
}

/// Speed up the parts where nothing worth watching happens: waiting for a
/// page, long typing, and dead air. Speech always plays at normal speed.
pub fn plan_pace(trail: &Trail, activity: &Activity, duration: f64) -> Vec<Clip> {
    let steps = (duration / PACE_STEP).ceil() as usize;
    let mut action = vec![false; steps];
    let mut typing = vec![false; steps];
    let mark = |bins: &mut Vec<bool>, from: f64, to: f64| {
        let a = (from.max(0.0) / PACE_STEP) as usize;
        let b = ((to.max(0.0) / PACE_STEP) as usize + 1).min(steps);
        if a < b {
            bins[a..b].fill(true);
        }
    };
    for pair in trail.moves.windows(2) {
        if (pair[0].x - pair[1].x).hypot(pair[0].y - pair[1].y) > 0.002 {
            mark(&mut action, pair[1].t - 0.2, pair[1].t + 0.4);
        }
    }
    for click in &trail.clicks {
        mark(&mut action, click.t - 0.4, click.up + 0.6);
    }
    for t in &trail.scrolls {
        mark(&mut action, t - 0.2, t + 0.6);
    }
    for shortcut in &trail.shortcuts {
        mark(&mut action, shortcut.t - 0.2, shortcut.t + 0.8);
    }
    for t in &trail.keys {
        mark(&mut typing, t - 0.3, t + 0.7);
    }

    let pace = |i: usize| {
        let on = |bins: &[bool]| bins.get(i).copied().unwrap_or(false);
        if on(&activity.speech) || action[i] {
            Pace::Normal
        } else if typing[i] {
            Pace::Typing
        } else if on(&activity.changing) {
            Pace::Waiting
        } else {
            Pace::Still
        }
    };
    let mut clips: Vec<Clip> = Vec::new();
    let mut i = 0;
    while i < steps {
        let kind = pace(i);
        let mut j = i + 1;
        while j < steps && pace(j) == kind {
            j += 1;
        }
        let (start, end) = (i as f64 * PACE_STEP, (j as f64 * PACE_STEP).min(duration));
        let (speed, minimum) = kind.rule();
        let speed = if end - start >= minimum { speed } else { 1.0 };
        match clips.last_mut() {
            Some(last) if last.speed == speed => last.end = end,
            _ => clips.push(Clip { start, end, speed, ..Clip::default() }),
        }
        i = j;
    }
    clips
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(t: f64, x: f64, y: f64) -> Click {
        Click { t, up: t + 0.1, x, y, target: None }
    }

    #[test]
    fn nearby_clicks_share_a_zoom_that_fits_them() {
        let trail = Trail { clicks: vec![click(2.0, 0.2, 0.2), click(3.0, 0.5, 0.3)], ..Trail::default() };
        let zooms = plan_zooms(&trail, 1.0, true, 20.0);
        assert_eq!(zooms.len(), 1);
        assert!(1.0 / zooms[0].level > 0.3, "both clicks must fit");
        assert!(zooms[0].start < 2.0 && zooms[0].end > 4.0);
    }

    #[test]
    fn what_was_clicked_is_framed_whole() {
        let dialog = Rect { x: 0.3, y: 0.2, w: 0.5, h: 0.4 };
        let trail =
            Trail { clicks: vec![Click { target: Some(dialog), ..click(2.0, 0.35, 0.25) }], ..Trail::default() };
        let zoom = &plan_zooms(&trail, 1.0, true, 20.0)[0];
        assert!((zoom.x - 0.55).abs() < 1e-9 && (zoom.y - 0.4).abs() < 1e-9);
        assert!(1.0 / zoom.level > 0.5 && zoom.level > 1.5);
        let plain = &plan_zooms(&trail, 1.0, false, 20.0)[0];
        assert!((plain.x - 0.35).abs() < 1e-9);
    }

    #[test]
    fn unseen_clicks_are_guessed_from_where_the_pointer_stays() {
        let along = |t: f64| Point { t, x: 0.1 + 0.4 * (t.min(1.0)), y: 0.5 };
        let mut moves: Vec<Point> = (0..=60).map(|i| along(i as f64 / 60.0)).collect();
        moves.push(Point { t: 5.0, x: 0.52, y: 0.5 });
        let mut trail = Trail { moves, ..Trail::default() };
        assert!(plan_zooms(&trail, 1.0, true, 20.0).is_empty());
        trail.clicks_unknown = true;
        let zooms = plan_zooms(&trail, 1.0, true, 20.0);
        assert_eq!(zooms.len(), 1);
        assert!((zooms[0].x - 0.5).abs() < 0.02 && zooms[0].start < 1.0);
    }

    #[test]
    fn distant_clicks_pan_instead_of_bouncing_out() {
        let trail = Trail { clicks: vec![click(2.0, 0.1, 0.1), click(3.5, 0.9, 0.9)], ..Trail::default() };
        let zooms = plan_zooms(&trail, 1.0, true, 20.0);
        assert_eq!(zooms.len(), 2);
        assert_eq!(zooms[0].end, zooms[1].start);
    }

    #[test]
    fn the_stop_click_does_not_zoom() {
        let trail = Trail { clicks: vec![click(9.8, 0.5, 0.9)], ..Trail::default() };
        assert!(plan_zooms(&trail, 1.0, true, 10.0).is_empty());
    }

    #[test]
    fn typing_keeps_the_zoom_open() {
        let trail = Trail {
            clicks: vec![click(2.0, 0.5, 0.5)],
            keys: (0..20).map(|i| 2.5 + i as f64 * 0.3).collect(),
            ..Trail::default()
        };
        assert!(plan_zooms(&trail, 1.0, true, 20.0)[0].end > 8.0);
    }

    #[test]
    fn waiting_is_sped_up_and_speech_is_not() {
        let trail = Trail {
            moves: vec![Point { t: 0.0, x: 0.0, y: 0.0 }, Point { t: 1.0, x: 0.5, y: 0.0 }],
            ..Trail::default()
        };
        let mut speech = vec![false; 200];
        speech[100..150].fill(true);
        let clips = plan_pace(&trail, &Activity { changing: vec![], speech }, 20.0);
        let speed_at = |t: f64| clips.iter().find(|c| c.start <= t && t < c.end).unwrap().speed;
        assert_eq!(speed_at(1.0), 1.0);
        assert_eq!(speed_at(5.0), 8.0);
        assert_eq!(speed_at(12.0), 1.0);
        assert_eq!(speed_at(18.0), 8.0);
        assert!((clips.last().unwrap().end - 20.0).abs() < 1e-9);
    }
}
