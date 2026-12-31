//! The bar on a side: the top one standing up, with the pills of `bar.rs`
//! one under another and the closed notch hanging from the screen's edge.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::super::{left_dock, BarPos, Msg, State};
use super::bar::{self, slot, Media, BUTTON, CLOSED, GAP, MARK, ROUND};
use super::frame::JOINT;
use super::kit::{self as k, g};
use super::{contour, frame, instead, pop, Act as Notch, Place, Pop};
use crate::settings as cfg;
use crate::ui::shape::{Drawn, Look, Outline, Px};
use crate::ui::{self, tween, Align, Edges, Element, Font, FontWeight, Kind, Radius, Screen, Shadow, Side, Style};

/// Between the parts of the notch, and with its ends.
const APART: f32 = 6.0;
/// The cover in the ring of its progress, and the day when nothing plays.
pub(super) const DISC: f32 = ROUND + 6.0;
const LINE: f32 = 2.0;
const PLAYER: f32 = DISC + 2.0 * APART + LINE + ROUND;
const BUTTONS: f32 = 3.0 * BUTTON + APART;
/// What is left at both ends.
const ENDS: f32 = 2.0 * APART + 4.0;
/// The shortest notch: what plays and the bell.
pub const LEAST: f32 = PLAYER + ENDS;
/// Room around the notch in its picture, for its joints and the shadow, and
/// for the joint of the side of the bar that ends there (`bar::AROUND`).
pub(super) const AROUND: f32 = 2.0 * JOINT + GAP;
/// The widest word of the clock.
pub(super) const WORD: f32 = bar::PILL - 4.0;
const LEAST_TEXT: f32 = 7.0;

fn at_left() -> bool {
    bar::window() == "bar_left"
}
/// The side of the screen's edge.
pub(super) fn edge() -> Align {
    if at_left() { Align::Start } else { Align::End }
}

/// The `bar_left` or `bar_right` window.
pub fn view(st: &State, window: &'static str, screen: Screen) -> Element<Msg> {
    bar::standing(window, || draw(st, screen, true))
}

/// Where a piece rests in that window (x, y, width, height).
pub fn piece_box(st: &State, window: &'static str, screen: Screen, name: &str) -> Option<(f32, f32, f32, f32)> {
    let place = || ui::locate(&draw(st, screen, false), left_dock(), screen.height as f32, &bar::key(name));
    bar::standing(window, || tween::at_rest(place))
}

/// As the top one (`bar::laid`). In the middle of the monitor whatever they
/// have (`notch.place`), the notch still keeps off a long island.
fn draw(st: &State, screen: Screen, moving: bool) -> Element<Msg> {
    bar::point(st);
    contour::point(st, screen);
    let sides = bar::sides(st, screen);
    let notch = closed(st, sides.notch);
    let hangs = moving.then(|| frame::hangs(st, screen));
    bar::laid(sides, notch, hangs, [f32::INFINITY; 2], screen.height as f32).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(k::BODY);
        s.color = Some(k::text());
    })
}

// ---------------------------------------------------------------- pieces

/// The time, a word under another, smaller if it is wider than the bar.
/// `short`: the time alone, whatever the format says.
pub(super) fn time(text: &str, short: bool) -> Element<Msg> {
    let now = short.then(|| {
        let format = if cfg::with(|s| s.clock_shows_12h(false)) { "%I:%M %p" } else { cfg::DEFAULT_CLOCK };
        cfg::format_clock(format, &chrono::Local::now())
    });
    let text = now.flatten().unwrap_or_else(|| text.to_owned());
    let word = |w: String| {
        let size = if w.chars().all(|c| c.is_ascii_digit()) { 16.0 } else { 11.0 };
        let e = k::label(w, size, FontWeight::Bold).halign(Align::Center);
        let wide = ui::size_of(&e, 8192.0, 100.0).0;
        if wide > WORD { e.with(|s| s.font_size = Some((size * WORD / wide).max(LEAST_TEXT))) } else { e }
    };
    ui::column(cfg::clock_lines(&text).concat().into_iter().map(word).collect())
}

// ---------------------------------------------------------------- the notch

/// Without room for the buttons, the cover is the one that pauses.
fn small(room: f32) -> bool {
    room.floor() < LEAST + BUTTONS
}
/// How much of them is out.
fn open(st: &State, room: f32) -> f32 {
    tween::value(&slot("buttons"), f32::from(u8::from(bar::media(st).is_some() && !small(room))), k::MS)
}
/// How long the closed notch is.
pub(super) fn length(st: &State, room: f32) -> f32 {
    let media = bar::media(st);
    let t = tween::value(&slot("media"), f32::from(u8::from(media.is_some())), k::MS);
    let t = if media.or_else(|| bar::last(st)).is_some() { t } else { 0.0 };
    let tall = if cfg::with(|s| s.launcher_photo(true)) { DISC } else { ROUND };
    LEAST - DISC + tall + (DISC - tall) * t + BUTTONS * open(st, room).min(t)
}

