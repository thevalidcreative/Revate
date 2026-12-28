//! Mapping between the recording and the finished video.

use crate::edit::Clip;

/// The kept clips laid end to end.
#[derive(Debug, Clone)]
pub struct Timeline {
    /// Each clip with its start on the output.
    clips: Vec<(Clip, f64)>,
    duration: f64,
}

impl Timeline {
    pub fn new(clips: &[Clip]) -> Self {
        let mut at = 0.0;
        let clips = clips
            .iter()
            .map(|clip| {
                let start = at;
                at += (clip.end - clip.start) / clip.speed;
                (clip.clone(), start)
            })
            .collect();
        Self { clips, duration: at }
    }

    /// Length of the finished video.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.clips.iter().map(|(clip, _)| clip)
    }

    /// Which moment of the recording is shown at `t`.
    pub fn to_source(&self, t: f64) -> f64 {
        let index = self.clips.partition_point(|(_, start)| *start <= t).saturating_sub(1);
        match self.clips.get(index) {
            Some((clip, start)) => (clip.start + (t - start) * clip.speed).clamp(clip.start, clip.end),
            None => 0.0,
        }
    }

    /// Where a moment of the recording ends up, unless it was cut.
    pub fn to_output(&self, source: f64) -> Option<f64> {
        self.clips
            .iter()
            .find(|(clip, _)| source >= clip.start && source <= clip.end)
            .map(|(clip, start)| start + (source - clip.start) / clip.speed)
    }

    /// The visible parts of a source range, as output ranges.
    pub fn output_spans(&self, start: f64, end: f64) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (clip, at) in &self.clips {
            let (a, b) = (start.max(clip.start), end.min(clip.end));
            if b <= a {
                continue;
            }
            let span = (at + (a - clip.start) / clip.speed, at + (b - clip.start) / clip.speed);
            match out.last_mut() {
                Some(last) if span.0 - last.1 < 1e-6 => last.1 = span.1,
                _ => out.push(span),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline() -> Timeline {
        let clip = |start, end, speed| Clip { start, end, speed };
        Timeline::new(&[clip(1.0, 3.0, 1.0), clip(5.0, 9.0, 2.0)])
    }

    #[test]
    fn cuts_and_speed_shorten_the_video() {
        assert_eq!(timeline().duration(), 4.0);
    }

    #[test]
    fn both_directions_agree() {
        let line = timeline();
        assert_eq!(line.to_source(0.5), 1.5);
        assert_eq!(line.to_source(3.0), 7.0);
        assert_eq!(line.to_output(7.0), Some(3.0));
        assert_eq!(line.to_output(4.0), None);
        assert_eq!(line.to_source(99.0), 9.0);
    }

    #[test]
    fn a_range_across_a_cut_joins_up() {
        assert_eq!(timeline().output_spans(2.0, 7.0), vec![(1.0, 3.0)]);
        assert!(timeline().output_spans(3.5, 4.5).is_empty());
    }
}
