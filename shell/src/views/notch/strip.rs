//! A few big icons in a line, each in its box, and one soft box with the ghost
//! in it that slides to the one you are on: the power menu and the tools. In a
//! row that box is longer, with the icon of the one you are on and its name; on
//! the side of a screen it is a column, and it only makes room for the ghost.

use super::super::{Msg, State};
use super::kit as k;
use super::pieces::{self, size};
use super::widgets::draw;
use super::{frame, Page};
use crate::ui::{self, Align, Color, Edges, Element, Fill, FontWeight, Radius, Style};

pub const CELL: f32 = size::MAIN;
/// Its icon, and the ghost beside it.
const ICON: f32 = size::TILE_ICON;
/// From one to the next.
pub const STEP: f32 = CELL + size::BETWEEN;
/// Between the ghost, the icon and the name, and at the ends of them all.
const AIR: f32 = size::AIR;
const ENDS: f32 = 18.0;
/// The same in a column, where there is no name.
const AIR_UP: f32 = size::BETWEEN;
const ENDS_UP: f32 = 8.5;

/// How the line of a page goes where it is open: a column across from a bar
/// that stands, a row anywhere else.
pub fn upright(st: &State, p: Page) -> bool {
    matches!(frame::spot(st, p), frame::Spot::Across(_))
}
/// What its cells take of the air over them: out of the top edge they go up to
/// the first row of the screen, where the pointer stops. A bit more than that
/// air, which is not as many pixels at every scale.
pub fn reach(st: &State, p: Page) -> f32 {
    if frame::spot(st, p) == frame::Spot::Top { size::AIR + size::LINE } else { 0.0 }
}

/// Where the `i`th one starts along the line, with nothing open before it.
pub fn at(i: usize) -> f32 {
    i as f32 * STEP
}

fn name(text: &str) -> Element<Msg> {
    k::label(text, size::NAME, FontWeight::Bold)
}

fn wide(text: &str) -> f32 {
    ui::width_of(&name(text), 8192.0, CELL)
}

/// The ghost, the icon and `text`, one after the other.
fn face(text: Option<&str>) -> f32 {
    2.0 * ICON + AIR + text.map_or(0.0, |t| AIR + wide(t))
}

/// What the box you are on has past its square: for the ghost and its name in a
/// row, where the longest of `names` sets it, so the line is as long whichever
/// it is; for the ghost in a column.
pub fn room<'a>(names: impl IntoIterator<Item = &'a str>, upright: bool) -> f32 {
    if upright {
        return 2.0 * (ICON + ENDS_UP) + AIR_UP - CELL;
    }
    names.into_iter().map(|t| face(Some(t))).fold(0.0, f32::max) + 2.0 * ENDS - CELL
}
/// The same where nothing has a name: the answers of a question.
pub fn bare(upright: bool) -> f32 {
    if upright { room([], true) } else { 42.0 }
}

/// What `n` of them take, one of them open.
pub fn size(n: usize, upright: bool, room: f32) -> (f32, f32) {
    let long = at(n) - size::BETWEEN + room;
    if upright { (CELL, long) } else { (long, CELL) }
}

/// Where the one that rests at `place` is with the box at `sel`: the ones
/// after the box make room for it.
pub fn spot(place: f32, sel: f32, room: f32) -> f32 {
    place + room * ((place - sel) / STEP).clamp(0.0, 1.0)
}

/// How much the box at `sel` is on the one that rests at `place`, 0..=1: how
/// open that one is.
pub fn open(place: f32, sel: f32) -> f32 {
    1.0 - ((place - sel).abs() / STEP).min(1.0)
}

/// One of a line, before what a click on it does.
pub struct Cell<'a> {
    pub icon: &'a str,
    /// None: an answer, whose icon says it.
    pub name: Option<&'a str>,
    /// The ink of the icon, and of the name.
    pub inks: (Color, Color),
    /// Where it starts now.
    pub at: f32,
    /// How open it is, 0..=1, and what the open one has past its square.
    pub open: f32,
    pub room: f32,
    /// How much of its box shows, and of all of it.
    pub boxed: f32,
    pub shown: f32,
    /// It says so under the pointer, which does not take the box to it (an
    /// answer).
    pub lights: bool,
    /// It can be used: one that can't has only the outline of its box.
    pub able: bool,
}

