//! What is picked on the timeline, by key: the piece under the playhead, the one
//! before or after it and what is on the other lanes. What is picked is in view,
//! and a picked piece goes with the playhead: `Delete` never takes one that was
//! left behind.

use super::app::{Sel, Studio};
use super::cut;
use super::lanes::{self, Block, Lane};

/// Lane by lane, from the top, each in time. The sound of a piece is the
/// piece's, and what goes on after a cut is there once.
fn rows(blocks: &[Block], lanes: &[lanes::Row], at: f64) -> Vec<Vec<Block>> {
    let mut out = Vec::new();
    for r in lanes.iter().filter(|r| !matches!(r.lane, Lane::Ruler | Lane::System | Lane::Mic)) {
        let mut v: Vec<Block> = Vec::new();
        for b in blocks.iter().filter(|b| b.lane == r.lane) {
            match v.iter_mut().find(|o| o.sel == b.sel) {
                // The part of it that is being seen, if one is.
                Some(o) if away(b, at) < away(o, at) => *o = *b,
                Some(_) => {}
                None => v.push(*b),
            }
        }
        v.sort_by(|a, b| a.from.total_cmp(&b.from));
        if !v.is_empty() {
            out.push(v);
        }
    }
    out
}

/// How far it is from `t`; 0, under it.
fn away(b: &Block, t: f64) -> f64 {
    (b.from - t).max(t - b.to).max(0.0)
}

fn nearest(row: &[Block], t: f64) -> Option<Block> {
    // Where one ends and the next begins, the one that begins.
    let under = row.iter().rev().find(|b| (b.from..b.to).contains(&t));
    under.or_else(|| row.iter().min_by(|a, b| away(a, t).total_cmp(&away(b, t)))).copied()
}

impl Studio {
    fn walked(&self) -> Vec<Vec<Block>> {
        let plan = lanes::plan_with(&self.p, &self.strokes(), 400.0);
        rows(&plan.blocks, &plan.rows, self.at)
    }

    /// `b` is picked and seen: the playhead goes to it if it was not on it.
    fn pick(&mut self, b: Block) {
        self.select(b.sel);
        if !(b.from..b.to).contains(&self.at) {
            self.play(false);
            self.go_to(b.from);
            if matches!(b.sel, Sel::Zoom(_)) {
                self.see_zoom();
            }
            self.see_moment();
        }
        self.keep_up();
    }

    /// The piece under the playhead.
    pub(super) fn pick_here(&mut self) {
        if let Some((i, _)) = cut::at(&self.p, self.at) {
            self.select(Sel::Piece(i));
            self.keep_up();
        }
    }

    /// The one after what is picked, or before it.
    pub(super) fn pick_beside(&mut self, on: bool) {
        let rows = self.walked();
        let found = rows.iter().find_map(|r| r.iter().position(|b| b.sel == self.sel).map(|i| (r, i)));
        let Some((row, i)) = found else { return self.pick_here() };
        if let Some(b) = if on { row.get(i + 1) } else { i.checked_sub(1).and_then(|i| row.get(i)) } {
            self.pick(*b);
        }
    }

    /// Something of the next lane that has anything, below or above.
    pub(super) fn pick_lane(&mut self, down: bool) {
        let rows = self.walked();
        let Some(n) = rows.iter().position(|r| r.iter().any(|b| b.sel == self.sel)) else { return self.pick_here() };
        let to = if down { Some(n + 1) } else { n.checked_sub(1) };
        if let Some(b) = to.and_then(|n| rows.get(n)).and_then(|r| nearest(r, self.at)) {
            self.pick(b);
        }
    }

    /// The playhead was moved: a picked piece is the one under it.
    pub(super) fn follow(&mut self) {
        if let (Sel::Piece(i), Some((n, _))) = (self.sel, cut::at(&self.p, self.at)) {
            if n != i {
                self.select(Sel::Piece(n));
            }
        }
    }

    /// What is picked shows on the timeline. If it does not, it does now.
    pub(super) fn brought_up(&mut self) -> bool {
        let (eye, w) = (self.eye(), self.lane_w.get());
        let its: Vec<Block> = lanes::plan_with(&self.p, &self.strokes(), 400.0).blocks.into_iter().filter(|b| b.sel == self.sel).collect();
        if its.is_empty() || its.iter().any(|b| eye.x(b.to) > 0.0 && eye.x(b.from) < w) {
            return false;
        }
        self.pick(its[0]);
        true
    }
}
