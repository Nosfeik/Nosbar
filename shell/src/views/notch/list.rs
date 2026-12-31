//! A list whose highlight glides from row to row and that scrolls after it.
//! Only the rows in view are built, so its length does not matter.
//!
//! The highlight is a soft box with the ghost at its start: it is where you
//! are, as on the workspace in use. The rows keep their ink under it.
//!
//! What the pages that are a list have in common is here too: the field over
//! it, its card, its rows and the two columns of the ones with a detail.

use std::ops::Range;

use super::super::Msg;
use super::kit as k;
use super::pieces::{self as p, size};
use crate::settings::tr;
use crate::ui::{self, tween, Align, Color, Edges, Element, Font, FontWeight, Radius, ScrollDir};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct List {
    pub sel: usize,
    /// Pixels above the view.
    off: f32,
}

/// Measures of a list (logical px).
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub row: f32,
    pub gap: f32,
    /// Height of the view.
    pub view: f32,
}

/// What a row leaves at its start for the ghost of `cursor`: what it has
/// starts under the text of the search (`kit::search`), and the ghost goes
/// under its magnifier.
pub const GUTTER: f32 = LEAD + k::ICON + 10.0;
const LEAD: f32 = 14.0;
const GHOST: f32 = 16.0;

/// The highlight of a row in Ajustes, a soft box and the ghost in `ink` at its
/// start: the one of the menus is `pieces::cursor`.
pub fn cursor(ink: Color) -> Element<Msg> {
    let ghost = k::glyph(super::frame::GHOST, GHOST).halign(Align::Start).valign(Align::Center).with(|s| {
        s.color = Some(ink);
        s.margin.left = LEAD + (k::ICON - GHOST) / 2.0;
    });
    ui::overlay(vec![ghost]).with(|s| {
        s.fill(if crate::theme::is_glass() { ui::Fill::drop(k::thick(), 1.0) } else { k::common().into() });
        s.radius = Radius::all(k::RADIUS);
        k::edge(s, k::text(), 2.0);
    })
}

// ---------------------------------------------------------------- the pages

/// What the card of a list has around its rows: less than any other, since the
/// rows have their own.
pub const AIR: f32 = 5.0;
/// The column of the list in the pages that have a detail, how wide both are,
/// and how many rows the one of the clipboard shows.
pub const COLUMN: f32 = 344.0;
pub const DETAIL: f32 = 592.0;
pub const SEEN: usize = 7;

/// From a row to the next, on whole pixels as they are laid out.
pub fn step() -> f32 {
    ui::whole(size::MAIN) + ui::whole(size::ROWS)
}
/// What `n` rows take.
pub fn tall(n: usize) -> f32 {
    (n as f32 * step() - ui::whole(size::ROWS)).max(0.0)
}
/// What the card of a list takes, with `rows` that tall.
pub fn card_of(rows: f32) -> f32 {
    rows + 2.0 * ui::whole(AIR)
}
/// The size of the pages with a detail: the field, the filters of the
/// clipboard and `SEEN` rows. The notes have more room for theirs.
pub fn split_size() -> (f32, f32) {
    let head = ui::whole(size::MAIN) + ui::whole(size::BETWEEN);
    (COLUMN + ui::whole(size::GAP) + DETAIL, 2.0 * head + card_of(tall(SEEN)))
}

/// The field on top of a list. `key` is the one of `Msg::Input`.
pub fn field(key: &'static str, value: &str, icon: &str) -> Element<Msg> {
    let icon = k::glyph(icon, 19.0).with(|s| (s.color, s.raw_color, s.margin.right) = (Some(p::dim_raised()), true, size::CHANNEL));
    let input = ui::input(key, value, "", move |t| Msg::Input(key, t), Some(Msg::Submit(key))).with(|s| {
        (s.font, s.font_size, s.color) = (Some(Font::Condensed), Some(16.0), Some(k::text()));
    });
    ui::row(vec![icon, input.valign(Align::Center).expand(true)]).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::vh(0.0, 14.0);
        s.fill(k::groove(k::pane()));
        k::edge(s, k::line(), 1.5);
    })
}
/// The button beside it: alone on the black, it has the corners of a card.
pub fn beside(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.radius = Radius::all(size::CARD_R))
}
/// Its card, around the `rows`.
pub fn card(rows: Element<Msg>) -> Element<Msg> {
    p::card(AIR, 0.0, vec![rows.expand(true)])
}
/// A list and the detail of the row where you are. `left` is what the first
/// column has, one under the other.
pub fn split(left: Vec<Element<Msg>>, detail: Element<Msg>) -> Element<Msg> {
    let left = ui::column(left).spacing(size::BETWEEN).with(|s| s.width = Some(COLUMN));
    ui::row(vec![left, detail.expand(true)]).spacing(size::GAP)
}

