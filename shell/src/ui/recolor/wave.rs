//! Another wallpaper comes in as a wave (`services::hypr::fondo`), and the glass over it goes
//! with it: each place of a pane has the new picture when the wave is there, as what is seen
//! through it would. All of them at once, some time after, was another thing that moved.
//!
//! The wave waits for the panes to be painted (`Order::holds`), that takes some frames, and its
//! painter says when it sets off: what it does after that is known, its clock is this one's. A
//! pane that was not there by then goes after it, in `CATCH`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{mix, Area, Pair, WHOLE};

/// What it does to the picture of before, and how it goes in time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wave {
    /// One of `fondo::shaders::KINDS`, and which way.
    pub kind: &'static str,
    pub dir: (f32, f32),
    /// Where its circle opens, logical px of the output. None: in its middle.
    pub centre: Option<(f32, f32)>,
    /// The output, px, and how many of them a logical one is.
    pub size: (f32, f32),
    pub scale: f32,
    /// `Curve::at` of its share of time.
    pub curve: fn(f64) -> f64,
    pub lasts: Duration,
}

struct Coming {
    output: String,
    wave: Wave,
    /// None: its pictures are on their way to the painter.
    began: Option<Instant>,
}
static ALL: Mutex<Vec<Coming>> = Mutex::new(Vec::new());
fn all() -> std::sync::MutexGuard<'static, Vec<Coming>> {
    ALL.lock().unwrap_or_else(|e| e.into_inner())
}

/// One is going to be in each of those outputs, and nowhere else.
pub(crate) fn comes(new: Vec<(String, Wave)>) {
    *all() = new.into_iter().map(|(output, wave)| Coming { output, wave, began: None }).collect();
}
/// They set off now.
pub(crate) fn begins() {
    let now = Instant::now();
    all().iter_mut().for_each(|c| c.began = c.began.or(Some(now)));
    crate::bus::wake_ui();
}

/// A pane is ready this long before the end of one, or it goes by itself.
const LEFT: Duration = Duration::from_millis(60);
/// The one in that output at `now`, and since when. None: there is none, or it is about over.
pub(crate) fn at(output: &str, now: Instant) -> Option<(Wave, Option<Instant>)> {
    let all = all();
    let c = all.iter().find(|c| c.output == output)?;
    c.began.is_none_or(|t| now + LEFT < t + c.wave.lasts).then_some((c.wave, c.began))
}

/// What a wave went over before a pane was ready goes to it in this.
const CATCH: Duration = Duration::from_millis(110);

/// A window on its way with a wave.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Passing {
    wave: Wave,
    /// How much of its time was gone when the window set off, 0..=1.
    lead: f32,
    /// Of the time of the window, what it takes to be where the wave is.
    catch: f32,
}

