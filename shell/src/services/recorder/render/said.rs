//! Captions that go with the voice: the word being said on a color that
//! glides to the next one, or the words coming one by one with their plate.

use std::sync::Arc;

use tiny_skia::{FillRule, Mask, PathBuilder, Transform};

use super::super::project::Captions;
use super::back::{self, Rgba};
use super::layout::Spot;
use super::notes::{self, Seat, ROUND};
use super::scene::Sprite;
use super::words::{Words, ROW};
use crate::editor::frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Whole,
    Mark,
    Build,
}

pub fn how(look: &Captions) -> How {
    match look.spoken.as_str() {
        "mark" => How::Mark,
        "build" => How::Build,
        _ => How::Whole,
    }
}

/// The color of the mark, if it was not given another.
pub const MARK: Rgba = [0x35, 0x84, 0xe4, 255];
/// A word is shown this much before it is heard: the eye takes a moment. And
/// what the mark takes to go to it, or the word to come. All in ms.
const AHEAD: f64 = 50.0;
const GLIDE: f64 = 150.0;
const COMES: f64 = 180.0;
/// How far out of a word the mark goes, and the plate out of its row, in
/// hundredths of a letter as everything in `Words`.
const OVER: f64 = 15.0;
const SLIM: f64 = 3.0;
const PAD: (f64, f64) = (50.0, 22.0);

type Box4 = [f64; 4];

/// A caption while its words are said.
#[derive(Clone, Copy)]
pub struct Told<'a> {
    pub look: &'a Captions,
    pub line: &'a str,
    /// From when to when each word is said, ms of the video from its start.
    pub words: &'a [[f64; 2]],
    pub out: (u32, u32),
    pub place: (Spot, f64),
    pub age: f64,
    pub left: f64,
}

fn soft(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// How far in each word is that has begun, 0..1.
fn begun(words: &[[f64; 2]], age: f64, takes: f64) -> impl Iterator<Item = f64> + '_ {
    words.iter().map_while(move |w| {
        let t = age + AHEAD - w[0];
        // Said from the start: it is there already.
        (t >= 0.0).then(|| if w[0] <= 0.0 { 1.0 } else { (t / takes).min(1.0) })
    })
}

/// The word being said, and how much of the way to it is done. It is all of
/// it before the next one begins.
fn now(words: &[[f64; 2]], age: f64) -> Option<(usize, f64)> {
    let n = begun(words, age, GLIDE).count().checked_sub(1)?;
    let from = words[n][0];
    if from <= 0.0 {
        return Some((n, 1.0));
    }
    let next = words.get(n + 1).map_or(f64::INFINITY, |w| w[0]);
    Some((n, ((age + AHEAD - from) / GLIDE.min(next - from).max(1.0)).min(1.0)))
}

/// What it shows does not change until the next word: which one that is.
pub fn still(how: How, words: &[[f64; 2]], age: f64) -> Option<usize> {
    match how {
        How::Mark => now(words, age).filter(|n| n.1 >= 1.0).map(|n| n.0),
        _ => begun(words, age, COMES).all(|p| p >= 1.0).then(|| begun(words, age, COMES).count()),
    }
}

/// Where the mark is, in the measure of the letters.
fn marks(t: &Words, words: &[[f64; 2]], age: f64) -> Vec<Box4> {
    let Some((n, p)) = now(words, age) else { return vec![] };
    let of = |n: usize| -> Vec<(usize, Box4)> {
        let on = t.parts().get(n).map_or(&[][..], |p| &p.on);
        on.iter()
            .map(|(row, a, b)| {
                let y = *row as f64 * f64::from(ROW);
                (*row, [f64::from(*a) - OVER, y + SLIM, f64::from(*b) + OVER, y + f64::from(ROW) - SLIM])
            })
            .collect()
    };
    let to = of(n);
    let last = words[..n].iter().rposition(|w| w[0] < words[n][0]).map(of).unwrap_or_default();
    let (Some(a), Some(b)) = (last.last(), to.first()) else {
        // The first one opens from its left.
        return to.iter().map(|(_, b)| [b[0], b[1], b[0] + (b[2] - b[0]) * soft(p), b[3]]).collect();
    };
    if p >= 1.0 {
        return to.iter().map(|b| b.1).collect();
    }
    if a.0 == b.0 && to.len() == 1 {
        // The side it goes to leaves first: it stretches, and gathers again.
        let slow = p * p * (3.0 - 2.0 * p);
        let (lead, tail) = if b.1[0] >= a.1[0] { (soft(p), slow) } else { (slow, soft(p)) };
        let mix = |i: usize, k: f64| a.1[i] + (b.1[i] - a.1[i]) * k;
        return vec![[mix(0, tail), b.1[1], mix(2, lead), b.1[3]]];
    }
    // To another row: it closes at the end of one and opens in the other.
    let k = soft(p);
    let mut all = vec![[a.1[0] + (a.1[2] - a.1[0]) * k, a.1[1], a.1[2], a.1[3]]];
    all.extend(to.iter().map(|(_, b)| [b[0], b[1], b[0] + (b[2] - b[0]) * k, b[3]]));
    all
}

