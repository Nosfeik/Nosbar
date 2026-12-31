//! What a tree has at a scale that it does not have at 1x: text that is cut,
//! pieces out of their box, lists that scroll for some pixels, pieces of a
//! kind that stop being the same size or being centered, and seams between two
//! that touch. For the tests that go over every surface
//! at the scales GNOME gives (`views::notch::scales`).

use std::collections::BTreeMap;

use super::element::{Element, Ellipsize, Kind};
use super::layout::{child_at, child_count, display_text, is_vertical, Ctx, LNode, Layouter, RectF};
use super::scale::{self, Scale};
use super::state::ViewState;
use super::style::Inherit;
use super::text::TextSpec;

/// The ones GNOME offers for a 2560x1600 panel, past 1.
pub const SCALES: [f32; 4] = [1.25, 4.0 / 3.0, 1.5, 5.0 / 3.0];

/// A visible element, in device pixels.
struct Piece {
    name: String,
    rect: RectF,
    /// The part of it that shows.
    shown: RectF,
    /// It and what holds it: how much goes past each side.
    out: [f32; 4],
    /// What a text is short of, across and down.
    short: (f32, f32),
    text: bool,
    /// All that it says, if it is a text.
    says: String,
    paints: bool,
    /// How much of it a list hides below its end, if it is one.
    scrolls: Option<f32>,
    /// Inside a list that has more than it shows.
    rolled: bool,
}

type Pieces = BTreeMap<Vec<u32>, Piece>;

fn walk<M>(cx: &mut Ctx, (el, n): (&Element<M>, &LNode), inh: &Inherit, (clip, holder, rolled): (RectF, RectF, bool), path: &mut Vec<u32>, out: &mut Pieces) {
    if !el.visible || el.style.opacity <= 0.0 {
        return;
    }
    let inh = inh.child(&el.style);
    let (mut short, mut says) = ((0.0, 0.0), String::new());
    if let Kind::Text { text, ellipsize, wrap, angle, limit_chars } = &el.kind {
        let t = display_text(text, *limit_chars);
        let spec = TextSpec { text: &t, font: inh.font, size: inh.size, weight: inh.weight, wrap: *wrap, ellipsize: *ellipsize };
        let (long, high) = if is_vertical(*angle) { (n.content.h, n.content.w) } else { (n.content.w, n.content.h) };
        // One that wraps is short of lines, not of width.
        let need = cx.text.measure(&TextSpec { ellipsize: Ellipsize::None, ..spec }, wrap.then_some(long));
        short = ((need.0 - long).max(0.0), (need.1 - high).max(0.0));
        if *wrap {
            short.0 = 0.0;
        }
        says = t.to_string();
    }
    let r = n.rect;
    let sides = [holder.y - r.y, r.right() - holder.right(), r.bottom() - holder.bottom(), holder.x - r.x];
    let nothing = RectF::new(r.x, r.y, 0.0, 0.0);
    let scrolls = matches!(el.kind, Kind::Scroll { .. }).then_some(n.scroll_max);
    out.insert(
        path.clone(),
        Piece {
            name: super::probe::describe(el, path),
            rect: r,
            shown: r.intersect(&clip).unwrap_or(nothing),
            out: sides.map(|v| v.max(0.0)),
            short,
            text: matches!(el.kind, Kind::Text { .. }),
            says,
            paints: el.style.background.is_some_and(|c| c.a > 0),
            scrolls,
            rolled,
        },
    );
    let rolled = rolled || scrolls.is_some_and(|s| s > 0.0);
    let clip = n.clip.map_or(clip, |c| c.intersect(&clip).unwrap_or(nothing));
    for i in 0..child_count(el) {
        if let (Some(e), Some(c)) = (child_at(el, i), n.children.get(i)) {
            path.push(i as u32);
            walk(cx, (e, c), &inh, (clip, r, rolled), path, out);
            path.pop();
        }
    }
}

