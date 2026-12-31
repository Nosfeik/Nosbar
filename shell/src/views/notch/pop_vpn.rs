//! The tunnels and the pinned target, each copied with a click, and the field
//! that pins another one.

use super::super::{Msg, State};
use super::bar_vpn::{self as piece, run, CROSSHAIR, SHIELD, SLASHED};
use super::kit::{self as k, vstr};
use super::pieces::{self as p, size, Is, Over};
use super::{bar, frame, pop, Pop, POP};
use crate::services::tunnel;
use crate::settings::tr;
use crate::ui::{self, Align, Color, Edges, Element, Font, FontWeight, KeyPress, Radius, Screen, Transition};

const FIELD: &str = "notch/vpn";
const WIDTH: f32 = 258.0;

#[derive(Default)]
pub struct Model {
    /// What is being typed.
    draft: String,
    /// It is not something one can pin.
    bad: bool,
    /// The rows on screen, to move them when they change.
    rows: usize,
}

/// The tunnels, or that there is none, and the target.
fn rows(st: &State) -> usize {
    piece::links(st).len().max(1) + usize::from(!piece::target(st).is_empty())
}

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    // And the field.
    let (n, row) = (rows(st) as f32 + 1.0, ui::whole(size::MAIN));
    (WIDTH, n * row + (n - 1.0) * ui::whole(size::BETWEEN))
}

/// What a row has before its end: an icon and what it is.
fn says(icon: &str, ink: Color, text: &str) -> Vec<Element<Msg>> {
    vec![k::glyph(icon, size::ROW_ICON).with(|s| s.color = Some(ink)), p::row_name(text)]
}
/// A row that a click copies.
fn copies(parts: Vec<Element<Msg>>, words: &[&str], key: String) -> Element<Msg> {
    let mark = p::row_aside(Is::Plain, k::glyph(k::g::COPY, 17.0)).valign(Align::Center);
    p::boxed(Over::Window, Is::Plain, size::MAIN, parts.into_iter().chain([mark]).collect(), run(words)).key(key)
}
/// By itself it has the corners of a card.
fn alone(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.radius = Radius::all(size::CARD_R))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let mut out: Vec<Element<Msg>> = piece::links(st)
        .iter()
        .map(|l| {
            let name = vstr(l, "name");
            let mut parts = says(SHIELD, bar::bare_tint(), vstr(l, "address"));
            parts.push(p::row_aside(Is::Plain, k::label(name, size::NAME, FontWeight::Normal)).valign(Align::Center));
            alone(copies(parts, &["vpn", "copy", name], format!("vpn-link-{name}")))
        })
        .collect();
    if out.is_empty() {
        // Only said: there is nothing to press in it.
        let mut row = p::boxed(Over::Window, Is::Plain, size::MAIN, says(SLASHED, p::dim(), tr("Sin VPN", "No VPN")), Msg::Many(Vec::new()));
        (row.on_click, row.hover, row.pressed) = (None, None, None);
        out.push(alone(row));
    }
    let target = piece::target(st);
    if !target.is_empty() {
        let row = copies(says(CROSSHAIR, bar::bare_tint(), target), &["target", "copy"], "vpn-target".into());
        let clear = p::cell(Over::Window, Is::Plain, size::MAIN, k::g::X, run(&["target", "clear"])).on_release();
        let (l, r) = (size::CARD_R, size::SEAM_R);
        let row = row.expand(true).with(|s| s.radius = Radius { tl: l, tr: r, br: r, bl: l });
        let clear = clear.tooltip(tr("Quitar", "Remove")).key("vpn-target-clear").with(|s| s.radius = Radius { tl: r, tr: l, br: l, bl: r });
        out.push(ui::row(vec![row, clear]).spacing(size::SEAM));
    }
    out.push(field(st));
    ui::column(out).spacing(size::BETWEEN)
}

