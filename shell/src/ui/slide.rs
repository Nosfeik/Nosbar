//! A big list that scrolls is painted once: what was painted of it goes along
//! with it, over the picture of what is behind it, and only what comes in (or
//! is another) is painted. [`super::damage`] says how much it moved and
//! [`super::paint`] lays it.

use tiny_skia::Pixmap;

use super::layout::RectF;

/// One smaller than this, in device pixels, is painted again and that is all.
pub const LEAST: f32 = 60_000.0;
/// What is painted around a piece of it, and left out.
pub const SPARE: usize = 4;
/// At rest for this long, its pictures go.
const KEPT: std::time::Duration = std::time::Duration::from_secs(4);

/// What is seen of a list that is big enough for this, on whole pixels.
pub fn is<M>(el: &super::Element<M>, n: &super::layout::LNode) -> Option<RectF> {
    let whole = |r: &RectF| [r.x, r.y, r.w, r.h].iter().all(|v| v.fract() == 0.0);
    n.clip.filter(|c| matches!(el.kind, super::element::Kind::Scroll { .. }) && n.visible && c.w * c.h >= LEAST && whole(c))
}

/// That a list moved, and nothing else of it but what is `again`.
#[derive(Clone, Debug)]
pub struct Step {
    pub path: Vec<u32>,
    /// Its viewport, on whole pixels.
    pub clip: RectF,
    /// Down, in whole pixels.
    pub by: i32,
    /// What is another in it, where it is now.
    pub again: Vec<RectF>,
    /// What is painted before it is as it was.
    pub alone: bool,
}

/// The list of a window that moved last.
#[derive(Default)]
pub struct Kept {
    path: Vec<u32>,
    clip: RectF,
    /// What is in it, and nothing of what is behind, from its row `top`: it is
    /// taller than the list, and moves its pixels only when that runs out.
    rows: Option<Pixmap>,
    top: usize,
    under: Option<Pixmap>,
    /// What its rows were painted for (`Painter::list_look`).
    look: Option<u64>,
    /// In this frame: what is still to be done to `rows`; None, that is done.
    step: Option<Option<(i32, Vec<RectF>)>>,
    since: Option<std::time::Instant>,
    /// Pixels of it painted so far.
    #[cfg(test)]
    pub painted: usize,
}

fn crop(r: RectF, by: RectF) -> Option<RectF> {
    let r = r.intersect(&by)?;
    let (x, y) = (r.x.floor(), r.y.floor());
    Some(RectF::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y))
}