/// The closed notch, no longer than `room`: the cover in the ring of how far
/// the track is, its buttons and the bell. Without music, who is there; the
/// day it is if the launcher already says who.
fn closed(st: &State, room: f32) -> Element<Msg> {
    let len = length(st, room);
    let media = bar::media(st);
    let t = tween::value(&slot("media"), f32::from(u8::from(media.is_some())), k::MS);
    // What it had, on its way out.
    let shown = media.or_else(|| bar::last(st)).filter(|_| t > 0.0);
    let t = if shown.is_some() { t } else { 0.0 };
    let small = small(room);
    let b = open(st, room).min(t);
    // The day is gone before the cover comes; a face turns into it.
    let (at_rest, tall, left) =
        if cfg::with(|s| s.launcher_photo(true)) { (today(), DISC, (1.0 - 3.0 * t).max(0.0)) } else { (bar::avatar(), ROUND, 1.0 - t) };
    let tall = tall + (DISC - tall) * t;

    let mut faces = Vec::new();
    if left > 0.0 {
        faces.push(at_rest.with(|s| s.opacity = left));
    }
    if let Some(m) = &shown {
        faces.push(disc(st, m, small).with(|s| s.opacity = t * t));
    }
    let mut parts = vec![ui::overlay(faces).with(|s| s.height = Some(tall))];
    if let Some(m) = shown.as_ref().filter(|_| b > 0.0) {
        parts.push(buttons(m, b));
    }
    parts.push(bar::sep().with(|s| {
        s.height = Some(LINE);
        s.margin = Edges::vh(APART, 0.0);
    }));
    parts.push(bar::bell(st).halign(Align::Center));

    let out = bar::output();
    let mut notch = ui::column(vec![ui::column(parts).valign(Align::Center).expand(true)])
        .halign(edge())
        .with(|s| {
            s.width = Some(CLOSED.1);
            s.height = Some(len);
            s.margin = Edges::vh(AROUND, 0.0);
        })
        .on_click(Msg::Notch(Notch::Dash))
        .on_right_click(bar::settings())
        .on_hover(move |h| Msg::Notch(Notch::Bar(bar::Act::Over(out.clone(), h))))
        .on_scroll(|d| Msg::Notch(Notch::Bar(bar::Act::Wheel(d))))
        .key(bar::key("notch"));
    if let Some(m) = &media {
        let parts = [k::vstr(m.player, "title"), k::vstr(m.player, "artist")];
        notch = notch.tooltip(parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" — "));
    }
    ui::overlay(vec![shape(), notch]).with(|s| s.height = Some(len + 2.0 * AROUND))
}
/// The closed notch without its box: something bigger is there (`bar::laid`).
pub(super) fn bare(notch: &mut Element<Msg>) {
    if let Kind::Overlay { children } = &mut notch.kind {
        children[0].visible = false;
    }
}

/// The day it is, as the notch of the top bar says it.
fn today() -> Element<Msg> {
    let number = cfg::format_clock("%-d", &chrono::Local::now()).unwrap_or_default();
    day(&bar::today_words().0, number)
}
/// The name of a day, short, over its number, in the sizes of `time`.
pub(super) fn day(name: &str, number: String) -> Element<Msg> {
    let name: String = name.chars().take(3).collect();
    // As far from the end of the notch as from its line.
    let name = k::label(name, 11.0, FontWeight::Medium).halign(Align::Center).with(|s| {
        // On glass so small a word is by the light of the rim: it is told by its weight.
        s.color = Some(if crate::theme::is_glass() { k::text() } else { k::text2() });
        s.margin.top = -1.0;
    });
    let number = k::label(number, 16.0, FontWeight::Bold).halign(Align::Center).with(|s| s.margin.top = -2.0);
    ui::column(vec![name, number]).valign(Align::Center)
}

/// The cover inside its progress; with the pointer on it, the pause button
/// if there is no other (`button`).
fn disc(st: &State, m: &Media, button: bool) -> Element<Msg> {
    const INSIDE: f32 = DISC - 6.0;
    let round = |s: &mut Style| {
        s.width = Some(INSIDE);
        s.height = Some(INSIDE);
        s.radius = Radius::all(INSIDE / 2.0);
    };
    let mut cover = bar::cover(st, m);
    each(&mut cover, &|e| e.style.radius = Radius::all(INSIDE / 2.0));
    let over = if button { tween::value(&slot("over"), f32::from(u8::from(m.controls)), k::MS) } else { 0.0 };
    let mut inside = vec![cover.with(|s| s.opacity *= 1.0 - over)];
    if over > 0.0 {
        let icon = m.mark(14.0).expand(true);
        let pause = ui::row(vec![icon]).halign(Align::Center).valign(Align::Center).with(round).with(|s| s.opacity = over);
        inside.push(pause.hover(Style { background: Some(k::common()), ..Style::new() }).on_click(m.run("play-pause")));
    }
    let ring = ui::ring(bar::played(st, m), 2.0, k::common(), k::accent(), Some(ui::overlay(inside)));
    bar::reach(ring.halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(DISC);
        s.height = Some(DISC);
    }))
}
/// `f` on `e` and on the layers it is made of.
fn each(e: &mut Element<Msg>, f: &impl Fn(&mut Element<Msg>)) {
    if let Kind::Overlay { children } = &mut e.kind {
        children.iter_mut().for_each(|c| each(c, f));
    } else {
        f(e);
    }
}

