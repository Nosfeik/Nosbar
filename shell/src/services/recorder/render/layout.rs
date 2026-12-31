//! Where things go in a frame that has not the shape of the recording: the
//! screen, the webcam, and the part where words can be read. Everything that
//! draws or exports, and the handles of the editor, ask here.
//!
//! - `fit`: the whole screen, as wide as it gets, with background around it.
//! - `fill`: the screen covers the frame and the view goes after the pointer.
//! - `stack`: the screen as wide as the frame and the webcam, as a big
//!   piece, in all that is left.
//!
//! In all three a zoom happens inside of the screen's piece.

use super::super::project::Project;
use super::camera;
pub use super::camera::Card;
use super::plan;

pub const FIT: &str = "fit";
pub const FILL: &str = "fill";
pub const STACK: &str = "stack";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The frame has the recording's shape, or the project is from before
    /// there were layouts: a zoom grows over the background.
    Own,
    Fit,
    Fill,
    Stack,
}

/// Shapes closer than this are the same one.
const SAME: f64 = 0.015;
/// A frame this much narrower than the recording is a tall one for it.
const NARROW: f64 = 0.8;
/// The least of the height the webcam gets when it is stacked.
const PIECE: f64 = 0.28;
/// Between the two pieces, in margins.
const GAP: f64 = 0.6;

/// What the platforms put their own controls on, in an upright video: the
/// first part and what is after the second one. No words go there.
const COVERED: (f64, f64) = (0.10, 0.80);
/// The same for the other shapes, where nothing is covered.
const EDGES: (f64, f64) = (0.03, 0.97);
/// Words keep this far from the sides, in short sides.
const SIDES: f64 = 0.035;

/// The shape of the recording, as it is cropped, and the one of the frame.
fn shapes(p: &Project) -> (f64, f64) {
    let (w, h) = super::used(p);
    let own = w / h;
    let frame = match (p.export.width, p.export.height) {
        (w, h) if w > 0 && h > 0 => f64::from(w) / f64::from(h),
        _ => super::aspect(p).unwrap_or(own),
    };
    (own, frame)
}

/// The frame has not the shape of the recording.
pub fn reshaped(p: &Project) -> bool {
    let (own, frame) = shapes(p);
    (frame / own - 1.0).abs() > SAME
}

/// The recording is far wider than the frame.
pub fn narrow(p: &Project) -> bool {
    let (own, frame) = shapes(p);
    frame <= own * NARROW
}

/// Some clip has a webcam that is shown.
fn filmed(p: &Project) -> bool {
    (0..p.clips.len()).any(|i| super::export::camera_file(p, i).is_some())
}

/// The ones that make sense for `p`.
pub fn offered(p: &Project) -> Vec<&'static str> {
    let mut all = vec![FIT, FILL];
    if narrow(p) && filmed(p) {
        all.push(STACK);
    }
    all
}

/// The one a format starts with.
pub fn usual(p: &Project) -> &'static str {
    match (narrow(p), filmed(p)) {
        (false, _) => FIT,
        (true, true) => STACK,
        (true, false) => FILL,
    }
}

/// How a clip is laid out.
pub fn layout(p: &Project, clip: usize) -> Layout {
    if p.frame.layout.is_empty() || !reshaped(p) {
        return Layout::Own;
    }
    match p.frame.layout.as_str() {
        FILL => Layout::Fill,
        STACK if narrow(p) && clip < p.clips.len() && super::export::camera_file(p, clip).is_some() => Layout::Stack,
        _ => Layout::Fit,
    }
}

/// Everything in its place, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laid {
    pub layout: Layout,
    /// The part of the recording that is used, without a zoom.
    pub card: Card,
    /// What it is seen through, that never moves; none when it grows over
    /// the background.
    pub window: Option<Card>,
    /// The webcam, when it is a piece and not a bubble.
    pub camera: Option<Card>,
    size: (f64, f64),
}

