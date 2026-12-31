//! Tray icons in the bar, and the arrow with the ones that don't fit or
//! that the user keeps out of the way. `tray_drag` moves them by hand.

use super::super::{Msg, State};
use super::kit::{self as k, vstr};
use super::{bar, pop, pop_tray, tray_drag, tray_own, Act, Pop};
use crate::services::tray::Action;
use crate::settings::{self as cfg, tr};
use crate::ui::{self, tween, Align, Color, Edges, Element, Radius, Screen, ScrollDir};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// An icon and the room of its click.
pub const ICON: f32 = 20.0;
pub(super) const CELL: f32 = 28.0;
/// The ends of the pill.
pub(super) const PAD: f32 = 4.0;
/// The arrow with its margins, and the ends of the pill.
const ALONE: f32 = 30.0 + 2.0 * PAD;
/// The icons of programs the pill takes by itself; the rest unfold with its
/// arrow.
const MOST: usize = 6;
/// The ones the user puts there stay, up to these.
const FULL: usize = 10;
/// The bar's own (`tray_own`) take no place from them.
const CELLS: usize = FULL + tray_own::Own::ALL.len();

/// What the longer side of the bar keeps of it: the icons of the programs.
pub(super) const APPS: &str = "apps";

thread_local! {
    /// The bars that keep them behind the arrow for now (`tuck`).
    static TUCKED: RefCell<HashMap<String, bool>> = RefCell::default();
    /// The icons each bar has room for, by its output (`fit`).
    static ROOM: RefCell<HashMap<String, usize>> = RefCell::default();
}
/// The bar being drawn has these px for the pill (None = all it wants).
pub(super) fn fit(px: Option<f32>) {
    let most = px.map_or(CELLS, |px| (((px - ALONE) / CELL).max(0.0) as usize).min(CELLS));
    ROOM.with_borrow_mut(|r| r.insert(bar::output(), most));
}
/// The icons that fit in the bar being drawn, or in all of them.
pub(super) fn room() -> usize {
    if !pill() {
        return 0;
    }
    ROOM.with_borrow(|r| r.get(&bar::output()).or_else(|| r.values().min()).copied().unwrap_or(CELLS))
}

/// The bar being drawn keeps the icons of the programs behind the arrow, but
/// the ones that want something.
pub(super) fn tuck(all: bool) {
    TUCKED.with_borrow_mut(|t| t.insert(bar::output(), all));
}
fn tucked() -> bool {
    TUCKED.with_borrow(|t| t.get(&bar::output()).copied().unwrap_or(false))
}

/// The whole pill; "tray" is its arrow.
pub(super) const PILL: &str = "tray-pill";

/// `Item::key`.
pub fn key(i: &Value) -> String {
    format!("{}{}", vstr(i, "service"), vstr(i, "path"))
}
pub fn hidden(i: &Value) -> bool {
    Kept::now().hides(i)
}
/// Put `app`'s icon behind the arrow, or back in the bar.
pub fn hide(app: &str, hide: bool) -> Msg {
    let mut kept = Kept::now();
    kept.hide(app, hide);
    kept.save()
}