/// A moment of one.
struct Now {
    way: Way,
    /// Of `WHOLE`: how much there is of it at the most.
    most: f32,
}
enum Way {
    /// The same everywhere.
    Even(f32),
    /// `share` of a place that is so far along: `(from, per px across, per px down)`.
    Along { from: f32, by: (f32, f32), front: f32, edge: f32 },
    /// The same, that goes up and down by the place in it across: `(dir, by px)`.
    Rolls { from: f32, by: (f32, f32), across: (f32, f32), p: f32, front: f32, edge: f32 },
    Strips { from: f32, by: (f32, f32), p: f32 },
    Ring { centre: (f32, f32), near: f32, far: f32, front: f32, edge: f32 },
}
fn step(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

impl Passing {
    /// It sets off at `now`; and how long it has left.
    pub fn new(wave: Wave, began: Instant, now: Instant) -> (Self, Duration) {
        let gone = now.saturating_duration_since(began).min(wave.lasts);
        let left = (wave.lasts - gone).max(Duration::from_millis(1));
        let of = |a: Duration, b: Duration| a.as_secs_f32() / b.as_secs_f32().max(1e-3);
        // One that was there when it began has nothing to catch.
        let catch = if gone < Duration::from_millis(12) { 0.0 } else { of(CATCH, left).min(1.0) };
        (Self { wave, lead: of(gone, wave.lasts), catch }, left)
    }

    /// As the shaders of the painter have it (`shaders::KINDS`), at `k` of the way of the window.
    fn at(&self, k: f32) -> Now {
        let w = &self.wave;
        let p = (w.curve)(f64::from(self.lead + (1.0 - self.lead) * k)) as f32;
        let most = if self.catch > 0.0 { step(k / self.catch) } else { 1.0 } * f32::from(WHOLE);
        let (dx, dy) = w.dir;
        let by = (dx / w.size.0, dy / w.size.1);
        let from = 0.5 - 0.5 * (dx + dy);
        let along = |edge: f32| Way::Along { from, by, front: p * (1.0 + edge), edge };
        let way = match w.kind {
            "wipe" => along(0.16),
            // (Its edge is sharp, and what is seen through a pane is not.)
            "slide" => along(0.05),
            "wave" => Way::Rolls { from, by, across: (-dy / w.size.0, dx / w.size.1), p, front: p * 1.05, edge: 0.05 },
            "blinds" => Way::Strips { from, by, p },
            "circle" => {
                let size = (w.size.0 / w.scale, w.size.1 / w.scale);
                let c = w.centre.unwrap_or((size.0 / 2.0, size.1 / 2.0));
                let near = (-c.0).max(c.0 - size.0).max(0.0).hypot((-c.1).max(c.1 - size.1).max(0.0));
                let far = c.0.abs().max((c.0 - size.0).abs()).hypot(c.1.abs().max((c.1 - size.1).abs()));
                Way::Ring { centre: (c.0 * w.scale, c.1 * w.scale), near: near * w.scale, far: (far * w.scale).max(near * w.scale + 1.0), front: p * 1.09, edge: 0.09 }
            }
            "zoom" => Way::Even(step((p - 0.2) / 0.55)),
            "pixels" => Way::Even(step((p - 0.34) / 0.32)),
            _ => Way::Even(p),
        };
        Now { way, most }
    }

    /// Where a window at (`x`, `y`) of the output, `area` of it, is not the same at `k` as at `was`.
    pub fn changes(&self, was: f32, k: f32, (x, y): (i32, i32), area: Area) -> Option<Area> {
        let ends = [self.at(was), self.at(k)];
        let Way::Along { from, by, edge, .. } = ends[0].way else { return Some(area) };
        if ends[0].most < f32::from(WHOLE) {
            return Some(area);
        }
        let front = |n: &Now| if let Way::Along { front, .. } = n.way { front } else { 0.0 };
        // What is further along than the new front is as it was, and what is behind the old
        // one by its edge is there already.
        let (a, b) = (front(&ends[0]).min(front(&ends[1])) - edge, front(&ends[0]).max(front(&ends[1])));
        let (ax, ay, aw, ah) = area;
        let side = |by: f32, at: usize, start: i32, long: usize| {
            let (u, v) = ((a - from) / by, (b - from) / by);
            let place = |v: f32| (v - start as f32).clamp(at as f32, (at + long) as f32);
            (place(u.min(v)).floor() as usize, place(u.max(v)).ceil() as usize)
        };
        let (x0, x1) = if by.0 != 0.0 { side(by.0, ax, x, aw) } else { (ax, ax + aw) };
        let (y0, y1) = if by.1 != 0.0 { side(by.1, ay, y, ah) } else { (ay, ay + ah) };
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1 - x0, y1 - y0))
    }

    /// `area` of the pictures at `k`, in `out` (`Tide::draw`).
    pub fn draw(&self, k: f32, of: &Pair, (x, y, w, h): Area, out: &mut [u8], stride: usize, pad: (usize, usize)) {
        let now = self.at(k);
        let mut shares = vec![0u16; w];
        let mut kept = None;
        for row in y..y + h {
            let from = (row * of.wide + x) * 4;
            let to = ((row + pad.1) * stride + x + pad.0) * 4;
            let (Some(out), Some(a), Some(b)) = (out.get_mut(to..to + w * 4), of.old.get(from..from + w * 4), of.new.get(from..from + w * 4)) else { return };
            let at = kept.filter(|_| !now.by_rows()).unwrap_or_else(|| now.row((of.at.0 + x as i32) as f32 + 0.5, (of.at.1 + row as i32) as f32 + 0.5, &mut shares));
            kept = Some(at);
            match at {
                (0, 0) => out.copy_from_slice(a),
                (WHOLE, WHOLE) => out.copy_from_slice(b),
                (low, high) if low == high => mix(out, a, b, low),
                _ => mix_by(out, a, b, &shares),
            }
        }
    }
}