fn even(c: Card) -> Card {
    // On whole pixels: it does not move, and it can be sharp.
    let (x, y) = (c.x.round(), c.y.round());
    Card { x, y, w: (c.x + c.w).round() - x, h: (c.y + c.h).round() - y }
}

/// Lay out a clip of `p` on `w` by `h`.
pub fn lay(p: &Project, clip: usize, w: u32, h: u32) -> Laid {
    let crop = plan::crop(p.frame.crop);
    let (cw, ch) = p.clips.get(clip).map_or((1920, 1080), |c| (c.width.max(2), c.height.max(2)));
    let aspect = (f64::from(cw) * crop[2]) / (f64::from(ch) * crop[3]);
    let size = (f64::from(w), f64::from(h));
    let layout = layout(p, clip);
    let all = |layout, card, window, camera| Laid { layout, card, window, camera, size };
    match layout {
        Layout::Own => all(layout, plan::rest(&p.frame, aspect, w, h), None, None),
        Layout::Fit => {
            let card = plan::rest(&p.frame, aspect, w, h);
            all(layout, card, Some(card), None)
        }
        Layout::Fill => {
            let (w, h) = size;
            let cw = w.max(h * aspect);
            let ch = cw / aspect;
            all(layout, Card { x: (w - cw) / 2.0, y: (h - ch) / 2.0, w: cw, h: ch }, Some(Card { x: 0.0, y: 0.0, w, h }), None)
        }
        Layout::Stack => {
            let room = plan::room(&p.frame, w, h);
            let gap = GAP * room.x.min(room.y).min(size.0 - room.x - room.w).min(size.1 - room.y - room.h).max(0.0);
            // As wide as the frame, but never all of its height.
            let ch = (room.w / aspect).min(room.h * (1.0 - PIECE) - gap);
            let cw = ch * aspect;
            let left = room.h - ch - gap;
            let (sy, cy) = if p.frame.above { (room.y + left + gap, room.y) } else { (room.y, room.y + ch + gap) };
            let card = Card { x: room.x + (room.w - cw) / 2.0, y: sy, w: cw, h: ch };
            all(layout, card, Some(card), Some(even(Card { x: room.x, y: cy, w: room.w, h: left })))
        }
    }
}

impl Laid {
    pub fn upright(&self) -> bool {
        self.size.0 < self.size.1 * 0.7
    }

    pub fn short(&self) -> f64 {
        self.size.0.min(self.size.1)
    }

    /// The middle of what is looked at, and what the recording always covers.
    pub fn view(&self) -> (Card, Card) {
        let whole = Card { x: 0.0, y: 0.0, w: self.size.0, h: self.size.1 };
        self.window.map_or((whole, self.card), |w| (w, w))
    }

    /// How much a zoom of `scale` grows it. What fills a tall frame is seen
    /// that much closer already: its zooms are gentler.
    pub fn scale(&self, scale: f64) -> f64 {
        if self.layout != Layout::Fill {
            return scale;
        }
        let seen = (self.size.0 / self.card.w).min(self.size.1 / self.card.h).clamp(0.4, 1.0);
        1.0 + (scale - 1.0) * seen
    }

    /// The recording under a zoom that looks at `at` (0..1 of what is used).
    pub fn zoomed(&self, scale: f64, at: [f64; 2]) -> Card {
        let (view, hole) = self.view();
        camera::look(self.card, view, hole, self.scale(scale), at)
    }

    /// The part of the frame words can be in: over the recording, and off
    /// what the platforms cover.
    pub fn words(&self) -> Card {
        let (w, h) = self.size;
        let (top, bottom) = if self.upright() { COVERED } else { EDGES };
        let side = SIDES * w.min(h);
        let over = self.window.unwrap_or(Card { x: 0.0, y: 0.0, w, h });
        let cut = |a: f64, long: f64, lo: f64, hi: f64| {
            let (from, to) = (a.max(lo), (a + long).min(hi));
            // Covered nearly all of it: where it is, then.
            if to - from < long * 0.2 { (a, long) } else { (from, to - from) }
        };
        let ((x, cw), (y, ch)) = (cut(over.x, over.w, side, w - side), cut(over.y, over.h, top * h, bottom * h));
        Card { x, y, w: cw, h: ch }
    }