/// Previous, pause and next, as open as `t`.
fn buttons(m: &Media, t: f32) -> Element<Msg> {
    let button = |icon: Element<Msg>, what: &str, can: bool| {
        let e = k::bare(icon, BUTTON, m.run(what)).halign(Align::Center);
        e.hover(Style { background: Some(k::common()), ..Style::new() }).with(|s| {
            s.height = Some(BUTTON * t);
            s.radius = Radius::all(10.0);
            s.opacity = t * t * if can { 1.0 } else { 0.35 };
        })
    };
    ui::column(vec![
        button(k::glyph(g::PREV, MARK), "prev", k::vbool(m.player, "canPrev")),
        button(m.mark(MARK), "play-pause", true),
        button(k::glyph(g::NEXT, MARK), "next", k::vbool(m.player, "canNext")),
    ])
    .with(|s| s.margin.top = APART * t)
}

/// What opens beside this bar is one with it: it has islands and a notch, and
/// is black along what hangs from it (`frame::hangs`).
pub fn joins(st: &State) -> bool {
    crate::theme::nosbar() && matches!(st.pos, BarPos::Left | BarPos::Right)
}

/// The notch's shape: `frame::hanging`, from the side.
fn shape() -> Element<Msg> {
    let edge = if at_left() { Side::Left } else { Side::Right };
    if crate::theme::is_glass() {
        // Its glass is where it is on the screen, which a picture does not know.
        return bar::black_box(ui::row(vec![]), edge).halign(self::edge()).with(|s| s.margin = Edges::vh(AROUND, 0.0));
    }
    let mut style = Style { shadows: contour::of_bar(), ..Style::new() };
    style.fill(k::surface());
    let look = Look::of(&style).expect("it has a background");
    let look = look.swapped();
    let mut h = DefaultHasher::new();
    (at_left(), format!("{look:?}")).hash(&mut h);
    let dock = left_dock();
    ui::canvas(h.finish(), move |w, h| {
        let mut out = tiny_skia::Pixmap::new(w, h)?;
        let by = w as f32 / dock;
        let look = Look {
            ring: (look.ring.0 * by, look.ring.1),
            shadow: look.shadow.map(|s| Shadow { y: s.y * by, blur: s.blur * by, spread: s.spread * by, ..s }),
            ..look
        };
        let far = CLOSED.1 * by;
        let (x0, x1) = if edge == Side::Left { (0.0, far) } else { (w as f32 - far, w as f32) };
        let outline = Outline { x0, y0: AROUND * by, x1, y1: h as f32 - AROUND * by, r: CLOSED.1 / 2.0 * by, joint: JOINT * by, edge, shelf: [0.0; 2] };
        let (w, h) = (w as i32, h as i32);
        let pixels = out.pixels_mut();
        Drawn { outline, look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Default::default() }.paint(Px { x0: 0, y0: 0, x1: w, y1: h }, |y, x0, row| {
            for (to, px) in pixels[(y * w + x0) as usize..].iter_mut().zip(row) {
                let [r, g, b, a] = px.to_le_bytes();
                if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a) {
                    *to = c;
                }
            }
        });
        Some(out)
    })
}

// ---------------------------------------------------------------- the other styles

/// The key of a piece in the side bars of the other styles: with the notch,
/// the one its menus look for (`bar::item_box`); `was` without it.
pub fn named(name: &str, was: &str) -> String {
    if super::on() { format!("side/{name}") } else { was.to_owned() }
}
/// The same for a piece without a key of its own.
pub fn name(e: Element<Msg>, name: &str) -> Element<Msg> {
    if super::on() { e.key(format!("side/{name}")) } else { e }
}

/// What `Msg::Toggle(window)` opens is on screen, from the bar being drawn.
pub fn shows(st: &State, window: &str) -> bool {
    match instead(window).filter(|_| super::on()) {
        Some(at @ (Place::Page(_) | Place::Detail(_))) => at.shows(st) && bar::here(&st.notch.page_out),
        Some(at) => at.shows(st) && bar::here(&st.notch.pop_out),
        None => st.open.contains(window),
    }
}
pub fn shows_pop(st: &State, p: Pop) -> bool {
    pop(st) == Some(p) && bar::here(&st.notch.pop_out)
}
/// What opens `p` with the notch, or else `was`.
pub fn opens(p: Pop, was: Msg) -> Msg {
    if super::on() { Msg::Notch(Notch::Pop(p)) } else { was }
}