/// The button that keeps what is on screen first in its list. `key` is its
/// glide: one for each, or going from one that is kept to another would fade.
pub fn pin(key: &str, on: bool, msg: Msg) -> Element<Msg> {
    let is = p::Is::on(key, on);
    let p::Is::On(t) = is else { return ui::spacer() };
    let glyph = k::glyph(k::g::PUSH_PIN, size::ICON).with(|s| (s.color, s.raw_color) = (Some(p::on_glyph().mix(p::dim_raised(), t)), true));
    p::faced(p::Over::Card, is, glyph, msg).tooltip(if on { tr("Soltar", "Unpin") } else { tr("Fijar", "Pin") })
}

/// What a row has, past the ghost's place: no box, the highlight goes under it.
pub fn row(parts: Vec<Element<Msg>>) -> Element<Msg> {
    ui::row(parts).spacing(size::CHANNEL).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges { left: p::PAST_CURSOR, right: size::ENDS, ..Edges::ZERO };
        s.color = Some(k::text());
    })
}
/// What a row says: its name, and what else in a second line.
pub fn says(name: Element<Msg>, more: Option<Element<Msg>>) -> Element<Msg> {
    ui::column(std::iter::once(name).chain(more).collect()).spacing(1.0).valign(Align::Center).expand(true)
}
pub fn name(t: impl Into<String>) -> Element<Msg> {
    k::label(t, size::NAME, FontWeight::Bold)
}
/// The square of a row for what has no picture of its own. `cover`: how much of
/// the highlight is under it; `ink` is its glyph out of there.
pub fn square(glyph: &str, ink: Color, cover: f32) -> Element<Msg> {
    ui::row(vec![k::glyph(glyph, 18.0).expand(true)]).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(SQUARE), Some(SQUARE));
        s.radius = Radius::all(size::FACE_R);
        let hole = if crate::theme::is_glass() { k::pane() } else { k::bg() };
        s.background = Some(hole.mix(k::common(), cover));
        (s.color, s.raw_color) = (Some(k::accent_ink().mix(ink, cover)), true);
    })
}
pub const SQUARE: f32 = 32.0;

impl Shape {
    /// On whole pixels, as each row is.
    fn step(&self) -> f32 {
        ui::whole(self.row) + ui::whole(self.gap)
    }
    fn max(&self, n: usize) -> f32 {
        (n as f32 * self.step() - ui::whole(self.gap) - self.view).max(0.0)
    }
    /// Rows that fit whole.
    pub fn page(&self) -> usize {
        ((self.view + self.gap) / self.step()).floor().max(1.0) as usize
    }
}

impl List {
    /// Select row `i` of `n` and bring it into view.
    pub fn select(&mut self, i: usize, n: usize, s: Shape) {
        self.sel = i.min(n.saturating_sub(1));
        let y = self.sel as f32 * s.step();
        self.off = self.off.min(y).max(y + s.row - s.view).clamp(0.0, s.max(n));
    }

    /// `by` rows away from the selected one.
    pub fn moved(&self, by: isize, n: usize) -> usize {
        self.sel.saturating_add_signed(by).min(n.saturating_sub(1))
    }

    pub fn wheel(&mut self, dir: ScrollDir, n: usize, s: Shape) {
        let by = if dir == ScrollDir::Up { -s.step() } else { s.step() };
        self.off = (self.off + by).clamp(0.0, s.max(n));
    }