/// A cell in the line, with what `line` needs to know of it.
pub struct Item {
    at: f32,
    long: f32,
    boxed: f32,
    able: bool,
    /// How open it is, and where the ghost goes in it.
    open: f32,
    lead: f32,
    face: Element<Msg>,
}

impl Cell<'_> {
    /// `does`: its click, its key and its tooltip. `reach` px over it are its
    /// too (`reach`).
    pub fn item(self, upright: bool, reach: f32, does: impl FnOnce(Element<Msg>) -> Element<Msg>) -> Item {
        let Cell { icon, name: text, inks, at, open, room, boxed, shown, lights, able } = self;
        let text = text.filter(|_| !upright);
        let long = CELL + room * open;
        // In the middle of the whole box, however open it is now.
        let lead = if upright { ENDS_UP } else { (CELL + room - face(text)) / 2.0 };
        let past = lead + ICON + if upright { AIR_UP } else { AIR };
        let rest = (CELL - ICON) / 2.0;
        let start = rest + (past - rest) * open;
        let put = |e: Element<Msg>, along: f32| {
            if upright {
                e.halign(Align::Center).valign(Align::Start).with(|s| s.margin.top = along)
            } else {
                e.halign(Align::Start).valign(Align::Center).with(|s| s.margin.left = along)
            }
        };
        let glyph = ui::row(vec![k::glyph(icon, ICON).expand(true)]).with(|s| {
            (s.width, s.height) = (Some(ICON), Some(ICON));
            s.color = Some(inks.0);
        });
        let mut parts = vec![put(glyph, start)];
        if let Some(t) = text.filter(|_| open > 0.0) {
            parts.push(put(name(t), start + ICON + AIR).with(|s| {
                (s.width, s.opacity, s.color) = (Some(wide(t)), open, Some(inks.1));
            }));
        }
        let (w, h) = if upright { (CELL, long) } else { (long, CELL) };
        let face = ui::overlay(parts);
        // Cut only on its way: in a picture of its own the shade of a name doesn't know the box
        // that is under it.
        let face = if crate::theme::is_glass() && open >= 1.0 { face } else { face.clipped() };
        let mut face = face.with(|s| {
            (s.width, s.height) = (Some(w), Some(h));
            s.radius = Radius::all(if crate::theme::is_glass() { CELL / 2.0 } else { size::CELL_R });
        });
        if lights {
            face = face.hover(if crate::theme::is_glass() { k::film() } else { Style { background: Some(pieces::raised()), ..Style::new() } });
        }
        let face = does(ui::column(vec![face]).with(|s| {
            (s.width, s.height) = (Some(w), Some(h + reach));
            s.padding.top = reach;
            s.margin.top = -reach;
            s.opacity = shown;
        }));
        Item { at, long, boxed: boxed * shown, able, open: open * shown, lead, face }
    }
}

/// The soft box of where you are: where it starts, how long it is, its color
/// and the one of the ghost.
pub struct Mark {
    pub at: f32,
    pub long: f32,
    pub fill: Color,
    pub ghost: Color,
}