impl Kept {
    /// A frame begins: `step`, what moved in it, or what is painted again of the
    /// window (`all`: there is nothing of the last one).
    pub fn begin(&mut self, step: Option<Step>, rects: &[RectF], all: bool) {
        let now = std::time::Instant::now();
        let late = self.since.is_some_and(|t| now.duration_since(t) > KEPT);
        if all || late && step.is_none() {
            *self = Self::default();
        }
        self.step = None;
        let Some(step) = step.filter(|_| !all) else {
            if rects.iter().any(|r| r.intersect(&self.clip).is_some()) {
                self.under = None;
            }
            return;
        };
        if (&step.path, step.clip) != (&self.path, self.clip) {
            *self = Self { path: step.path, clip: step.clip, ..Self::default() };
        }
        if !step.alone {
            self.under = None;
        }
        self.since = Some(now);
        self.step = Some(Some((step.by, step.again)));
    }
    /// Something changed behind it that no frame said.
    pub fn spoil(&mut self) {
        self.under = None;
    }
    /// The frame is painted. Whether it moved in it.
    pub fn rest(&mut self) -> bool {
        self.step.take().is_some()
    }
    pub fn moves(&self) -> bool {
        self.step.is_some()
    }
    /// The list that moved in this frame.
    pub fn moved(&self) -> Option<&[u32]> {
        self.step.as_ref().map(|_| &*self.path)
    }
    /// To paint `region` nothing of what is behind the list has to be: the list.
    pub fn over(&self, region: RectF) -> Option<Vec<u32>> {
        (self.step.is_some() && self.under.is_some() && region == self.clip).then(|| self.path.clone())
    }
    pub fn is(&self, path: &[u32], clip: RectF) -> bool {
        self.clip == clip && self.path == path && (self.step.is_some() || self.rows.is_some())
    }
    /// Its rows are painted for that now: if it is another thing, all of them are again. False:
    /// they are of their place, and none is kept.
    pub fn wears(&mut self, look: Option<u64>) -> bool {
        if look != self.look {
            (self.look, self.rows) = (look, None);
            if let Some(todo) = &mut self.step {
                todo.get_or_insert_default();
            }
        }
        look.is_some() && (self.step.is_some() || self.rows.is_some())
    }
    /// What has to be painted of the list before it is laid on `area`: its rows go where they
    /// are now.
    pub fn missing(&mut self, area: RectF) -> Vec<RectF> {
        let c = self.clip;
        let (w, h) = (c.w as usize, c.h as usize);
        let Some(todo) = &mut self.step else { return vec![area] };
        let Some((by, again)) = todo.take() else { return Vec::new() };
        let room = h + (h / 2).min(640);
        let Some(rows) = &mut self.rows else {
            self.rows = Pixmap::new(w as u32, room as u32);
            self.top = 0;
            return vec![c];
        };
        let gone = by.unsigned_abs() as usize;
        if gone >= h {
            return vec![c];
        }
        // Down the list what is kept starts further down.
        let top = self.top as i64 - i64::from(by);
        self.top = if (0..=(room - h) as i64).contains(&top) {
            top as usize
        } else {
            let line = w * 4;
            let to = if by < 0 { 0 } else { room - h };
            // Of what was in view, what still is, and where that will be.
            let (from, at) = if by < 0 { (self.top + gone, to) } else { (self.top, to + gone) };
            rows.data_mut().copy_within(from * line..(from + h - gone) * line, at * line);
            to
        };
        let came = RectF::new(c.x, if by < 0 { c.bottom() - gone as f32 } else { c.y }, c.w, gone as f32);
        std::iter::once(came).chain(again.into_iter().filter_map(|r| crop(r, c)).filter(|r| r.intersect(&came) != Some(*r))).collect()
    }
    /// `part` of the list is this picture now, with `SPARE` around it.
    pub fn put(&mut self, part: RectF, px: &Pixmap) {
        let (w, c, top) = (self.clip.w as usize, self.clip, self.top);
        #[cfg(test)]
        (self.painted += part.w as usize * part.h as usize);
        let Some(rows) = &mut self.rows else { return };
        let (x, y) = ((part.x - c.x) as usize, (part.y - c.y) as usize + top);
        let (line, wide) = (part.w as usize * 4, px.width() as usize);
        for i in 0..part.h as usize {
            let (at, from) = (((y + i) * w + x) * 4, ((i + SPARE) * wide + SPARE) * 4);
            rows.data_mut()[at..at + line].copy_from_slice(&px.data()[from..from + line]);
        }
    }
    /// What is behind the list, from the canvas it is about to be laid on.
    pub fn behind(&mut self, canvas: &Pixmap, (ox, oy): (f32, f32)) {
        let c = self.clip;
        let (x, y) = (c.x - ox, c.y - oy);
        if self.step.is_none() || self.under.is_some() || x < 0.0 || y < 0.0 || x + c.w > canvas.width() as f32 || y + c.h > canvas.height() as f32 {
            return;
        }
        let Some(mut under) = Pixmap::new(c.w as u32, c.h as u32) else { return };
        let (line, wide) = (c.w as usize * 4, canvas.width() as usize);
        for (i, row) in under.data_mut().chunks_exact_mut(line).enumerate() {
            row.copy_from_slice(&canvas.data()[((y as usize + i) * wide + x as usize) * 4..][..line]);
        }
        self.under = Some(under);
    }
    /// That again, on the canvas.
    pub fn lay_behind(&self, canvas: &mut Pixmap, (ox, oy): (f32, f32)) {
        let (c, Some(under)) = (self.clip, &self.under) else { return };
        let (line, wide, x, y) = (c.w as usize * 4, canvas.width() as usize, (c.x - ox) as usize, (c.y - oy) as usize);
        for (i, row) in under.data().chunks_exact(line).enumerate() {
            canvas.data_mut()[((y + i) * wide + x) * 4..][..line].copy_from_slice(row);
        }
    }
    /// The `i`th row of `area`, from the top one down: what is in the list, and what is behind it.
    pub fn row(&self, area: RectF, i: usize) -> Option<(&[u8], Option<&[u8]>)> {
        let (w, c) = (self.clip.w as usize, self.clip);
        let (x, y, n) = ((area.x - c.x) as usize, (area.y - c.y) as usize + i, area.w as usize * 4);
        let of = |p: &'_ Pixmap, y: usize| -> std::ops::Range<usize> { (y * w + x) * 4..((y * w + x) * 4 + n).min(p.data().len()) };
        let rows = self.rows.as_ref()?;
        Some((&rows.data()[of(rows, y + self.top)], self.under.as_ref().map(|u| &u.data()[of(u, y)])))
    }
}