impl Now {
    /// A row is not as the one over it.
    fn by_rows(&self) -> bool {
        match self.way {
            Way::Even(_) => false,
            Way::Along { by, .. } | Way::Strips { by, .. } => by.1 != 0.0,
            Way::Rolls { .. } | Way::Ring { .. } => true,
        }
    }
    /// How much of the new picture there is in each pixel of a row, of `WHOLE`, from (`x`, `y`) of
    /// the output on; and the least and the most of them.
    fn row(&self, x: f32, y: f32, out: &mut [u16]) -> (u16, u16) {
        let most = self.most;
        let share = |t: f32, front: f32, edge: f32| (step((front - t) / edge) * most + 0.5) as u16;
        match self.way {
            Way::Even(v) => out.fill((v * most + 0.5) as u16),
            Way::Along { from, by, front, edge } => {
                let t = from + x * by.0 + y * by.1;
                if by.0 == 0.0 {
                    out.fill(share(t, front, edge));
                } else {
                    out.iter_mut().enumerate().for_each(|(i, o)| *o = share(t + i as f32 * by.0, front, edge));
                }
            }
            Way::Rolls { from, by, across, p, front, edge } => {
                let (t, b) = (from + x * by.0 + y * by.1, (across.0 * x + across.1 * y) - (across.0.signum() * f32::from(across.0 != 0.0) + across.1.signum() * f32::from(across.1 != 0.0)) * 0.5);
                let rolls = |b: f32| 0.05 * (b * 8.0 + p * 6.0).sin() + 0.012 * (b * 19.0 - p * 9.0).sin();
                let own = rolls(b);
                out.iter_mut().enumerate().for_each(|(i, o)| {
                    let i = i as f32;
                    let up = if across.0 == 0.0 { own } else { rolls(b + i * across.0) };
                    *o = share(0.062 + 0.876 * (t + i * by.0 + up), front, edge);
                });
            }
            Way::Strips { from, by, p } => {
                let one = |t: f32| {
                    let a = t.clamp(0.0, 0.9999) * 12.0;
                    let q = (p * 1.7 - 0.7 * a.floor() / 11.0).clamp(0.0, 1.0);
                    (step((q * 1.3 - a.fract()) / 0.3) * most + 0.5) as u16
                };
                let t = from + x * by.0 + y * by.1;
                if by.0 == 0.0 { out.fill(one(t)) } else { out.iter_mut().enumerate().for_each(|(i, o)| *o = one(t + i as f32 * by.0)) }
            }
            Way::Ring { centre, near, far, front, edge } => {
                let dy = y - centre.1;
                let per = 1.0 / (far - near);
                out.iter_mut().enumerate().for_each(|(i, o)| {
                    let dx = x + i as f32 - centre.0;
                    *o = share(((dx * dx + dy * dy).sqrt() - near) * per, front, edge);
                });
            }
        }
        out.iter().fold((u16::MAX, 0), |(a, b), v| (a.min(*v), b.max(*v)))
    }
}