/// Where the user wants the icons, by `Item::app`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    /// The ones put in the bar by hand, in order. One stays here while its
    /// program is closed or it is behind the arrow.
    order: Vec<String>,
    /// The ones behind the arrow.
    hidden: Vec<String>,
}
impl Kept {
    pub fn now() -> Self {
        let list = |key: &str| cfg::with(|s| s.s(key)).split('|').filter(|a| !a.is_empty()).map(str::to_owned).collect();
        Self { order: list("notch.tray_order"), hidden: list("notch.tray_hidden") }
    }
    pub fn save(&self) -> Msg {
        let list = |l: &[String]| cfg::Val::Str(l.join("|"));
        Msg::Settings(vec![("notch.tray_order", list(&self.order)), ("notch.tray_hidden", list(&self.hidden))])
    }
    fn hides(&self, i: &Value) -> bool {
        self.hidden.iter().any(|a| a == vstr(i, "app"))
    }
    /// It goes in the bar as soon as there is room.
    pub fn waits(&self, i: &Value) -> bool {
        !self.hides(i) && self.order.iter().any(|a| a == vstr(i, "app"))
    }
    pub fn hide(&mut self, app: &str, hide: bool) {
        self.hidden.retain(|a| a != app);
        self.hidden.extend(hide.then(|| app.to_owned()));
    }
    /// Put `app` before the icon `at` of the `others`. All of them stay as
    /// they are seen; the ones hidden or closed keep following the one they
    /// followed.
    pub fn place(&mut self, app: &str, at: usize, others: &[&str]) {
        let at = at.min(others.len());
        let mut order: Vec<String> = Vec::new();
        // An app with several icons moves with all of them.
        let (before, after) = others.split_at(at);
        let not_it = |a: &&&str| **a != app;
        for a in before.iter().filter(not_it).chain([&app]).chain(after.iter().filter(not_it)) {
            if !order.iter().any(|o| o == a) {
                order.push((*a).to_owned());
            }
        }
        let mut last = None;
        for a in std::mem::take(&mut self.order) {
            if !order.contains(&a) {
                let after = last.and_then(|l: String| order.iter().position(|o| *o == l));
                order.insert(after.map_or(0, |i| i + 1), a.clone());
            }
            last = Some(a);
        }
        self.order = order;
    }
}
/// The bar shows icons: Aylur's own have an arrow alone.
pub fn pill() -> bool {
    super::top() || crate::theme::nosbar()
}
/// The icons there are, and which go in the bar.
pub fn split(st: &State) -> (Vec<&Value>, Vec<&Value>) {
    let (line, rest) = lineup(st);
    let (shown, kept): (Vec<_>, Vec<_>) = line.into_iter().partition(|i| stays(i));
    (shown, kept.into_iter().chain(rest).collect())
}
/// The ones of the bar with nothing tucked away, and the rest.
fn lineup(st: &State) -> (Vec<&Value>, Vec<&Value>) {
    arranged(k::items(&st.topic("tray")["items"]), &tray_drag::plan(st).unwrap_or_else(Kept::now), room())
}
/// It is not behind the arrow for now (`tuck`).
fn stays(i: &Value) -> bool {
    !tucked() || tray_own::is(i) || i["attention"] == true
}
/// The same for this arrangement, in a bar with room for these icons.
pub(super) fn arranged<'a>(items: &'a [Value], kept: &Kept, room: usize) -> (Vec<&'a Value>, Vec<&'a Value>) {
    let place = |i: &Value| kept.order.iter().position(|a| a == vstr(i, "app"));
    // A new program goes after the others and before ours, unless the user
    // moved those: at that end they stay still when one comes or goes.
    let new = kept.order.iter().rposition(|a| !tray_own::named(a)).map_or(0, |n| n + 1);
    let mut all: Vec<_> = items.iter().filter(|i| vstr(i, "status") != "Passive").collect();
    all.sort_by_key(|i| match place(i) {
        Some(n) => (n, 1),
        None if tray_own::is(i) => (usize::MAX, 0),
        None => (new, 0),
    });
    let (rest, shown): (Vec<_>, Vec<_>) = all.into_iter().partition(|i| kept.hides(i));
    let by_hand = shown.iter().filter(|i| !tray_own::is(i) && place(i).is_some()).count();
    let mut own = shown.iter().filter(|i| tray_own::is(i)).count().min(room);
    let mut programs = by_hand.clamp(MOST, FULL).min(room - own);
    let (shown, more): (Vec<_>, Vec<_>) = shown.into_iter().partition(|i| {
        let left = if tray_own::is(i) { &mut own } else { &mut programs };
        let fits = *left > 0;
        *left -= usize::from(fits);
        fits
    });
    (shown, more.into_iter().chain(rest).collect())
}