    /// The part of the frame captions can be put in by hand: anywhere but on
    /// what the platforms cover.
    pub fn safe(&self) -> Card {
        let (w, h) = self.size;
        let (top, bottom) = if self.upright() { COVERED } else { EDGES };
        let side = SIDES * w.min(h);
        Card { x: side, y: top * h, w: w - 2.0 * side, h: (bottom - top) * h }
    }

    /// Where they were put, or where captions go.
    pub fn spot(&self, place: Option<[f32; 2]>) -> Spot {
        let part = |v: f32| if v.is_finite() { f64::from(v.clamp(0.0, 1.0)) } else { 0.5 };
        place.map_or_else(|| self.captions(), |at| Spot::Put { room: self.safe(), at: at.map(part) })
    }

    /// Where captions go: the middle of them, or where they end.
    pub fn captions(&self) -> Spot {
        match (self.layout, self.camera) {
            (Layout::Own, _) => Spot::Floor(super::notes::FLOOR),
            // On the seam of the two pieces neither loses anything: only an
            // edge of the webcam, or in a low piece they would be on the face.
            (_, Some(c)) => {
                let (s, edge) = (self.card, c.h * 0.12);
                if c.y < s.y {
                    Spot::Seam { y: (c.y + c.h + s.y) / 2.0, from: c.y + c.h - edge, to: f64::MAX }
                } else {
                    Spot::Seam { y: (s.y + s.h + c.y) / 2.0, from: 0.0, to: c.y + edge }
                }
            }
            _ if self.upright() => Spot::Floor(COVERED.1),
            _ => Spot::Floor(super::notes::FLOOR),
        }
    }

    /// The webcam's bubble, off what the platforms cover.
    pub fn bubble(&self, c: Card) -> Card {
        if self.layout == Layout::Own || !self.upright() {
            return c;
        }
        let (lo, hi) = (COVERED.0 * self.size.1, COVERED.1 * self.size.1 - c.h);
        Card { y: c.y.clamp(lo.min(hi), hi.max(lo)).round(), ..c }
    }