/// Where another one is typed, and what pins it once it can be.
fn field(st: &State) -> Element<Msg> {
    // With its border, what it has starts where in the rows over it.
    const BORDER: f32 = 1.5;
    const AT: f32 = size::ENDS - BORDER;
    let m = &st.notch.pop_vpn;
    // All of the box takes the click, its icon too.
    let input = ui::input(FIELD, &m.draft, "Target", |t| Msg::Input(FIELD, t), Some(Msg::Submit(FIELD))).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(size::NAME);
        s.color = Some(k::text());
        s.padding = Edges { left: AT + size::ROW_ICON + size::AIR, right: AT, ..Edges::ZERO };
    });
    let icon = p::dimmed(k::glyph(CROSSHAIR, size::ROW_ICON)).halign(Align::Start).untouched().with(|s| s.margin.left = AT);
    let field = alone(ui::overlay(vec![input, icon])).expand(true).with(|s| {
        s.fill(k::groove(k::pane()));
        // On glass what is written in is a veil with no edge, until it says that it is wrong.
        if m.bad || !crate::theme::is_glass() {
            s.border_width = BORDER;
            s.border_color = Some(if m.bad { k::red() } else { k::line() });
        }
    });
    let mut parts = vec![field];
    if tunnel::valid(&m.draft).is_some() {
        let pin = p::button(Over::Window, Is::Main, k::g::CHECK, Msg::Submit(FIELD)).tooltip(tr("Fijar", "Pin"));
        parts.push(alone(pin).key("vpn-pin"));
    }
    ui::row(parts).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN))
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_vpn = Model { rows: rows(st), ..Model::default() };
    Vec::new()
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

/// None = not handled (Escape then closes).
pub fn key(_st: &mut State, _key: &KeyPress) -> Option<Vec<Msg>> {
    None
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    st.notch.pop_vpn = Model { draft: text, bad: false, ..st.notch.pop_vpn };
    Vec::new()
}

/// Pinned, it is in the bar: nothing more to do here.
pub fn submit(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.pop_vpn;
    match tunnel::valid(&m.draft) {
        Some(target) => {
            m.draft.clear();
            vec![run(&["target", "set", &target]), Msg::Close(POP)]
        }
        None => {
            m.bad = !m.draft.trim().is_empty();
            Vec::new()
        }
    }
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != tunnel::TOPIC || pop(st) != Some(Pop::Vpn) {
        return Vec::new();
    }
    let now = rows(st);
    let was = std::mem::replace(&mut st.notch.pop_vpn.rows, now);
    if was == now { Vec::new() } else { vec![Msg::Motion(POP, Transition::fade().resize(frame::POP_CARD))] }
}

#[cfg(test)]
mod tests {
    use super::super::super::ShellApp;
    use super::super::{Act, Pop};
    use super::*;
    use serde_json::json;

    fn open(links: serde_json::Value, target: Option<&str>) -> ShellApp {
        let mut app = ShellApp::new();
        app.st.topics.insert(tunnel::TOPIC, json!({"links": links, "target": target}));
        let _ = super::super::update(&mut app.st, Act::Pop(Pop::Vpn));
        app.st.open.insert(POP);
        app
    }
    const SCREEN: Screen = Screen { width: 1920, height: 1200 };

    #[test]
    fn a_good_one_is_pinned_and_a_bad_one_stays_to_be_fixed() {
        let mut app = open(json!([]), None);
        assert!(submit(&mut app.st).is_empty() && !app.st.notch.pop_vpn.bad, "nothing typed is no mistake");
        typed(&mut app.st, "10.10.11.300".into());
        assert!(submit(&mut app.st).is_empty() && app.st.notch.pop_vpn.bad);
        typed(&mut app.st, " 10.10.11.30 ".into());
        assert!(!app.st.notch.pop_vpn.bad);
        let out = submit(&mut app.st);
        let [Msg::Run(words), Msg::Close(POP)] = &out[..] else { panic!("{out:?}") };
        assert_eq!(words.join(" "), "target set 10.10.11.30");
    }

    #[test]
    fn it_is_as_tall_as_what_it_has() {
        let two = json!([{"name": "tun0", "address": "10.10.14.7"}, {"name": "wg0", "address": "10.8.0.2"}]);
        for (links, target, rows) in [(json!([]), None, 1), (two.clone(), None, 2), (two, Some("box.htb"), 3)] {
            let app = open(links, target);
            let (w, h) = size(&app.st, SCREEN);
            let el = view(&app.st, SCREEN).with(|s| s.font = Some(Font::Condensed));
            assert_eq!(ui::measure(el, w).1, h, "{rows}");
            assert_eq!(h, rows as f32 * (size::MAIN + size::BETWEEN) + size::MAIN);
        }
    }

    #[test]
    fn it_moves_only_when_a_row_comes_or_goes() {
        let mut app = open(json!([{"name": "tun0", "address": "10.10.14.7"}]), Some("a.htb"));
        let mut say = |target: Option<&str>| {
            app.st.topics.insert(tunnel::TOPIC, json!({"links": [{"name": "tun0", "address": "10.10.14.7"}], "target": target}));
            topic(&mut app.st, tunnel::TOPIC).len()
        };
        assert_eq!((say(Some("b.htb")), say(None), say(None), say(Some("b.htb"))), (0, 1, 0, 1));
    }
}
