//! Where every moment of the finished video comes from: pieces of clips in
//! play order, each at its speed. All in ms, with fractions: an export asks
//! for frame times that are not whole.

use super::super::project::{Clip, Piece, Project};

pub const SPEEDS: std::ops::RangeInclusive<f32> = 0.25..=8.0;

/// A piece where it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    /// Its place in `Project::timeline` and the one of its clip in `clips`.
    pub piece: usize,
    pub clip: usize,
    /// On the timeline.
    pub start: f64,
    pub end: f64,
    /// In the clip.
    pub from: f64,
    pub speed: f64,
    /// The only moment of its recording that is seen, if it is held.
    pub still: Option<f64>,
}

impl Span {
    /// Clip time at timeline time `t`.
    pub fn clip_time(&self, t: f64) -> f64 {
        self.from + (t.clamp(self.start, self.end) - self.start) * self.speed
    }

    /// Time of the recording at timeline time `t`.
    pub fn seen(&self, t: f64) -> f64 {
        self.still.unwrap_or_else(|| self.clip_time(t))
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Timeline {
    pub spans: Vec<Span>,
    pub len: f64,
}

pub fn clip_index(p: &Project, id: u32) -> Option<usize> {
    p.clips.iter().position(|c| c.id == id)
}

/// A speed that can be played: what is not a number is as recorded.
pub fn speed(s: f32) -> f64 {
    if s.is_finite() && s > 0.0 { s.clamp(*SPEEDS.start(), *SPEEDS.end()) as f64 } else { 1.0 }
}

/// The stretch of the clip that a piece shows: never past its end.
fn stretch(piece: &Piece, clip: &Clip) -> Option<(u64, u64)> {
    let to = if clip.len > 0 { piece.to.min(clip.len) } else { piece.to };
    (to > piece.from).then_some((piece.from, to))
}

impl Timeline {
    pub fn new(p: &Project) -> Timeline {
        let mut out = Timeline::default();
        for (i, piece) in p.timeline.iter().enumerate() {
            let Some(clip) = clip_index(p, piece.clip) else { continue };
            let Some((from, to)) = stretch(piece, &p.clips[clip]) else { continue };
            let speed = speed(piece.speed);
            let len = (to - from) as f64 / speed;
            out.spans.push(Span { piece: i, clip, start: out.len, end: out.len + len, from: from as f64, speed, still: p.clips[clip].still.map(|s| s.at as f64) });
            out.len += len;
        }
        out
    }

    /// The piece that plays at `t`; past the end, the last one.
    pub fn at(&self, t: f64) -> Option<&Span> {
        let i = self.spans.partition_point(|s| s.end <= t);
        self.spans.get(i).or(self.spans.last())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(pieces: &[(u32, u64, u64, f32)]) -> Project {
        Project {
            clips: vec![Clip { id: 7, len: 10_000, ..Default::default() }, Clip { id: 9, len: 4_000, ..Default::default() }],
            timeline: pieces.iter().map(|&(clip, from, to, speed)| Piece { clip, from, to, speed, ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn pieces_play_one_after_another_at_their_speed() {
        let t = Timeline::new(&project(&[(9, 1000, 3000, 2.0), (7, 5000, 6000, 0.25), (7, 0, 500, 1.0)]));
        assert_eq!(t.len, 1000.0 + 4000.0 + 500.0);
        let at = |ms: f64| {
            let s = t.at(ms).unwrap();
            (s.clip, s.clip_time(ms))
        };
        assert_eq!(at(0.0), (1, 1000.0));
        assert_eq!(at(500.0), (1, 2000.0));
        assert_eq!(at(1000.0), (0, 5000.0));
        assert_eq!(at(3000.0), (0, 5500.0));
        assert_eq!(at(5000.0), (0, 0.0));
        // Past the end: the last moment, not the first.
        assert_eq!(at(9000.0), (0, 500.0));
    }

    #[test]
    fn what_cannot_play_is_left_out() {
        let t = Timeline::new(&project(&[(3, 0, 1000, 1.0), (7, 500, 500, 1.0), (7, 900, 100, 1.0), (9, 3000, 9000, 1.0)]));
        assert_eq!(t.spans.len(), 1);
        // Up to where the clip ends.
        assert_eq!(t.len, 1000.0);
        assert!(Timeline::new(&Project::default()).at(0.0).is_none());
        let odd = Timeline::new(&project(&[(7, 0, 800, f32::NAN), (7, 0, 800, 100.0), (7, 0, 100, 0.0)]));
        assert_eq!(odd.len, 800.0 + 100.0 + 100.0);
    }
}
