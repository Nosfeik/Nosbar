//! The moments of the webcam on the timeline: a stretch where it is all of
//! the frame, or is not there. Where there is none it is in its bubble.

use super::app::{Sel, Studio};
use super::cut::{self, Timed};
use crate::services::recorder::project::{Moment, MomentKind, Project};
use crate::services::recorder::render::layout::{layout, Layout};

fn filmed(p: &Project, clip: u32) -> bool {
    p.camera.show && p.clips.iter().any(|c| c.id == clip && (c.camera || !p.camera.file.is_empty()))
}

/// Something that plays has a webcam to move.
pub fn any(p: &Project) -> bool {
    p.timeline.iter().any(|x| filmed(p, x.clip))
}

/// The webcam of this clip is a piece of the frame: it is there or it is not.
pub fn stacked(p: &Project, clip: u32) -> bool {
    p.clips.iter().position(|c| c.id == clip).is_some_and(|i| layout(p, i) == Layout::Stack)
}

/// One from `a` to `b` of the timeline; None where there is no room, or no
/// webcam.
pub fn add(p: &mut Project, a: f64, b: f64) -> Option<usize> {
    let (clip, at, end) = cut::stretch(p, a.min(b), a.max(b))?;
    if !filmed(p, clip) {
        return None;
    }
    let (lo, hi) = cut::room(&p.moments, clip, at, None, cut::clip_len(p, clip));
    let (at, end) = (at.clamp(lo, hi), end.clamp(lo, hi));
    if ((end - at) as f64) < cut::LEAST {
        return None;
    }
    let how = if stacked(p, clip) { MomentKind::Hidden } else { MomentKind::Full };
    p.moments.push(Moment { clip, at, len: end - at, how });
    Some(p.moments.len() - 1)
}

pub fn under(p: &Project, t: f64) -> Option<usize> {
    let (i, c) = cut::at(p, t)?;
    p.moments.iter().position(|m| m.clip == p.timeline[i].clip && m.at as f64 <= c && c < m.end() as f64)
}

/// A new one of `new` with `t` in its middle, or as near as there is room for.
pub fn put(p: &mut Project, t: f64, new: f64) -> Option<usize> {
    if under(p, t).is_some() {
        return None;
    }
    let (i, c) = cut::at(p, t)?;
    let piece = &p.timeline[i];
    let before = cut::room(&p.moments, piece.clip, c as u64, None, cut::clip_len(p, piece.clip)).0;
    let from = (t - new / 2.0).max(cut::on_line(p, i, before.max(piece.from) as f64));
    add(p, from, from + new)
}

/// Where a new one at `t` would show.
pub fn free(p: &Project, t: f64, new: f64) -> Option<(f64, f64)> {
    if !(0.0..cut::length(p)).contains(&t) {
        return None;
    }
    let mut q = p.clone();
    let n = put(&mut q, t, new)?;
    let all = cut::shown(&q, &q.moments);
    let its = || all.iter().filter(|s| s.item == n);
    its().find(|s| s.from <= t && t < s.to).or_else(|| its().next()).map(|s| (s.from, s.to))
}

/// What the webcam takes to go to one, and back.
const COMES: f64 = 850.0;

impl Studio {
    /// One at `t` of the video, picked and with its page open: a new one, or
    /// the one there is.
    pub(super) fn moment_here(&mut self, t: f64) {
        let mut p = (*self.p).clone();
        let Some(i) = under(&p, t).or_else(|| put(&mut p, t, self.new_zoom_len())) else { return };
        self.put(&format!("moment {i}"), p);
        self.new_moment(i);
    }

    pub(super) fn new_moment(&mut self, i: usize) {
        self.select(Sel::Moment(i));
        self.panel = true;
        self.see_moment();
    }

    /// The playhead to where the picked one is all there.
    pub(super) fn see_moment(&mut self) {
        let Sel::Moment(n) = self.sel else { return };
        let m = &self.p.moments[n];
        self.see_stretch(m.clip, m.at, m.len, COMES);
    }

    /// Right after it, as long as there is room for.
    pub(super) fn moment_again(p: &mut Project, i: usize) -> Option<Sel> {
        let m = p.moments[i].clone();
        let end = m.end();
        let (_, hi) = cut::room(&p.moments, m.clip, end, None, cut::clip_len(p, m.clip));
        if hi < end + cut::LEAST as u64 {
            return None;
        }
        p.moments.push(Moment { at: end, len: m.len.min(hi - end), ..m });
        Some(Sel::Moment(p.moments.len() - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::super::cut::tests::project;
    use super::*;

    #[test]
    fn they_go_where_there_is_a_webcam() {
        let mut p = project();
        assert!(!any(&p) && put(&mut p, 3_000.0, 2_000.0).is_none());
        p.clips[0].camera = true;
        assert!(any(&p));
        assert_eq!(free(&p, 3_000.0, 2_000.0), Some((2_000.0, 4_000.0)));
        assert_eq!(put(&mut p, 3_000.0, 2_000.0), Some(0));
        assert_eq!(p.moments[0], Moment { clip: 1, at: 2_000, len: 2_000, how: MomentKind::Full });
        // Beside the one there is, not over it; and not on the other clip.
        assert_eq!((under(&p, 3_000.0), put(&mut p, 3_500.0, 2_000.0)), (Some(0), None));
        assert_eq!(put(&mut p, 4_200.0, 2_000.0), Some(1));
        assert_eq!((p.moments[1].at, p.moments[1].len), (4_000, 2_000));
        assert_eq!((free(&p, 12_000.0, 2_000.0), put(&mut p, 12_000.0, 2_000.0)), (None, None));
        p.camera.file = "/a/me.mp4".into();
        assert!(put(&mut p, 12_000.0, 2_000.0).is_some());
        p.camera.show = false;
        assert!(!any(&p));
    }

    #[test]
    fn stacked_a_new_one_hides_it() {
        let mut p = project();
        p.clips.iter_mut().for_each(|c| c.camera = true);
        crate::services::recorder::formats::choose(&mut p, "reels");
        assert!(stacked(&p, 1));
        let i = put(&mut p, 3_000.0, 2_000.0).unwrap();
        assert_eq!(p.moments[i].how, MomentKind::Hidden);
    }
}