fn pieces<M>(view: &impl Fn() -> Element<M>, (w, h): (f32, f32), scale: Scale) -> Pieces {
    let mut el = scale::viewing(scale, view);
    scale.element(&mut el);
    super::OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        let cx = c.get_or_insert_with(Ctx::default);
        let old = std::mem::replace(&mut cx.scale, scale);
        let vs = ViewState::default();
        let (w, h) = (scale.px(w), scale.px(h));
        let root = Layouter::new(cx, &vs).layout(&el, w, h);
        let (all, inh) = (RectF::new(0.0, 0.0, w, h), cx.inherit());
        let mut out = Pieces::new();
        walk(cx, (&el, &root), &inh, (all, all, false), &mut Vec::new(), &mut out);
        cx.scale = old;
        cx.end_frame();
        out
    })
}

/// Where the piece called `name` (its key, or `~` and its transition) is in
/// the surface `view` draws in `size` (logical): (x, y, width, height), in
/// device pixels.
pub fn place<M>(view: impl Fn() -> Element<M>, size: (f32, f32), scale: f32, name: &str) -> Option<(f32, f32, f32, f32)> {
    let name = format!("{name} @");
    pieces(&view, size, Scale::output(scale)).into_values().find(|p| p.name.starts_with(&name)).map(|p| (p.rect.x, p.rect.y, p.rect.w, p.rect.h))
}

/// What of the surface `view` draws in `size` (logical) can't be read: text that
/// is cut, and pieces that no list leads to and are not whole. Each by what it
/// says, or by its key.
pub fn lost<M>(view: impl Fn() -> Element<M>, size: (f32, f32), scale: Scale) -> Vec<String> {
    let mut found = Vec::new();
    for p in pieces(&view, size, scale).into_values() {
        let who = p.name.split(" @").next().unwrap_or_default();
        if who.starts_with('?') || p.rect.w <= 0.0 || p.rect.h <= 0.0 {
            continue;
        }
        if p.text && !p.rolled && p.short.0 > 1.0 {
            found.push(format!("cut: {who}"));
        }
        // The line of a text is a pixel or so taller than its box, and its
        // letters are not.
        if p.text && !p.rolled && p.short.1 > 1.5 * scale.factor().max(1.0) {
            found.push(format!("low: {who}"));
        }
        if !p.rolled && (p.rect.w - p.shown.w).max(p.rect.h - p.shown.h) >= 1.0 {
            found.push(format!("hidden: {who}"));
        }
    }
    found
}

/// The texts that are not whole or go out of what holds them, in a list too:
/// what each says and by how much.
pub fn tight<M>(view: impl Fn() -> Element<M>, size: (f32, f32), scale: f32) -> Vec<(String, f32)> {
    let scale = Scale::output(scale);
    let least = 1.5 * scale.factor().max(1.0);
    pieces(&view, size, scale)
        .into_values()
        .filter(|p| p.text && p.rect.w > 0.0 && p.rect.h > 0.0)
        .map(|p| (p.says, p.short.0.max(p.short.1 - least).max(p.out[1]).max(p.out[3])))
        .filter(|(_, by)| *by > 1.0)
        .collect()
}