/// The picture of an item (or of an entry of its menu), readable on the
/// background of now.
pub fn picture(v: &Value, size: f32) -> Option<Element<Msg>> {
    if let Some(own) = tray_own::picture(v, size) {
        return Some(own);
    }
    let file = vstr(v, if crate::theme::is_light() { "light" } else { "dark" });
    (!file.is_empty()).then(|| {
        one_ink(file).map_or_else(|| ui::image(file, false), |pic| {
            let ink = k::text();
            let gen = super::widgets::draw::gen(("tray-mark", file, ink));
            // (A canvas asks for all the room there is: in a row it would push the name away.)
            ui::canvas(gen, move |w, h| marked(&pic, w, h, ink)).expand(false).with(|s| (s.color, s.raw_color) = (Some(ink), true))
        }).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
    })
}

/// The picture of `file` if it is a mark, on glass: all of it grays of about the same light. As a
/// drawing of one ink it has the one that is read where it is, and a picture has none.
fn one_ink(file: &str) -> Option<Arc<image::RgbaImage>> {
    thread_local! {
        static KNOWN: RefCell<HashMap<String, Option<Arc<image::RgbaImage>>>> = RefCell::new(HashMap::new());
    }
    if !crate::theme::is_glass() {
        return None;
    }
    KNOWN.with_borrow_mut(|known| {
        if known.len() > 128 {
            known.clear();
        }
        known.entry(file.to_owned()).or_insert_with(|| {
            let pic = image::open(file).ok()?.into_rgba8();
            let (mut lo, mut hi) = (255, 0);
            for p in pic.pixels().filter(|p| p.0[3] >= 128) {
                let [r, g, b, _] = p.0;
                let (least, most) = (r.min(g).min(b), r.max(g).max(b));
                if most - least > 30 {
                    return None;
                }
                (lo, hi) = (lo.min(least), hi.max(most));
            }
            (hi >= lo && hi - lo <= 64).then(|| Arc::new(pic))
        }).clone()
    })
}
/// It, in that ink: the grays of its file are the ones of an icon theme for one kind of bar.
fn marked(pic: &image::RgbaImage, w: u32, h: u32, ink: Color) -> Option<tiny_skia::Pixmap> {
    let small = image::imageops::resize(pic, w, h, image::imageops::FilterType::Triangle);
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    for (to, from) in pm.pixels_mut().iter_mut().zip(small.pixels()) {
        *to = tiny_skia::ColorU8::from_rgba(ink.r, ink.g, ink.b, from.0[3]).premultiply();
    }
    Some(pm)
}

/// An icon with everything one can do to it, in a `cell` px square.
pub fn icon(i: &Value, cell: f32, name: String) -> Element<Msg> {
    sized(i, cell, ICON, name)
}
/// The same with a picture of `size` px.
fn sized(i: &Value, cell: f32, size: f32, name: String) -> Element<Msg> {
    let id = key(i);
    let picture = picture(&i["icon"], size).unwrap_or_else(|| k::glyph(APP, size)).expand(true);
    let mut layers = vec![ui::row(vec![picture])];
    if i["attention"] == true {
        layers.push(ui::row(vec![]).halign(Align::End).valign(Align::Start).with(|s| {
            s.width = Some(7.0);
            s.height = Some(7.0);
            s.margin = Edges::all((cell - ICON) / 2.0 - 2.0);
            s.radius = Radius::all(3.5);
            s.background = Some(bar::alarm());
        }));
    }
    let hover = |c| ui::Style { background: Some(c), ..ui::Style::new() };
    let act = move |a: Action| Msg::Tray(id.clone(), a);
    let tip = Some(vstr(i, "tip")).filter(|t| !t.is_empty()).unwrap_or(vstr(i, "title"));
    ui::overlay(layers)
        .with(|s| {
            s.width = Some(cell);
            s.height = Some(cell);
            s.radius = Radius::all((cell * 0.36).round());
        })
        .hover(hover(k::common()))
        .pressed(hover(k::common_hover()))
        .valign(Align::Center)
        .tooltip(tip)
        .key(name)
        .on_click(tray_drag::act(tray_drag::Act::Click(key(i))))
        .on_middle_click(act(Action::Secondary))
        .on_right_click(Msg::Notch(Act::PopTray(pop_tray::Act::Menu(key(i)))))
        .on_scroll(move |d| act(Action::Scroll(if d == ScrollDir::Up { 120 } else { -120 })))
}
pub const APP: &str = "\u{e5da}";