    /// `row(i, cover)`: row `i`, covered by the highlight `cover` (0..=1).
    /// `id` starts with "<window>/": the glides are kept under it. With a
    /// transparent `mark` there is no highlight.
    pub fn view(
        &self,
        id: &'static str,
        n: usize,
        s: Shape,
        mark: Color,
        on_wheel: impl Fn(ScrollDir) -> Msg + Send + Sync + 'static,
        row: impl Fn(usize, f32) -> Element<Msg>,
    ) -> Element<Msg> {
        let off = tween::value(&format!("{id}/off"), self.off.min(s.max(n)), k::MS);
        let sel = tween::value(&format!("{id}/sel"), self.sel as f32, 160);
        let at = |e: Element<Msg>, y: f32| {
            e.valign(Align::Start).with(|st| {
                st.height = Some(s.row);
                st.margin.top = ui::whole(y);
            })
        };
        let mut layers = Vec::new();
        if n > 0 && mark.a > 0 {
            layers.push(at(p::cursor(), sel * s.step() - off));
        }
        let first = (off / s.step()).floor() as usize;
        let last = (((off + s.view) / s.step()).ceil() as usize).min(n);
        for i in first..last {
            let cover = (1.0 - (sel - i as f32).abs()).clamp(0.0, 1.0);
            layers.push(at(row(i, cover), i as f32 * s.step() - off));
        }
        ui::scroll(id, ui::overlay(layers)).on_scroll(on_wheel).with(|st| st.height = Some(s.view))
    }
}

/// Secondary data on a row covered `cover` by the highlight: it comes
/// closer to the ink of the rest.
pub fn second(e: Element<Msg>, cover: f32) -> Element<Msg> {
    // (On glass a bit more: on what marks a row it was at the edge of asking for a glow around it.)
    let on_it = if crate::theme::is_glass() { p::dim_raised().mix(k::text(), 0.6) } else { p::dim_raised() };
    e.with(|s| (s.color, s.raw_color) = (Some(on_it.mix(p::dim(), cover)), true))
}

/// Text with the part of it that was looked for marked.
pub fn marked(text: &str, at: Option<Range<usize>>, size: f32, weight: FontWeight, cover: f32) -> Element<Msg> {
    let Some(r) = at else { return k::label(text, size, weight) };
    let bit = |t: &str| ui::text_with(t, ui::Ellipsize::None, false, None);
    // (On light glass the accent, so small, asked for a white glow around it, that hid its box.)
    let ink = if crate::theme::is_glass() && crate::theme::is_light() { k::text() } else { k::accent_glyph() };
    let hit = bit(&text[r.clone()]).with(|s| {
        s.color = Some(ink);
        s.background = Some(k::accent().alpha(0.16 * cover));
        s.radius = Radius::all(4.0);
    });
    let rest = ui::text_with(&text[r.end..], ui::Ellipsize::End, false, None).halign(Align::Start).expand(true);
    ui::row(vec![bit(&text[..r.start]), hit, rest]).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(size);
        s.font_weight = Some(weight);
    })
}

/// The box of a row: only the highlight fills it, or the pointer. What it
/// has starts after the ghost's place.
pub fn boxed(e: Element<Msg>, cover: f32, msg: Msg) -> Element<Msg> {
    let e = e.with(|s| {
        s.radius = Radius::all(size::BOX_R);
        s.color = Some(k::text());
        s.padding.left = p::PAST_CURSOR;
    });
    let e = if cover > 0.0 { e } else { e.hover(k::lights(p::row_over())).pressed(k::lights(k::common())) };
    e.on_click(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selected_row_stays_in_view() {
        let s = Shape { row: 56.0, gap: 4.0, view: 300.0 };
        assert_eq!(s.page(), 5);
        let mut l = List::default();
        l.select(4, 20, s);
        assert_eq!(l.off, 0.0);
        l.select(7, 20, s);
        assert_eq!(l.off, 7.0 * 60.0 + 56.0 - 300.0);
        l.select(0, 20, s);
        assert_eq!(l.off, 0.0);
        // The end, with no room left under it, and past it.
        l.select(99, 20, s);
        assert_eq!((l.sel, l.off), (19, 20.0 * 60.0 - 4.0 - 300.0));
        l.wheel(ScrollDir::Down, 20, s);
        assert_eq!(l.off, 896.0);
        // Fewer rows: back to where they are.
        l.select(1, 3, s);
        assert_eq!((l.sel, l.off), (1, 0.0));
        l.select(0, 0, s);
        assert_eq!((l.sel, l.moved(1, 0)), (0, 0));
    }
}