/// What is wrong at `scale` in the surface `view` draws in `size` (logical),
/// next to the same at 1x.
pub fn worse<M>(view: impl Fn() -> Element<M>, size: (f32, f32), scale: f32) -> Vec<String> {
    let (one, now) = (pieces(&view, size, Scale::default()), pieces(&view, size, Scale::output(scale)));
    let mut found = Vec::new();
    let at = |path: &[u32]| format!("{path:?}");
    let up = |path: &[u32]| {
        // The nearest one with a name of its own.
        (0..path.len()).rev().filter_map(|n| now.get(&path[..n])).map(|p| &p.name).find(|n| !n.starts_with(['\'', '?'])).cloned().unwrap_or_default()
    };
    for (path, p) in &now {
        let Some(q) = one.get(path) else { continue };
        let who = || format!("{} in {} {}", p.name, up(path), at(path));
        if p.short.0 > 0.0 && q.short.0 == 0.0 {
            found.push(format!("cut: {} short of {:.1} px", who(), p.short.0));
        }
        // The line of a text is a pixel taller than its box: nothing is cut.
        if p.short.1 > 1.0 && q.short.1 == 0.0 {
            found.push(format!("low: {} short of {:.1} px", who(), p.short.1));
        }
        if p.scrolls > Some(0.0) && q.scrolls == Some(0.0) {
            found.push(format!("rolls: {} has {:.1} px more than it shows", who(), p.scrolls.unwrap_or(0.0)));
        }
        // What a list has past its end is not lost.
        let listed = p.rolled && q.rolled;
        for (i, side) in ["top", "right", "bottom", "left"].into_iter().enumerate() {
            if listed && i % 2 == 0 {
                continue;
            }
            let more = p.out[i] - q.out[i] * scale;
            if more > 1.0 {
                found.push(format!("out: {} by {:.1} px at the {side}", who(), more));
            }
        }
        let whole = |p: &Piece| (p.rect.w - p.shown.w).max(p.rect.h - p.shown.h);
        if !listed && whole(q) <= 0.01 && whole(p) >= 1.0 && p.rect.w > 0.0 && p.rect.h > 0.0 {
            found.push(format!("hidden: {} by {:.1} px", who(), whole(p)));
        }
        let Some((last, dad)) = path.split_last() else { continue };
        // A mark, and what it was on: in the pieces beside it, however deep.
        let mid = |r: &RectF| [r.x + r.w / 2.0, r.y + r.h / 2.0];
        let small = |p: &Piece| p.rect.w.max(p.rect.h) < 80.0 * scale && p.rect.w > 0.0 && p.rect.h > 0.0;
        if p.paints && small(p) {
            for (other, b) in now.range(dad.to_vec()..).take_while(|(o, _)| o.starts_with(dad)) {
                let Some(c) = one.get(other).filter(|_| !other.starts_with(path) && small(b)) else { continue };
                let (was, is) = ([0, 1].map(|i| mid(&q.rect)[i] - mid(&c.rect)[i]), [0, 1].map(|i| mid(&p.rect)[i] - mid(&b.rect)[i]));
                if was.iter().all(|v| v.abs() < 0.51) && is.iter().any(|v| v.abs() > 1.6) {
                    found.push(format!("off: {} is {is:?} px from the middle of {}", who(), b.name));
                }
            }
        }
        // Siblings: the same size, and touching.
        for j in last + 1..last + 40 {
            let brother: Vec<u32> = dad.iter().copied().chain([j]).collect();
            let (Some(b), Some(c)) = (now.get(&brother), one.get(&brother)) else { continue };
            // Where one more piece had to go, others are in its place: not
            // the same two (their names have the path, that is the same).
            if p.name != q.name || b.name != c.name {
                continue;
            }
            if p.text || b.text || !(p.paints && b.paints) {
                continue;
            }
            let same = |a: f32, b: f32| (a - b).abs() < 0.01 && a > 0.0;
            for (what, old, new) in [("wide", (q.rect.w, c.rect.w), (p.rect.w, b.rect.w)), ("high", (q.rect.h, c.rect.h), (p.rect.h, b.rect.h))] {
                // Equal shares of a room that is not a multiple: a pixel.
                if same(old.0, old.1) && (new.0 - new.1).abs() > 1.01 {
                    found.push(format!("uneven: {} is {} px {what} and {} {}", who(), new.0, b.name, new.1));
                }
            }
            // One beside the other or under it: on another line, where one ends
            // and the other starts can be the same by chance.
            let level = q.rect.y < c.rect.bottom() && c.rect.y < q.rect.bottom();
            let plumb = q.rect.x < c.rect.right() && c.rect.x < q.rect.right();
            for (touch, old, new) in [(level, c.rect.x - q.rect.right(), b.rect.x - p.rect.right()), (plumb, c.rect.y - q.rect.bottom(), b.rect.y - p.rect.bottom())] {
                if touch && old == 0.0 && new != 0.0 {
                    found.push(format!("seam: {} and {} are {new} px apart", who(), b.name));
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::{column, give, overlay, row, scale::viewing, scroll, size_of, text, text_with, whole, within, Align, Color};
    use super::*;

    type El = Element<()>;

    fn piece(w: f32, h: f32) -> El {
        row(vec![]).with(|s| (s.width, s.height) = (Some(w), Some(h)))
    }

    /// The parts of a line are what the line is, whatever each rounds to.
    #[test]
    fn whole_parts_add_up_to_their_row() {
        for scale in SCALES {
            viewing(Scale::output(scale), || {
                for part in [24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 92.0] {
                    for n in 1..=12 {
                        let all = column((0..n).map(|_| piece(10.0, part)).collect());
                        let tall = size_of(&all, 100.0, 4000.0).1;
                        assert!((tall - n as f32 * whole(part)).abs() < 0.01, "{n} of {part} at {scale}: {tall}");
                        assert!(whole(within(500.0 / part)) <= 500.0 / part + 0.01);
                    }
                }
            });
        }
    }

    /// What the parts of a line round up comes out of its gaps: neither the
    /// text is cut nor the last one goes past the end.
    #[test]
    fn the_gaps_of_a_line_give_what_rounding_takes() {
        let name = || text("Captura de pantalla");
        for scale in SCALES {
            let line = || {
                let own = size_of(&name(), 400.0, 40.0).0;
                let parts = vec![piece(18.0, 18.0), name(), piece(18.0, 18.0), piece(18.0, 18.0)];
                // As long as they add up to before rounding.
                row(vec![row(parts).spacing(10.0).with(|s| s.width = Some(own + 3.0 * 18.0 + 3.0 * 10.0))])
            };
            assert_eq!(worse(line, (400.0, 40.0), scale), Vec::<String>::new(), "at {scale}");
            assert!(viewing(Scale::output(scale), || give(3)) > 0.0);
        }
        assert_eq!(viewing(Scale::output(1.0), || give(3)), 0.0);
        assert_eq!(viewing(Scale::output(2.0), || give(3)), 0.0);
    }

    /// It sees what it is there for: a name as wide as at 1x, a mark that goes
    /// by steps of 1x and a list as tall as its rows were before rounding.
    #[test]
    fn it_finds_what_was_wrong() {
        let found = |view: &dyn Fn() -> El, what: &str| {
            assert!(worse(view, (600.0, 600.0), 1.0).is_empty(), "{what}");
            let all = worse(view, (600.0, 600.0), 5.0 / 3.0).into_iter().chain(worse(view, (600.0, 600.0), 1.25)).collect::<Vec<_>>();
            assert!(all.iter().any(|f| f.starts_with(what)), "{what}: {all:?}");
        };
        let name = || text_with("Apagar el equipo ahora mismo", Ellipsize::End, false, None);
        let own = viewing(Scale::default(), || size_of::<()>(&name(), 400.0, 40.0).0);
        found(&|| row(vec![name().with(|s| s.width = Some(own))]), "cut");
        let cells = || (0..10).map(|_| piece(28.0, 28.0)).collect();
        let mark = || {
            piece(24.0, 24.0).halign(Align::Start).valign(Align::Center).with(|s| {
                s.margin.left = 9.0 * 28.0 + 2.0;
                s.background = Some(Color::hex(0xffffff));
            })
        };
        found(&|| column(vec![overlay(vec![mark(), row(cells())])]), "off");
        found(&|| column(vec![scroll("list", column(cells())).with(|s| s.height = Some(280.0))]), "rolls");
        // Two of one size, that touch at 1x and are neither at the others.
        let cell = |h: f32, over: f32, name: &str| {
            piece(28.0, h).key(name.to_owned()).with(|s| {
                s.background = Some(Color::hex(0xffffff));
                s.margin.top = over;
            })
        };
        let step = || if give(3) > 0.0 { 3.0 } else { 0.0 };
        found(&|| column(vec![cell(28.0, 0.0, "a"), cell(28.0 + step(), 0.0, "b")]), "uneven: a");
        found(&|| column(vec![cell(28.0, 0.0, "a"), cell(28.0, step(), "b")]), "seam: a");
        // On the same line, even if only a part of it, it is a seam; on another
        // one it is not, whatever their sides do.
        let two = |down: f32| {
            let b = cell(28.0, down, "b").with(|s| s.margin.left = 28.0 + step());
            column(vec![overlay(vec![cell(28.0, 0.0, "a"), b].into_iter().map(|e| e.halign(Align::Start).valign(Align::Start)).collect())])
        };
        found(&|| two(0.0), "seam: a");
        found(&|| two(20.0), "seam: a");
        for scale in SCALES {
            assert_eq!(worse(|| two(42.0), (600.0, 600.0), scale), Vec::<String>::new(), "at {scale}");
        }
        // Another piece in the place of one that had to go is neither.
        let other = || column(vec![cell(28.0, 0.0, "a"), cell(28.0 + step(), step(), if step() > 0.0 { "c" } else { "b" })]);
        assert_eq!(worse(other, (600.0, 600.0), 1.25), Vec::<String>::new());
    }
}