/// Ours are in the ink of the other icons of the bar.
pub(super) fn ink(i: &Value) -> Color {
    if tray_own::is(i) { bar::bare_tint() } else { k::text() }
}

/// The pill (None = no icons).
pub fn view(st: &State, screen: Screen) -> Option<Element<Msg>> {
    // The ones behind the arrow for now are here too: they get smaller, and
    // the others come nearer in the same time.
    let (line, rest) = lineup(st);
    let hung = pop(st).filter(|_| bar::here(&st.notch.pop_out)).and_then(|p| tray_own::hung(st, p));
    let open = hung.as_deref() == Some("tray");
    // Letting go here what the pointer carries keeps it there.
    let marked = open || tray_drag::leaving(st);
    let names: Vec<_> = line.iter().map(|i| format!("tray-{}", key(i))).collect();
    let at = names.iter().position(|n| hung.as_ref() == Some(n));
    // By place, and all of them: one left halfway would keep the bar awake.
    let lits: [f32; CELLS] = std::array::from_fn(|n| bar::opens(&format!("tray/{n}"), at == Some(n)));
    let glass = crate::theme::is_glass();
    let lit = bar::lit("tray", marked);
    if line.is_empty() && rest.is_empty() {
        return None;
    }
    let along = |s: &mut ui::Style, v: f32| if bar::upright() { s.margin.top = v } else { s.margin.left = v };
    let long = bar::slot("tray/len");
    let drawn = tween::shown(&long).is_some();
    let here = |i: &Value| bar::slot(&format!("tray/in/{}", key(i)));
    for i in &rest {
        tween::value(&here(i), 0.0, 0);
    }
    let count = line.iter().filter(|i| stays(i)).count();
    let len = tween::value(&long, count as f32 * ui::whole(CELL), k::MS);
    let cell = |(n, i): (usize, &&Value)| {
        let (id, name, stays) = (key(i), bar::key(&names[n]), stays(i));
        let n_shown = line[..n].iter().filter(|i| self::stays(i)).count();
        // A new one makes its place in the bar there is.
        if drawn && stays && tween::shown(&here(i)).is_none() {
            tween::glide(&here(i), 0.0, 1.0, k::MS);
        }
        let part = tween::value(&here(i), f32::from(u8::from(stays)), k::MS);
        let away = tray_drag::out(st, &id);
        let to = tween::value(&bar::slot(&format!("tray/at/{id}")), n_shown as f32 * ui::whole(CELL), if away { 0 } else { k::MS });
        if part <= 0.0 {
            return None;
        }
        let e = if away {
            tray_drag::hole(st, CELL, name)
        } else {
            // In whole pixels: each size of a picture is made once.
            let mut e = sized(i, CELL, (ICON * part).round().max(1.0), name).with(|s| {
                if glass {
                    bar::wet(s, 0.0, lits[n]);
                } else {
                    s.background = Some(k::accent().alpha(lits[n]));
                }
                let ink = if glass && tray_own::is(i) { k::accent_ink().mix(ink(i), lits[n]) } else { ink(i) };
                k::inked(s, ink, if glass { 0.0 } else { lits[n] });
            });
            if at == Some(n) {
                // Its menu is there: the tooltip would cover it.
                e = k::states(e, !glass);
                e.tooltip = None;
            }
            tray_drag::grip(st, e, i, screen, true)
        };
        let e = e.halign(Align::Start).valign(Align::Start).with(|s| {
            along(s, to);
            *(if bar::upright() { &mut s.height } else { &mut s.width }) = Some(CELL * part);
            s.opacity *= part;
        });
        Some(if stays { e } else { e.untouched() })
    };
    let cells: Vec<_> = line.iter().enumerate().filter_map(cell).collect();
    let icons = tray_drag::hold(st, ui::overlay(cells)).halign(Align::Center).valign(Align::Center).with(|s| {
        let (w, h) = if bar::upright() { (CELL, len) } else { (len, CELL) };
        (s.width, s.height) = (Some(w), Some(h));
    });
    // Towards the popup, and back once it is open.
    let (out, back, margin) = match bar::window() {
        "bar_left" => (k::g::CARET_RIGHT, k::g::CARET_LEFT, Edges::trbl(4.0, 0.0, 2.0, 0.0)),
        "bar_right" => (k::g::CARET_LEFT, k::g::CARET_RIGHT, Edges::trbl(4.0, 0.0, 2.0, 0.0)),
        _ => (k::g::CARET_DOWN, k::g::CARET_UP, Edges::trbl(0.0, 2.0, 0.0, 4.0)),
    };
    let arrow = ui::row(vec![k::glyph(if open { back } else { out }, 14.0).expand(true)])
        .with(|s| {
            s.width = Some(24.0);
            s.height = Some(24.0);
            s.radius = Radius::all(12.0);
            if glass {
                bar::wet(s, 0.0, bar::opens("tray", marked));
            } else {
                s.background = Some(k::accent().mix(k::pane(), lit));
            }
            s.color = Some(bar::ink("tray", marked));
            s.margin = margin;
        })
        .halign(Align::Center)
        .valign(Align::Center)
        .key(bar::key("tray"));
    let arrow = k::states(arrow, marked && !glass)
        .tooltip(tr("Bandeja", "Tray"))
        .on_click(Msg::Notch(Act::Pop(Pop::Tray)))
        .on_right_click(Msg::Notch(Act::PopTray(pop_tray::Act::Edit)));
    Some(bar::line(vec![icons, arrow]).with(|s| {
        if bar::upright() {
            s.width = Some(bar::PILL);
            s.padding = Edges::vh(PAD, 0.0);
        } else {
            s.height = Some(bar::PILL);
            s.padding = Edges::vh(0.0, PAD);
        }
        s.radius = Radius::all(bar::PILL / 2.0);
        s.background = (!glass).then(k::bg);
    }).key(bar::key(PILL)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn items(apps: &[&str]) -> Vec<Value> {
        apps.iter().map(|a| json!({"service": format!(":1.{a}"), "path": "/x", "app": a, "status": "Active"})).collect()
    }
    fn kept(order: &str, hidden: &str) -> Kept {
        let list = |s: &str| s.split_whitespace().map(str::to_owned).collect();
        Kept { order: list(order), hidden: list(hidden) }
    }
    /// The apps in the bar and behind the arrow.
    fn apps(items: &[Value], kept: &Kept, room: usize) -> (String, String) {
        let (shown, rest) = arranged(items, kept, room);
        let names = |l: Vec<&Value>| l.into_iter().map(|i| vstr(i, "app")).collect::<Vec<_>>().join(" ");
        (names(shown), names(rest))
    }
    fn both(shown: &str, rest: &str) -> (String, String) {
        (shown.to_owned(), rest.to_owned())
    }

    #[test]
    fn the_order_of_the_user_goes_first() {
        let all = items(&["a", "b", "c", "d"]);
        assert_eq!(apps(&all, &kept("", ""), FULL), both("a b c d", ""));
        assert_eq!(apps(&all, &kept("c x a", ""), FULL), both("c a b d", ""), "a new one goes last");
        assert_eq!(apps(&all, &kept("c x a", "a d"), FULL), both("c b", "a d"));
        // Aylur's own bars have the arrow alone.
        assert_eq!(apps(&all, &kept("c", "a"), 0), both("", "c b d a"));
    }

    #[test]
    fn the_ones_put_in_the_bar_stay_in_it() {
        let all = items(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert_eq!(apps(&all, &kept("", ""), FULL), both("a b c d e f", "g h"));
        // One more by hand takes no place from the others, and a new one
        // doesn't come in by itself.
        assert_eq!(apps(&all, &kept("a b c h d e f", ""), FULL), both("a b c h d e f", "g"));
        // Unless they don't fit: the last ones go.
        assert_eq!(apps(&all, &kept("a b c h d e f", "b"), 4), both("a c h d", "e f g b"));
        let many: Vec<String> = (10..24).map(|n| n.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(arranged(&items(&many), &kept(&many.join(" "), ""), FULL).0.len(), FULL);
    }

    /// The bar's own (`tray_own`) are there besides the programs'.
    #[test]
    fn the_bars_own_take_no_place() {
        let own = |a: &str| json!({"service": "nosbar", "path": format!("/{a}"), "app": a, "status": "Active"});
        let with = |apps: &[&str]| [items(apps), vec![own("wifi"), own("bluetooth")]].concat();
        let all = with(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert_eq!(apps(&all, &kept("", ""), CELLS), both("a b c d e f wifi bluetooth", "g h"));
        assert_eq!(apps(&all, &kept("a wifi b c d e f g bluetooth", ""), CELLS), both("a wifi b c d e f g bluetooth", "h"));
        // A short bar lets go of the programs, and of ours last.
        assert_eq!(apps(&all, &kept("", ""), 4), both("a b wifi bluetooth", "c d e f g h"));
        assert_eq!(apps(&all, &kept("bluetooth wifi", ""), 1), both("bluetooth", "a b c d e f g h wifi"));
        assert_eq!(apps(&all, &kept("", ""), 0).0, "");
        // Hidden ones leave their room to nobody.
        assert_eq!(apps(&all, &kept("", "wifi"), CELLS), both("a b c d e f bluetooth", "g h wifi"));
        // A new program doesn't move them, unless the user put some after.
        let new = with(&["a", "b", "x"]);
        assert_eq!(apps(&new, &kept("b a wifi bluetooth", ""), CELLS).0, "b a x wifi bluetooth");
        assert_eq!(apps(&new, &kept("b wifi a bluetooth", ""), CELLS).0, "b wifi a x bluetooth");
        assert_eq!(apps(&new, &kept("wifi bluetooth a", ""), CELLS).0, "wifi bluetooth a b x");
        // As many as fit by hand are there with ours.
        let many: Vec<String> = (10..24).map(|n| n.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let all = [with(&many), vec![own("sound")]].concat();
        assert_eq!(arranged(&all, &kept(&many.join(" "), ""), CELLS).0.len(), CELLS);
    }

    #[test]
    fn one_goes_where_it_is_put() {
        let placed = |order: &str, app: &str, at: usize, others: &[&str]| {
            let mut k = kept(order, "");
            k.place(app, at, others);
            k.order.join(" ")
        };
        assert_eq!(placed("", "c", 0, &["a", "b", "d"]), "c a b d");
        assert_eq!(placed("", "c", 3, &["a", "b", "d"]), "a b d c");
        assert_eq!(placed("", "c", 9, &["a", "b"]), "a b c");
        // The ones that are not there follow the same one as before.
        assert_eq!(placed("x a y z b c", "c", 0, &["a", "b"]), "x c a y z b");
        // An app with two icons.
        assert_eq!(placed("", "a", 2, &["a", "b", "c"]), "b a c");
        assert_eq!(placed("", "c", 1, &["a", "a", "b"]), "a c b");
    }

    #[test]
    fn hiding_one_keeps_its_place() {
        let all = items(&["a", "b", "c"]);
        let mut k = kept("c a b", "");
        k.hide("a", true);
        assert_eq!(apps(&all, &k, FULL), both("c b", "a"));
        k.hide("a", true);
        assert_eq!(k.hidden, ["a"]);
        k.hide("a", false);
        assert_eq!(apps(&all, &k, FULL), both("c a b", ""));
    }
}