/// `items` where they go along the line: their boxes, the mark over them, and
/// over it what they say.
pub fn line(upright: bool, mark: Mark, items: Vec<Item>) -> Element<Msg> {
    let put = |at: f32, e: Element<Msg>| {
        e.halign(Align::Start).valign(Align::Start).with(|s| if upright { s.margin.top += at } else { s.margin.left += at })
    };
    let glass = crate::theme::is_glass();
    let boxed = |long: f32, fill: Fill| {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = if upright { (Some(CELL), Some(long)) } else { (Some(long), Some(CELL)) };
            s.radius = Radius::all(if glass { CELL / 2.0 } else { size::CELL_R });
            s.fill(fill);
        })
    };
    let mut parts: Vec<Element<Msg>> = Vec::new();
    for i in items.iter().filter(|i| i.boxed > 0.0) {
        parts.push(put(i.at, boxed(i.long, if glass { k::clear() } else { k::pane().into() }).with(|s| {
            // (On glass the veil of where one is, over the one of the button, asked for a dark blot
            // around its name.)
            s.opacity = if glass { i.boxed * (1.0 - i.open) } else { i.boxed };
            if !i.able {
                (s.background, s.made, s.border_width, s.border_color) = (None, Default::default(), 1.5, Some(k::common()));
            }
        })));
    }
    // From one to the next it goes as the box does: names are not as long.
    let open: f32 = items.iter().map(|i| i.open).sum();
    let lead = if open > 0.0 { items.iter().map(|i| i.open * i.lead).sum::<f32>() / open } else { ENDS };
    let fill = match glass {
        // As any other row you are on.
        true if mark.fill == k::common() => k::here(),
        true => Fill::drop(mark.fill, 1.0),
        false => mark.fill.into(),
    };
    parts.push(put(mark.at, boxed(mark.long, fill)));
    // The one of the sliders, as big as its box: the glyph has air around it.
    let ink = mark.ghost;
    let ghost = ui::canvas(draw::gen(("ghost", ink)), move |w, h| draw::alone(w, h, ink)).expand(false).with(|s| {
        (s.width, s.height) = (Some(ICON), Some(ICON));
        // (A mark of that ink: on glass it is the one that reads there.)
        (s.color, s.raw_color) = (Some(ink), true);
        let across = (CELL - ICON) / 2.0;
        s.margin = if upright { Edges { left: across, ..Edges::ZERO } } else { Edges { top: across, ..Edges::ZERO } };
    });
    parts.push(put(mark.at + lead, ghost));
    parts.extend(items.into_iter().map(|i| put(i.at, i.face)));
    ui::overlay(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ones after the one you are on move over for its box, which has room
    /// for the longest name, and none is over another.
    #[test]
    fn the_box_has_room_for_a_name() {
        let room = room(["Lock", "Shut down"], false);
        assert_eq!(CELL + room, wide("Shut down") + 2.0 * (ICON + AIR + ENDS));
        assert!(wide("Shut down") > wide("Lock"));
        assert_eq!(size(3, false, room), (3.0 * CELL + 2.0 * size::BETWEEN + room, CELL));
        // In a column only the ghost: 67 px, and no name.
        assert_eq!(super::room(["Lock"], true), super::room([], true));
        assert_eq!(size(3, true, super::room([], true)), (CELL, 3.0 * CELL + 2.0 * size::BETWEEN + 19.0));

        let sel = at(1);
        let spots: Vec<f32> = (0..3).map(|i| spot(at(i), sel, room)).collect();
        assert_eq!(spots, [at(0), at(1), at(2) + room]);
        assert_eq!((0..3).map(|i| open(at(i), sel)).collect::<Vec<_>>(), [0.0, 1.0, 0.0]);
    }

    fn cell(name: Option<&str>, open: f32, room: f32) -> Cell<'_> {
        let ink = Color::hex(0xffffff);
        Cell { icon: "", name, inks: (ink, ink), at: 0.0, open, room, boxed: 1.0, shown: 1.0, lights: false, able: true }
    }

    /// At any scale: its letters are as wide as they are drawn there, not as
    /// at 1x ("Lock" was "Lo…" at 4/3).
    #[test]
    fn no_name_is_cut_at_any_scale() {
        let names = [
            "Bloquear", "Lock", "Suspender", "Suspend", "Hibernar", "Hibernate", "Cerrar sesión", "Log out", "Reiniciar", "Restart",
            "Apagar", "Shut down", "Capturar", "Capture", "Grabar", "Record", "Color", "Texto", "Text", "Translate", "Traducir",
        ];
        for scale in ui::fit::SCALES {
            for name in names {
                // Alone it sets the room: nothing else gives it any.
                let open = || cell(Some(name), 1.0, room([name], false)).item(false, 0.0, |e| e).face;
                assert_eq!(ui::fit::worse(open, (400.0, CELL), scale), Vec::<String>::new(), "{name} at {scale}");
            }
        }
    }

    /// The ghost, the icon and the name are in the middle of the box, as one,
    /// and none touches another: in a row, in a column, and in an answer.
    #[test]
    fn what_a_box_says_is_in_its_middle() {
        let names = ["Lock", "Shut down"];
        for (name, upright, room) in [(Some("Lock"), false, room(names, false)), (Some("Shut down"), false, room(names, false)), (None, false, bare(false)), (Some("Lock"), true, bare(true))] {
            let item = cell(name, 1.0, room).item(upright, 0.0, |e| e);
            let long = CELL + room;
            assert_eq!(item.long, long);
            let end = item.lead + if upright { 2.0 * ICON + AIR_UP } else { face(name) };
            assert!((item.lead - (long - end)).abs() < 0.01 && item.lead >= ENDS_UP, "{name:?} {upright}: {} {end} {long}", item.lead);
        }
    }

    /// On glass the box of a button goes as the one of where you are comes: the two veils, one
    /// over the other, were so light that the name in them needed a dark blot. In ink it stays.
    #[test]
    fn on_glass_the_one_you_are_on_has_one_box() {
        use crate::theme::{scoped_palette, Palette};
        let boxes = || {
            let all = [1.0, 0.0].map(|open| cell(Some("Lock"), open, 40.0).item(false, 0.0, |e| e)).into();
            let e = line(false, Mark { at: 0.0, long: CELL + 40.0, fill: k::common(), ghost: k::accent_ink() }, all);
            let ui::Kind::Overlay { children, .. } = e.kind else { panic!("a line is an overlay") };
            [children[0].style.opacity, children[1].style.opacity]
        };
        scoped_palette(Some(Palette::Glass));
        assert_eq!(boxes(), [0.0, 1.0]);
        scoped_palette(Some(Palette::Nosbar));
        assert_eq!(boxes(), [1.0, 1.0]);
        scoped_palette(None);
    }

    /// Out of the top edge a cell is pressed from the first row of the screen,
    /// at any scale, and all of its box too.
    #[test]
    fn a_cell_goes_up_to_the_edge() {
        use super::super::{Act, NOTCH};
        use crate::settings::{self as cfg, Settings, Val};
        use crate::ui::{scale::Scale, tween, App, Screen};
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s);
        crate::theme::scoped(Some((crate::theme::Theme::Dark, crate::theme::ColorStyle::Nosbar)));
        let (w, h) = (1600.0, 1000.0);
        let mut app = crate::views::ShellApp::new();
        app.st.screen = Screen { width: 1600, height: 1000 };
        for (page, key) in [(Page::Power, "notch_power_suspend"), (Page::Tools, "tool-1")] {
            super::super::update(&mut app.st, Act::Toggle(page));
            app.st.open.insert(NOTCH);
            for scale in [1.0, 1.25, 1.6].into_iter().chain(ui::fit::SCALES) {
                let (x, y, wide, tall) = ui::scale::viewing(Scale::output(scale), || {
                    ui::locate(&tween::at_rest(|| App::view(&app, NOTCH, app.st.screen)), w, h, key).unwrap()
                });
                assert!(y <= 0.0 && y > -4.0 && wide >= CELL - 1.0 && x > 0.0, "{key} at {scale}: {:?}", (x, y, wide, tall));
                // Its box, from the air of the window down.
                assert!((size::AIR + CELL - (y + tall)).abs() < 1.0, "{key} at {scale}: {:?}", (x, y, wide, tall));
            }
            app.st.open.clear();
        }
        crate::theme::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// Half way from one to the next nothing is on top of anything else, and
    /// the pointer that went onto the next is still on it when it gets there.
    #[test]
    fn nothing_jumps_from_under_the_pointer() {
        let room = 80.0;
        let pointer = spot(at(2), at(1), room) + CELL / 2.0;
        for step in 0..=10 {
            let sel = at(1) + STEP * step as f32 / 10.0;
            let from = |i: usize| spot(at(i), sel, room);
            let long = |i: usize| CELL + room * open(at(i), sel);
            for i in 0..3 {
                assert!(from(i) + long(i) <= from(i + 1) + 0.01, "{i} at {sel}");
            }
            assert!((from(2)..=from(2) + long(2)).contains(&pointer), "{sel}");
        }
    }

    /// All that comes out of an edge by itself, as on a screen at 1.25 beside
    /// each bar: the strips, their question, the osd with both faces.
    /// `SHOTS=dir scripts/dev/cargo-prueba test --lib strips_shots -- --ignored --test-threads 1`.
    #[test]
    #[ignore = "changes the global theme; writes pictures"]
    fn strips_shots() {
        use super::super::{Act, NOTCH, NOTE, OSD};
        use crate::settings::{self as cfg, Settings, Val};
        use crate::theme::{self, Theme};
        use crate::ui::{scale::Scale, tween, App, KeyPress, Screen};
        use crate::views::{BarPos, ShellApp};
        use serde_json::json;
        let Some(dir) = std::env::var_os("SHOTS") else { return };
        let dir = std::path::Path::new(&dir);
        let (screen, scale) = (Screen { width: 1280, height: 800 }, Scale::output(1.25));
        ui::transition::set_motion(ui::transition::Motion::Off);
        for (theme, t) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            theme::set(theme);
            for (pos, face) in [("left", "fill"), ("top", "fill"), ("left", "line"), ("top", "line")] {
                let mut s = Settings::builtin();
                for (k, v) in [("notch.enabled", "on"), ("bar.position", pos), ("notch.slider", face), ("general.language", "es")] {
                    s.set(k, Val::Str(v.into())).unwrap();
                }
                s.set("power.confirm", Val::Bool(true)).unwrap();
                cfg::install(s);
                let mut app = ShellApp::new();
                (app.st.pos, app.bar_open, app.st.screen) = (BarPos::parse(pos).unwrap(), true, screen);
                app.st.topics.insert("leave", json!({"suspend": true, "hibernate": true}));
                app.st.topics.insert("tools", json!({"text": false}));
                app.st.open.insert(NOTCH);
                let save = |app: &ShellApp, window: &str, what: &str| {
                    tween::forget("notch");
                    let el = ui::scale::viewing(scale, || App::view(app, window, screen));
                    let wall = ui::spacer().with(|s| s.background = Some(Color::hex(if t == "dark" { 0x7d0a22 } else { 0xb9c4d6 })));
                    ui::render_to_png_scaled(ui::overlay(vec![wall, el]), screen.width, screen.height, scale, None, &dir.join(format!("{what}-{pos}-{face}-{t}.png"))).unwrap();
                };
                if face == "fill" {
                    for (page, what) in [(Page::Power, "power"), (Page::Tools, "tools")] {
                        app.st.notch.page = Some(page);
                        save(&app, NOTCH, what);
                        for _ in 0..4 {
                            let _ = page.key(&mut app.st, &KeyPress::Right);
                        }
                        save(&app, NOTCH, &format!("{what}-4"));
                    }
                    app.st.notch.page = Some(Page::Power);
                    let _ = app.update(Msg::Notch(Act::Power(super::super::power::Act::Pick(super::super::power::What::Poweroff))));
                    save(&app, NOTCH, "ask");
                    let _ = Page::Power.key(&mut app.st, &KeyPress::Right);
                    save(&app, NOTCH, "ask-yes");
                }
                app.st.open.remove(NOTCH);
                app.st.notch.page = None;
                for (what, topic, v) in [
                    ("osd", "osd", json!({"kind": "volume", "level": if pos == "top" { 79 } else { 84 }})),
                    ("osd-low", "osd", json!({"kind": "volume", "level": 6})),
                    ("osd-mute", "osd", json!({"kind": "volume", "level": 40, "muted": true})),
                    ("osd-loud", "osd", json!({"kind": "volume", "level": 130})),
                    ("osd-named", "osd", json!({"kind": "brightness", "level": 55, "label": "Pantalla"})),
                    ("osd-word", "osd", json!({"kind": "other", "icon": "airplane-mode-symbolic", "label": "Modo avión activado"})),
                    ("osd-profile", "osd", json!({"kind": "profile"})),
                    ("osd-caps", "lock_osd", json!({"caps": true})),
                ] {
                    app.st.topics.insert("rog", json!({"available": true, "profile": 0}));
                    app.on_topic(topic, &v);
                    save(&app, if pos == "top" { NOTE } else { OSD }, what);
                }
            }
        }
        theme::set(Theme::Dark);
        cfg::install(Settings::builtin());
    }
}
