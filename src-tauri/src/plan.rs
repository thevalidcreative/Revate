//! Turning the trail into an edit: where to zoom, and what to speed up.

use crate::edit::{Clip, Zoom};
use crate::trail::Trail;

/// Zoom in this long before the click, so the camera has arrived by then.
const ZOOM_LEAD: f64 = 0.55;
const ZOOM_TAIL: f64 = 1.4;
/// Clicks this close in time belong to one zoom, if one view can hold them.
const GROUP_SECONDS: f64 = 3.0;
const GROUP_EXTENT: f64 = 0.5;
/// Zooming out and straight back in is tiring; stay in and pan instead.
const MIN_REST: f64 = 1.0;

/// Plan zooms that frame what the user worked on.
///
/// Clicks near each other in time and place become one zoom, sized so that all
/// of them fit; typing keeps it open. The very last click is normally the one on
/// the stop button, so nothing zooms for it.
pub fn plan_zooms(trail: &Trail, strength: f64, duration: f64) -> Vec<Zoom> {
    struct Group {
        first: f64,
        last: f64,
        x: (f64, f64),
        y: (f64, f64),
    }
    let mut groups: Vec<Group> = Vec::new();
    for click in trail.clicks.iter().filter(|c| c.t > 0.3 && c.t < duration - 0.7) {
        if let Some(group) = groups.last_mut() {
            // Typing after a click still belongs to that click.
            for key in &trail.keys {
                if *key > group.last && *key < click.t && *key - group.last < 2.0 {
                    group.last = *key;
                }
            }
            let x = (group.x.0.min(click.x), group.x.1.max(click.x));
            let y = (group.y.0.min(click.y), group.y.1.max(click.y));
            let fits = x.1 - x.0 <= GROUP_EXTENT && y.1 - y.0 <= GROUP_EXTENT;
            if click.t - group.last <= GROUP_SECONDS && fits {
                (group.x, group.y, group.last) = (x, y, click.up.max(click.t));
                continue;
            }
        }
        groups.push(Group {
            first: click.t,
            last: click.up,
            x: (click.x, click.x),
            y: (click.y, click.y),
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
        let extent = (group.x.1 - group.x.0).max(group.y.1 - group.y.0);
        let level = (0.62 / extent.max(0.01)).clamp(1.35, 1.9);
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
            x: (group.x.0 + group.x.1) / 2.0,
            y: (group.y.0 + group.y.1) / 2.0,
            instant: false,
        });
    }
    zooms.retain(|z| z.end - z.start > 0.2);
    zooms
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
    use crate::trail::{Click, Point};

    fn click(t: f64, x: f64, y: f64) -> Click {
        Click { t, up: t + 0.1, x, y }
    }

    #[test]
    fn nearby_clicks_share_a_zoom_that_fits_them() {
        let trail = Trail { clicks: vec![click(2.0, 0.2, 0.2), click(3.0, 0.5, 0.3)], ..Trail::default() };
        let zooms = plan_zooms(&trail, 1.0, 20.0);
        assert_eq!(zooms.len(), 1);
        assert!(1.0 / zooms[0].level > 0.3, "both clicks must fit");
        assert!(zooms[0].start < 2.0 && zooms[0].end > 4.0);
    }

    #[test]
    fn distant_clicks_pan_instead_of_bouncing_out() {
        let trail = Trail { clicks: vec![click(2.0, 0.1, 0.1), click(3.5, 0.9, 0.9)], ..Trail::default() };
        let zooms = plan_zooms(&trail, 1.0, 20.0);
        assert_eq!(zooms.len(), 2);
        assert_eq!(zooms[0].end, zooms[1].start);
    }

    #[test]
    fn the_stop_click_does_not_zoom() {
        let trail = Trail { clicks: vec![click(9.8, 0.5, 0.9)], ..Trail::default() };
        assert!(plan_zooms(&trail, 1.0, 10.0).is_empty());
    }

    #[test]
    fn typing_keeps_the_zoom_open() {
        let trail = Trail {
            clicks: vec![click(2.0, 0.5, 0.5)],
            keys: (0..20).map(|i| 2.5 + i as f64 * 0.3).collect(),
            ..Trail::default()
        };
        assert!(plan_zooms(&trail, 1.0, 20.0)[0].end > 8.0);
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