/// All of `boxes` in one shape, where they are on a sheet.
fn shape(boxes: &[Box4], at: (f64, f64), k: f64, round: f64) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    for b in boxes {
        let r = frame::R::new((at.0 + b[0] * k) as f32, (at.1 + b[1] * k) as f32, ((b[2] - b[0]) * k) as f32, ((b[3] - b[1]) * k) as f32);
        let Some(one) = (r.w > 0.5 && r.h > 0.5).then(|| frame::rrect(r, (round as f32).min(r.w / 2.0).min(r.h / 2.0))).flatten() else { continue };
        pb.push_path(&one);
    }
    pb.finish()
}

fn light(c: Rgba) -> f64 {
    let one = |v: u8| (f64::from(v) / 255.0).powf(2.2);
    0.2126 * one(c[0]) + 0.7152 * one(c[1]) + 0.0722 * one(c[2])
}

/// The color of the letters on the mark: their own if it can be read there.
fn ink(own: Rgba, mark: Rgba) -> Rgba {
    let (a, b) = (light(own), light(mark));
    if (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.0 {
        own
    } else if b > 0.3 {
        [24, 25, 28, 255]
    } else {
        [255; 4]
    }
}

fn seat(t: &Told, entrance: &str) -> Option<Seat> {
    notes::seat(t.look, entrance, t.line, t.out, t.place, t.age, t.left)
}

/// What goes over the caption: the mark, and in it the letters it covers.
pub fn mark(t: &Told) -> Option<Sprite> {
    let s = seat(t, &t.look.entrance)?;
    let boxes = marks(&s.text, t.words, t.age);
    let side = |i: usize, f: fn(f64, f64) -> f64| boxes.iter().map(|b| b[i]).reduce(f);
    let (x0, y0, x1, y1) = (side(0, f64::min)?, side(1, f64::min)?, side(2, f64::max)?, side(3, f64::max)?);
    let k = s.px / 100.0;
    // Where the letters begin, on the output and on the sheet.
    let (ox, oy) = (s.x + s.inside.0, s.y + s.inside.1);
    let (mut pm, x, y, _) = notes::sheet(ox + x0 * k, oy + y0 * k, (x1 - x0) * k, (y1 - y0) * k, 1.0, t.out)?;
    let at = (ox - f64::from(x), oy - f64::from(y));
    let path = shape(&boxes, at, k, s.px * 0.24)?;
    let color = back::color(&t.look.mark, MARK);
    pm.fill_path(&path, &frame::paint([color[0], color[1], color[2], 255]), FillRule::Winding, Transform::identity(), None);
    let mut mask = Mask::new(pm.width(), pm.height())?;
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    let ink = ink(back::color(&t.look.color, [255; 4]), color);
    for (n, part) in s.text.parts().iter().enumerate() {
        let row = |r: usize| r as f64 * f64::from(ROW);
        if part.on.iter().any(|(r, a, b)| boxes.iter().any(|x| x[1] < row(r + 1) && x[3] > row(*r) && x[0] < f64::from(*b) && x[2] > f64::from(*a))) {
            s.text.draw_part(n, &mut pm, ((at.0 as f32, at.1 as f32), s.px as f32), Transform::identity(), ink, Some(&mask));
        }
    }
    Some(Sprite { pix: Arc::new(pm), x, y, alpha: s.alpha })
}

/// The plate of each row as far as its words have come.
fn plates(t: &Words, come: &[f64]) -> Vec<Box4> {
    let on = |n: usize| t.parts()[n].on.iter().copied();
    let rows = (0..t.parts().len()).flat_map(on).map(|o| o.0 + 1).max().unwrap_or(0);
    let mut ends: Vec<(f64, f64)> = (0..rows)
        .map(|r| {
            let its = || (0..t.parts().len()).flat_map(on).filter(move |o| o.0 == r);
            (its().map(|o| f64::from(o.1)).fold(f64::INFINITY, f64::min) - PAD.0, its().map(|o| f64::from(o.2)).fold(0.0, f64::max) + PAD.0)
        })
        .collect();
    // Nearly as long as the one beside it: as long. A step that small is a slip.
    for i in 1..ends.len() {
        if (ends[i].0 - ends[i - 1].0).abs() < 1.6 * ROUND * 100.0 {
            let (a, b) = (ends[i].0.min(ends[i - 1].0), ends[i].1.max(ends[i - 1].1));
            (ends[i], ends[i - 1]) = ((a, b), (a, b));
        }
    }
    // How far each row has come: a new one comes down from the one over it, as
    // wide as its first word. And always ahead of the words, that are never
    // out of it.
    let mut to: Vec<(f64, f64)> = ends.iter().map(|e| (e.0, 0.0)).collect();
    for (n, p) in come.iter().enumerate().take(t.parts().len()) {
        let k = soft(p * 1.8);
        for (row, _, right) in on(n) {
            let last = (n + 1..t.parts().len()).flat_map(on).all(|o| o.0 != row);
            let goal = if last { ends[row].1 } else { f64::from(right) + PAD.0 };
            let (wide, down) = to[row];
            to[row] = if down == 0.0 { (goal, k) } else { (wide + (goal - wide) * k, down) };
        }
    }
    let y = |r: usize| r as f64 * f64::from(ROW);
    ends.iter().zip(&to).enumerate().map(|(r, (e, (to, k)))| [e.0, y(r) + PAD.1 * (1.0 - 2.0 * k), *to, y(r) + PAD.1 + f64::from(ROW) * k]).filter(|b| b[3] > b[1]).collect()
}

/// A caption with only the words that have been said, each coming in as the
/// captions do.
pub fn build(t: &Told) -> Option<Sprite> {
    let s = seat(t, "")?;
    let come: Vec<f64> = begun(t.words, t.age, COMES).collect();
    let (mut pm, x, y, at) = notes::sheet(s.x, s.y, s.w, s.h, 1.0, t.out)?;
    let k = s.px / 100.0;
    let at = (f64::from(at.0) + s.inside.0, f64::from(at.1) + s.inside.1);
    let path = shape(&plates(&s.text, &come), at, k, s.px * ROUND)?;
    pm.fill_path(&path, &frame::paint(notes::PLATE), FillRule::Winding, Transform::identity(), None);
    let color = back::color(&t.look.color, [255; 4]);
    for (n, p) in come.iter().enumerate() {
        let Some((row, a, b)) = s.text.parts().get(n).and_then(|x| x.on.first()) else { continue };
        let mut more = Transform::identity();
        let mut alpha = soft(*p);
        match t.look.entrance.as_str() {
            _ if *p >= 1.0 => {}
            "rise" => more = Transform::from_translate(0.0, ((1.0 - soft(*p)) * s.px * 0.3) as f32),
            "pop" => {
                let size = (0.6 + 0.4 * notes::over(*p)) as f32;
                let (cx, cy) = (at.0 + f64::from((a + b) / 2.0) * k, at.1 + (*row as f64 + 0.5) * f64::from(ROW) * k);
                more = Transform::from_row(size, 0.0, 0.0, size, cx as f32 * (1.0 - size), cy as f32 * (1.0 - size));
                alpha = (p * 3.0).min(1.0);
            }
            _ => {}
        }
        let ink = [color[0], color[1], color[2], (f64::from(color[3]) * alpha).round() as u8];
        s.text.draw_part(n, &mut pm, ((at.0 as f32, at.1 as f32), s.px as f32), more, ink, None);
    }
    Some(Sprite { pix: Arc::new(pm), x, y, alpha: s.alpha })
}

#[cfg(test)]
mod tests {
    use super::super::words::{words, Hand};
    use super::*;

    const WORDS: [[f64; 2]; 4] = [[0.0, 300.0], [320.0, 500.0], [900.0, 1_200.0], [1_250.0, 1_600.0]];
    const LINE: &str = "Abre los\najustes ya";
    const OUT: (u32, u32) = (1080, 1920);

    fn told(look: &Captions, age: f64) -> Told<'_> {
        Told { look, line: LINE, words: &WORDS, out: OUT, place: (Spot::Floor(0.8), 900.0), age, left: 1_000.0 }
    }
    fn look(spoken: &str, entrance: &str) -> Captions {
        Captions { spoken: spoken.into(), entrance: entrance.into(), size: 0.06, ..Default::default() }
    }
    fn laid() -> Arc<Words> {
        words(LINE, Hand { font: "", bold: true, center: true, wrap: None })
    }

    #[test]
    fn the_mark_is_on_the_word_that_is_said() {
        let t = laid();
        let on = |n: usize| t.parts()[n].on[0];
        for (age, n) in [(0.0, 0), (250.0, 0), (600.0, 1), (1_150.0, 2), (1_500.0, 3), (9_000.0, 3)] {
            let m = marks(&t, &WORDS, age);
            let (row, a, b) = on(n);
            assert_eq!(m.len(), 1, "{age}");
            assert!((m[0][0] + OVER - f64::from(a)).abs() < 0.1 && (m[0][2] - OVER - f64::from(b)).abs() < 0.1, "{age}: {m:?}");
            assert!(m[0][1] >= row as f64 * f64::from(ROW), "{age}");
            assert_eq!(still(How::Mark, &WORDS, age), Some(n));
        }
        // On its way to the next it covers some of both; to another row it is
        // in two pieces.
        let way = marks(&t, &WORDS, 330.0);
        assert!(way.len() == 1 && way[0][0] < f64::from(on(1).1) - OVER && way[0][2] > f64::from(on(0).2) + OVER, "{way:?}");
        let way = marks(&t, &WORDS, 900.0);
        assert!(way.len() == 2 && way[0][3] <= way[1][1] && still(How::Mark, &WORDS, 900.0).is_none(), "{way:?}");
        // Before the first one is said there is none.
        assert!(marks(&t, &[[400.0, 500.0]], 100.0).is_empty());
    }

    #[test]
    fn words_that_come_together_do_not_jump() {
        let t = laid();
        let fast = [[0.0, 20.0], [100.0, 120.0], [120.0, 140.0], [120.0, 400.0]];
        let mut last = marks(&t, &fast, 0.0);
        for ms in 1..400 {
            let m = marks(&t, &fast, f64::from(ms));
            if m.len() == 1 && last.len() == 1 && m[0][1] == last[0][1] {
                assert!((m[0][0] - last[0][0]).abs() < 45.0, "{ms}: {last:?} {m:?}");
            }
            last = m;
        }
        assert_eq!(now(&fast, 400.0), Some((3, 1.0)));
    }

    #[test]
    fn the_words_come_with_their_plate_and_end_whole() {
        let t = laid();
        let wide = |come: &[f64]| plates(&t, come).iter().map(|b| (b[2] - b[0]).round()).collect::<Vec<_>>();
        let (one, two, all) = (wide(&[1.0]), wide(&[1.0, 1.0]), wide(&[1.0; 4]));
        assert!(one.len() == 1 && two.len() == 1 && one[0] < two[0], "{one:?} {two:?}");
        let half = wide(&[1.0, 0.2])[0];
        assert!(half > one[0] && half < two[0]);
        assert_eq!(all.len(), 2);
        // The second row comes down, as wide as its first word from the start.
        let down = |p: f64| plates(&t, &[1.0, 1.0, p])[1];
        assert!(down(0.1)[2] == down(1.0)[2] && down(0.1)[3] < down(0.3)[3] && down(0.3)[3] < down(1.0)[3], "{:?}", down(0.1));
        assert!(plates(&t, &[]).is_empty());
        for entrance in ["fade", "rise", "pop", ""] {
            let l = look("build", entrance);
            let ink = |age: f64| build(&told(&l, age)).map_or(0, |s| s.pix.pixels().iter().filter(|p| p.red() > 200).count());
            let n = [200.0, 600.0, 1_150.0, 1_700.0].map(ink);
            assert!(n[0] > 0 && n.is_sorted() && n.windows(2).all(|w| w[0] < w[1]), "{entrance}: {n:?}");
            assert_eq!(still(How::Build, &WORDS, 1_700.0), Some(4));
            assert_eq!(still(How::Build, &WORDS, 330.0), None);
        }
    }

    #[test]
    fn the_mark_goes_exactly_over_the_letters() {
        // On a mark of the color of the plate, with the letters as they were,
        // nothing is seen but the plate getting solid.
        let l = Captions { mark: "#101014ff".into(), ..look("mark", "fade") };
        let t = told(&l, 600.0);
        let under = notes::caption(&l, LINE, OUT, t.place, t.age, t.left).unwrap();
        let over = mark(&t).unwrap();
        let (dx, dy) = ((over.x - under.x) as u32, (over.y - under.y) as u32);
        let mut n = 0;
        for y in 2..over.pix.height() - 2 {
            for x in 12..over.pix.width() - 12 {
                let (a, b) = (over.pix.pixel(x, y).unwrap(), under.pix.pixel(x + dx, y + dy).unwrap());
                if b.alpha() == 255 && a.alpha() == 255 {
                    assert!(a.red().abs_diff(b.red()) < 14, "{x},{y}: {a:?} {b:?}");
                    n += 1;
                }
            }
        }
        assert!(n > 100, "{n}");
    }

    #[test]
    fn what_is_on_the_mark_can_be_read() {
        assert_eq!(ink([255; 4], MARK), [255; 4]);
        assert_eq!(ink([255; 4], [0xf6, 0xd3, 0x2d, 255])[0], 24);
        assert_eq!(ink([0xf6, 0xd3, 0x2d, 255], [0xf6, 0xd3, 0x2d, 255])[0], 24);
        assert_eq!(ink([0x35, 0x84, 0xe4, 255], MARK), [255; 4]);
    }
}
