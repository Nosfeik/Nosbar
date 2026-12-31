//! What the panel leaves to System and to Fans, and how both go about it: one
//! card under the other beside a bar that stands; under one on top two
//! columns, the second one under the tabs. Nothing here is a fixed size of the
//! page: a lower room takes it from what gives (the graph, the lists).

use super::super::super::Msg;
use super::super::pieces::{self as p, size, Cell, Is, Over};
use super::super::{frame, kit as k};
use crate::theme;
use crate::ui::{self, Align, Color, Direction, Edges, Element, Fill, FontWeight, Nav, Radius, Shows, Style};

pub use frame::Room;

impl Room {
    /// Under a bar on top: how wide the first column is, and the size of what
    /// is under the tabs.
    pub fn columns(self) -> (f32, (f32, f32)) {
        let right = self.corner.0;
        (self.size.0 - right - size::GAP, (right, ui::within(self.size.1 - ui::whole(self.corner.1))))
    }

    /// The two columns, `left` of all the height.
    pub fn page(self, left: Element<Msg>, right: Element<Msg>) -> Element<Msg> {
        let (wide, (w, h)) = self.columns();
        let tabs = ui::spacer().expand(false).with(|s| s.height = Some(self.corner.1));
        let right = ui::column(vec![tabs, right.with(|s| s.height = Some(h))]).with(|s| s.width = Some(w));
        ui::row(vec![left.with(|s| (s.width, s.height) = (Some(wide), Some(self.size.1))), right]).spacing(size::GAP)
    }
}

/// `pieces::named` whose glyph is a step dimmer than its name: it says less.
pub fn noted(over: Over, icon: &str, text: &str, msg: Msg) -> Element<Msg> {
    let glyph = k::glyph(icon, size::NAMED_ICON).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
    let name = k::label(text, size::NAME, FontWeight::Bold).valign(Align::Center);
    let e = p::faced(over, Is::Plain, ui::row(vec![glyph, name]).spacing(8.0), msg);
    e.with(|s| (s.width, s.padding) = (None, Edges::vh(0.0, size::SIDES)))
}

/// `pieces::cells` in a card, with names, whose change is one of the whole view
/// (`Msg::Motion`): the transition takes the accent, named `mark`, to the next
/// one with the page. A glide of its own would have the window painted anew in
/// every frame of it.
pub fn cells(mark: &'static str, sel: usize, all: Vec<Cell>) -> Element<Msg> {
    let n = all.len();
    let line = |f: &dyn Fn(usize) -> Element<Msg>| ui::flex(Direction::Row, size::BETWEEN, true, (0..n).map(f).collect());
    let fill = |c: Fill| ui::row(vec![]).with(|s| {
        s.fill(c);
        s.radius = Radius::all(size::CELL_R);
    });
    let face = |i: usize, c: Color| {
        let name = k::label(&all[i].name, size::NAME, FontWeight::Bold).valign(Align::Center);
        let parts = all[i].icon.map(|g| k::glyph(g, size::ICON)).into_iter().chain([name]).collect();
        ui::row(vec![ui::row(parts).spacing(8.0).halign(Align::Center).expand(true)]).with(|s| (s.color, s.raw_color) = (Some(c), true))
    };
    if theme::is_glass() {
        // The engine takes it there, over the page that changes (`ui::glass::lens`).
        let mut top = line(&|i| {
            let e = face(i, k::text()).key(all[i].key.clone()).on_click(all[i].msg.clone()).with(|s| s.radius = Radius::all(size::CELL_R));
            e.hover(k::over_piece()).pressed(k::over_piece())
        });
        top.nav = Some(Nav::Grid(all[sel].key.clone().into()));
        let parts = vec![fill(Fill::drop(k::container(), 1.0)), top, line(&|i| face(i, k::on_tab())).untouched()];
        let way = ui::glass::lens::Way::Row { n, of: n, gap: size::BETWEEN, radius: size::CELL_R };
        return ui::overlay(parts).with(|s| s.height = Some(size::MAIN)).transition(mark).lens(k::held(mark, Some(sel), way, true));
    }
    let back = line(&|i| if i == sel { fill(k::gel()).transition(mark) } else { fill(k::common().into()) });
    let lit = line(&|i| face(i, k::on_accent())).transition_lens(format!("{mark}-ink"), mark);
    let mut top = line(&|i| {
        let own = face(i, k::text());
        let faces = if i == sel { vec![own.shows(Shows::Moving), face(i, k::on_accent()).shows(Shows::AtRest)] } else { vec![own] };
        let e = ui::overlay(faces).key(all[i].key.clone()).on_click(all[i].msg.clone()).with(|s| s.radius = Radius::all(size::CELL_R));
        let over = |c: Color| Style { background: Some(c), ..Style::new() };
        if i == sel { e } else { e.hover(over(p::raised())).pressed(over(k::common())) }
    });
    top.nav = Some(Nav::Grid(all[sel].key.clone().into()));
    ui::overlay(vec![back, top, lit.untouched()]).with(|s| s.height = Some(size::MAIN))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// What the panel leaves on a screen `sh` tall: 600x717 beside
    /// a bar that stands, with the tabs over the page, and 1128x436 under one
    /// on top, with the tabs in its corner.
    pub fn design(upright: bool, sh: f32) -> Room {
        let panel = |tall: f32| tall.min(sh - 64.0);
        if upright {
            Room { size: (578.0, panel(717.0) - 24.0 - size::MAIN - size::GAP), corner: (0.0, 0.0), upright }
        } else {
            Room { size: (1104.0, panel(436.0) - 22.0), corner: (574.4, size::MAIN + size::GAP), upright }
        }
    }

    /// The panel of the design around `page`, with the tabs where they go: for
    /// the pictures, which are put beside the drawings.
    pub fn framed(room: Room, on: usize, page: Element<Msg>) -> (Element<Msg>, (f32, f32)) {
        use super::super::super::kit::g;
        use crate::ui::Side;
        const TABS: [&str; 6] = ["\u{e2c2}", g::IMAGE, g::CPU, g::FAN, "\u{eadc}", "\u{e270}"];
        let one = |(i, icon): (usize, &&'static str)| p::Cell { key: format!("tab-{i}"), icon: Some(icon), name: String::new(), msg: Msg::Close("") };
        let tabs = p::cells(Over::Window, "shot/tabs", Some(on), false, TABS.iter().enumerate().map(one).collect());
        let from = if room.upright { Side::Left } else { Side::Top };
        let (all, round) = if room.upright {
            (vec![tabs, page], p::around(Some(from)))
        } else {
            let tabs = tabs.halign(Align::End).valign(Align::Start).with(|s| s.width = Some(room.corner.0));
            (vec![ui::overlay(vec![page, tabs])], p::around(Some(from)))
        };
        let more = if room.upright { size::MAIN + size::GAP } else { 0.0 };
        let size = (room.size.0 + round.left + round.right, room.size.1 + more + round.top + round.bottom);
        (p::window(Some(from), all).with(|s| (s.width, s.height) = (Some(size.0), Some(size.1))), size)
    }

    /// The monitors the design is tried on, as tall as they are at their scale.
    pub const TALL: [f32; 6] = [1600.0, 1280.0, 1080.0, 900.0, 768.0, 720.0];
}