/// `mix` with a share for each pixel.
fn mix_by(out: &mut [u8], a: &[u8], b: &[u8], shares: &[u16]) {
    #[inline(always)]
    fn each(out: &mut [u8], a: &[u8], b: &[u8], shares: &[u16]) {
        const TWO: u32 = 0x00ff_00ff;
        for (((o, a), b), k) in out.as_chunks_mut::<4>().0.iter_mut().zip(a.as_chunks::<4>().0).zip(b.as_chunks::<4>().0).zip(shares) {
            let (a, b, k) = (u32::from_le_bytes(*a), u32::from_le_bytes(*b), u32::from(*k));
            let two = |a: u32, b: u32| (((a & TWO) * (256 - k) + (b & TWO) * k + 0x0080_0080) >> 8) & TWO;
            *o = (two(a, b) | two(a >> 8, b >> 8) << 8).to_le_bytes();
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide(out: &mut [u8], a: &[u8], b: &[u8], shares: &[u16]) {
            each(out, a, b, shares);
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: it has it.
            return unsafe { wide(out, a, b, shares) };
        }
    }
    each(out, a, b, shares);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(kind: &'static str, dir: (f32, f32)) -> Wave {
        Wave { kind, dir, centre: None, size: (640.0, 400.0), scale: 1.25, curve: |t| t.clamp(0.0, 1.0), lasts: Duration::from_millis(400) }
    }
    const KINDS: [&str; 9] = ["fade", "wipe", "wave", "circle", "slide", "blinds", "pixels", "dissolve", "zoom"];
    const SIDES: [(f32, f32); 4] = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];

    /// Whatever it is it starts in one picture and ends in the other, and no place goes back.
    #[test]
    fn it_goes_from_one_picture_to_the_other() {
        let now = Instant::now();
        for late in [0, 150] {
            for (kind, dir) in KINDS.iter().flat_map(|k| SIDES.map(|d| (*k, d))) {
                let (p, _) = Passing::new(wave(kind, dir), now, now + Duration::from_millis(late));
                let mut was = vec![0u16; 640];
                for y in [0.5, 200.5, 399.5] {
                    was.fill(0);
                    for k in 0..=100 {
                        let mut is = vec![0u16; 640];
                        p.at(k as f32 / 100.0).row(0.5, y, &mut is);
                        assert!(is.iter().zip(&was).all(|(a, b)| a >= b), "{kind} {dir:?} {k}: it goes back");
                        assert!(k > 0 || is.iter().all(|v| *v <= 2), "{kind} {dir:?}: it starts at {:?}", is.iter().max());
                        was = is;
                    }
                    assert!(was.iter().all(|v| *v == WHOLE), "{kind} {dir:?} {y}: it does not get there");
                }
            }
        }
    }

    /// The new picture is where the wave of the wallpaper went, and not at the other end.
    #[test]
    fn it_is_where_the_wave_is() {
        let now = Instant::now();
        let at = |dir: (f32, f32), x: f32, y: f32| {
            let mut one = [0u16];
            Passing::new(wave("wipe", dir), now, now).0.at(0.5).row(x, y, &mut one);
            one[0]
        };
        assert_eq!((at((1.0, 0.0), 20.0, 200.0), at((1.0, 0.0), 620.0, 200.0)), (WHOLE, 0));
        assert_eq!((at((-1.0, 0.0), 20.0, 200.0), at((-1.0, 0.0), 620.0, 200.0)), (0, WHOLE));
        assert_eq!((at((0.0, -1.0), 300.0, 380.0), at((0.0, -1.0), 300.0, 20.0)), (WHOLE, 0));
        assert!((100..156).contains(&at((0.0, 1.0), 300.0, 200.0)));
    }

    /// Only what it says that changes does, frame after frame.
    #[test]
    fn what_it_says_that_changes_is_all_that_does() {
        let now = Instant::now();
        let (w, h, at) = (200usize, 120usize, (230, 140));
        let (old, new) = ([10u8, 20, 30, 255].repeat(w * h), [240u8, 130, 7, 255].repeat(w * h));
        let of = Pair { old: &old, new: &new, at, wide: w, over: false };
        for late in [0, 120] {
            for (kind, dir) in KINDS.iter().flat_map(|k| SIDES.map(|d| (*k, d))) {
                let (p, _) = Passing::new(wave(kind, dir), now, now + Duration::from_millis(late));
                let mut seen = vec![0u8; old.len()];
                p.draw(0.0, &of, (0, 0, w, h), &mut seen, w, (0, 0));
                for i in 1..=30 {
                    let (was, k) = ((i - 1) as f32 / 30.0, i as f32 / 30.0);
                    if let Some(area) = p.changes(was, k, at, (0, 0, w, h)) {
                        p.draw(k, &of, area, &mut seen, w, (0, 0));
                    }
                    let mut whole = vec![0u8; old.len()];
                    p.draw(k, &of, (0, 0, w, h), &mut whole, w, (0, 0));
                    assert!(seen == whole, "{kind} {dir:?} at {i}");
                }
                assert!(seen == new, "{kind} {dir:?}: all of it is there");
            }
        }
    }

    #[test]
    fn one_that_is_about_over_is_none() {
        let now = Instant::now();
        *all() = vec![Coming { output: "wave-test".into(), wave: wave("wipe", (1.0, 0.0)), began: None }];
        assert!(at("wave-test", now).is_some_and(|w| w.1.is_none()) && at("other", now).is_none());
        begins();
        let began = at("wave-test", now).unwrap().1.unwrap();
        assert!(at("wave-test", began + Duration::from_millis(300)).is_some());
        assert!(at("wave-test", began + Duration::from_millis(360)).is_none());
        comes(Vec::new());
    }
}