    /// From where to where, down the frame, the bubble can be.
    pub fn reach(&self, margin: f64) -> (f64, f64) {
        let h = self.size.1;
        if self.layout == Layout::Own || !self.upright() {
            return (margin, h - margin);
        }
        (margin.max(COVERED.0 * h), (h - margin).min(COVERED.1 * h))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// They end here, a fraction of the height.
    Floor(f64),
    /// Their middle is at `y`, if all of them fits between the other two; px.
    Seam { y: f64, from: f64, to: f64 },
    /// So far (0..1) across and down of the room that is left around them.
    Put { room: Card, at: [f64; 2] },
}

impl Spot {
    /// The middle of a caption that takes `size`, on `w` by `h`.
    pub fn middle(&self, size: (f64, f64), (w, h): (f64, f64)) -> (f64, f64) {
        let half = size.1 / 2.0;
        match *self {
            Spot::Floor(f) => (w / 2.0, h * f - half),
            Spot::Seam { y, from, to } => (w / 2.0, y.min(to - half).max(from + half)),
            Spot::Put { room, at } => {
                // One that has no room is in the middle of it.
                let along = |from: f64, long: f64, own: f64, at: f64| from + own / 2.0 + if own > long { (long - own) / 2.0 } else { (long - own) * at };
                (along(room.x, room.w, size.0, at[0]), along(room.y, room.h, size.1, at[1]))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::formats;
    use super::super::super::project::{Clip, Piece};
    use super::*;

    fn project(w: u32, h: u32, camera: bool, preset: &str, layout: &str) -> Project {
        let mut p = Project {
            clips: vec![Clip { id: 1, dir: "/a".into(), file: "screen.mkv".into(), width: w, height: h, fps: 60.0, len: 1000, camera, ..Default::default() }],
            timeline: vec![Piece { clip: 1, to: 1000, ..Default::default() }],
            ..Default::default()
        };
        formats::choose(&mut p, preset);
        if preset != formats::ORIGINAL {
            p.frame.layout = layout.into();
        }
        p
    }

    fn laid(p: &Project) -> Laid {
        let (w, h) = super::super::size(p);
        lay(p, 0, w, h)
    }

    const SHAPES: [(u32, u32); 2] = [(2560, 1600), (1920, 1080)];

    fn inside(a: Card, b: Card) -> bool {
        a.x >= b.x - 1.0 && a.y >= b.y - 1.0 && a.x + a.w <= b.x + b.w + 1.0 && a.y + a.h <= b.y + b.h + 1.0
    }

    #[test]
    fn every_format_and_layout_has_its_place() {
        for (sw, sh) in SHAPES {
            let own = f64::from(sw) / f64::from(sh);
            for camera in [false, true] {
                for preset in ["reels", "square", "feed", "youtube", "youtube4k"] {
                    for layout in [FIT, FILL, STACK] {
                        let p = project(sw, sh, camera, preset, layout);
                        let l = laid(&p);
                        let what = format!("{sw}x{sh} {preset} {layout} camera {camera}: {l:?}");
                        let all = Card { x: 0.0, y: 0.0, w: l.size.0, h: l.size.1 };
                        let pad = 0.06 * l.size.0.min(l.size.1);
                        // Never out of shape.
                        assert!((l.card.w / l.card.h / own - 1.0).abs() < 0.01, "{what}");
                        if !reshaped(&p) {
                            assert_eq!((l.layout, l.window, l.camera), (Layout::Own, None, None), "{what}");
                            continue;
                        }
                        let narrow = preset != "youtube" && preset != "youtube4k";
                        match (layout, camera && narrow) {
                            (FILL, _) => {
                                assert_eq!((l.layout, l.window, l.camera), (Layout::Fill, Some(all), None), "{what}");
                                // It covers the frame, and no more than that.
                                assert!(inside(all, l.card) && ((l.card.w - all.w).abs() < 1.0 || (l.card.h - all.h).abs() < 1.0), "{what}");
                            }
                            (STACK, true) => {
                                assert_eq!(l.layout, Layout::Stack, "{what}");
                                let c = l.camera.unwrap();
                                // The two of them, from margin to margin.
                                assert!((l.card.y - pad).abs() < 1.0 && (c.y + c.h - all.h + pad).abs() < 1.5, "{what}");
                                assert!((c.y - l.card.y - l.card.h - pad * GAP).abs() < 1.5, "{what}");
                                assert!((c.x - pad).abs() < 1.0 && (c.w - all.w + 2.0 * pad).abs() < 1.5, "{what}");
                                assert!(l.card.w > all.w * 0.8 && c.h > all.h * 0.2, "{what}");
                            }
                            _ => {
                                assert_eq!((l.layout, l.window, l.camera), (Layout::Fit, Some(l.card), None), "{what}");
                                assert!(inside(l.card, all) && (!narrow || (l.card.w - all.w + 2.0 * pad).abs() < 1.0), "{what}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stacked_the_webcam_can_go_on_top() {
        let mut p = project(2560, 1600, true, "reels", STACK);
        p.frame.above = true;
        let l = laid(&p);
        let c = l.camera.unwrap();
        assert!(c.y < l.card.y && (c.y - 65.0).abs() < 1.0 && (l.card.y + l.card.h - 1920.0 + 64.8).abs() < 1.0, "{l:?}");
        // Without a margin they fill it all, side to side.
        p.frame.pad = [0.0; 4];
        let l = laid(&p);
        let c = l.camera.unwrap();
        assert_eq!((c.x, c.y, c.w), (0.0, 0.0, 1080.0));
        assert!((l.card.w - 1080.0).abs() < 1e-6 && (c.h + l.card.h - 1920.0).abs() < 1.0);
        // The one that has it hidden has no piece for it.
        p.camera.show = false;
        assert_eq!(laid(&p).layout, Layout::Fit);
        assert_eq!(offered(&p), [FIT, FILL]);
    }

    #[test]
    fn words_stay_off_what_the_platforms_cover() {
        for (sw, sh) in SHAPES {
            for layout in [FIT, FILL, STACK] {
                for above in [false, true] {
                    let mut p = project(sw, sh, true, "reels", layout);
                    p.frame.above = above;
                    let l = laid(&p);
                    let w = l.words();
                    assert!(w.y >= 191.0 && w.y + w.h <= 1537.0 && w.w > 800.0 && w.h > 100.0, "{layout}: {w:?}");
                    let end = match l.captions() {
                        Spot::Floor(f) => f * 1920.0,
                        Spot::Seam { y, .. } => y,
                        Spot::Put { .. } => unreachable!("nobody put them"),
                    };
                    assert!((400.0..=1536.5).contains(&end), "{layout}: {end}");
                    let b = l.bubble(Card { x: 800.0, y: 1600.0, w: 240.0, h: 240.0 });
                    assert!((b.y, b.h) == (1296.0, 240.0), "{b:?}");
                }
            }
        }
        // Nothing covers a square one.
        assert_eq!(laid(&project(2560, 1600, false, "square", FIT)).captions(), Spot::Floor(super::super::notes::FLOOR));
    }

    #[test]
    fn captions_that_were_put_stay_where_they_can_be_read() {
        for (preset, top, bottom) in [("reels", 0.10, 0.80), ("square", 0.03, 0.97), ("feed", 0.03, 0.97), ("youtube", 0.03, 0.97), ("original", 0.03, 0.97)] {
            for layout in [FIT, FILL, STACK] {
                let l = laid(&project(2560, 1600, true, preset, layout));
                let (w, h) = l.size;
                for own in [(300.0, 80.0), (500.0, 200.0)] {
                    for x in [0.0, 0.5, 1.0, 7.0, f32::NAN] {
                        for y in [0.0, 0.5, 1.0, -3.0] {
                            let (cx, cy) = l.spot(Some([x, y])).middle(own, (w, h));
                            let what = format!("{preset} {layout} {x} {y}: {cx} {cy}");
                            assert!(cx - own.0 / 2.0 >= 0.03 * w.min(h) && cx + own.0 / 2.0 <= w - 0.03 * w.min(h), "{what}");
                            assert!(cy - own.1 / 2.0 >= top * h - 0.01 && cy + own.1 / 2.0 <= bottom * h + 0.01, "{what}");
                        }
                    }
                    let (cx, cy) = l.spot(Some([0.5, 1.0])).middle(own, (w, h));
                    assert!((cx - w / 2.0).abs() < 1e-6 && (cy + own.1 / 2.0 - bottom * h).abs() < 1e-6);
                }
                assert_eq!(l.spot(None), l.captions());
            }
        }
    }

    #[test]
    fn a_project_from_before_stays_as_it_was() {
        // Its shape was picked when there were no layouts.
        let text = r#"{"version":1,"clips":[{"id":1,"dir":"/a","file":"screen.mkv","width":2560,"height":1600,"len":1000,"camera":true}],
            "timeline":[{"clip":1,"to":1000}],"frame":{"aspect":0.5625,"pad":[0.1,0.1,0.1,0.1]}}"#;
        let p: Project = serde_json::from_str(text).unwrap();
        assert!(reshaped(&p) && formats::now(&p).is_none());
        let l = laid(&p);
        assert_eq!((l.layout, l.window, l.camera), (Layout::Own, None, None));
        assert_eq!(l.card, plan::rest(&p.frame, 1.6, 1440, 2560));
        assert_eq!((l.captions(), l.scale(2.2)), (Spot::Floor(super::super::notes::FLOOR), 2.2));
        // And comes back the same from the disk.
        let again: Project = serde_json::from_str(&serde_json::to_string_pretty(&p).unwrap()).unwrap();
        assert_eq!(p, again);
    }
}
