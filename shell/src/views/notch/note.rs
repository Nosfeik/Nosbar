//! Notifications and the osd coming out of the notch.
//!
//! The window starts as the closed notch and grows into a column of cards,
//! each the notice of the dashboard's list (`pieces::notice`) with its actions
//! under it. Every one opens and closes by itself (a tween of its height), so
//! the notch follows their sum: one that comes, changes or goes moves nothing
//! at once. With a page open they wait under it in a box of their own.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;

use super::super::pildora::kit::run;
use super::super::pildora::osd::{glyph as osd_glyph, named_glyph, PROFILES};
use super::super::{osd, Msg, State};
use super::kit::{self as k, g, items, vbool, vstr};
use super::pieces::{self, size, Is, Level, Notice, Over, Track};
use super::{bar, data, frame, live, osd_side, page, Page, NOTE};
use crate::services::notify_policy::NOTCH_STACK;
use crate::settings::tr;
use crate::theme;
use crate::ui::transition::{lerp, scaled_ms};
use crate::ui::tween::Spring;
use crate::ui::{self, tween, Align, Color, Edges, Element, Ellipsize, FontWeight, Radius, Screen, Side};

/// Outer width with a notification, and with only the osd.
const WIDTH: f32 = 440.0;
const OSD_WIDTH: f32 = 337.0;
/// From the edge of a card to what it says.
const PAD: f32 = size::BETWEEN;
/// How long the osd stays after the last key.
const OSD_MS: u64 = 1500;
/// The empty notch fades out over the closed one.
const FADE_MS: u32 = 120;

const T_OSD: &str = "notch/note/osd";
const T_GONE: &str = "notch/note/gone";
const T_FADE: &str = "notch/note/fade";

#[derive(Default)]
pub struct Model {
    cards: Vec<Card>,
    osd: Option<Osd>,
    /// Popups that wait for their turn, and the last number shown.
    queued: usize,
    behind: usize,
    /// Nothing left: the shape of the closed notch fades out.
    fading: bool,
    /// The card the pointer is on.
    over: Option<i64>,
    pub list: super::widgets_notes::Model,
}

struct Card {
    note: Value,
    leaving: bool,
    /// It came out of a closed notch: a drop that falls, on glass. One that comes
    /// while there is another makes the drop longer.
    falls: bool,
    /// It came while another one was going.
    follows: bool,
}

struct Osd {
    /// Caps Lock and not the topic `osd`.
    lock: bool,
    leaving: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    List(super::widgets_notes::Act),
    /// The pointer comes over a card, or leaves it.
    Over(i64, bool),
}

impl Model {
    fn empty(&self) -> bool {
        self.cards.iter().all(|c| c.leaving) && self.osd.as_ref().is_none_or(|o| o.leaving)
    }
}

/// There is something to show now.
pub fn shown(st: &State) -> bool {
    let m = &st.notch.note;
    !m.cards.is_empty() || m.osd.is_some() || m.fading
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::List(a) => super::widgets_notes::update(st, a),
        Act::Over(id, on) => {
            let m = &mut st.notch.note;
            // Into the next one before out of the last.
            if on || m.over == Some(id) {
                m.over = on.then_some(id);
            }
            Vec::new()
        }
    }
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    match name {
        "notifications" => {
            let mut out = super::widgets_notes::changed(st);
            out.extend(popups(st));
            out
        }
        "osd" if vstr(data(st, "osd"), "kind") == "none" => {
            let mut out = hide_osd(st);
            out.extend(osd_side::hide(st));
            out
        }
        "osd" | "lock_osd" if frame::across(st).is_some() => osd_side::show(st, name == "lock_osd"),
        "osd" => show_osd(st, false),
        "lock_osd" => show_osd(st, true),
        _ => Vec::new(),
    }
}

/// The page that opens shows the list: its popups are seen.
pub fn opened(st: &mut State, p: Page) -> Vec<Msg> {
    if p != Page::Widgets {
        return Vec::new();
    }
    let mut out = vec![run(&["notify", "seen"])];
    out.extend(listed(st).map(|id| run(&["notify", "dismiss", &id.to_string()])));
    out
}

/// Popups that are in the list too (a transient one is not).
fn listed(st: &State) -> impl Iterator<Item = i64> + '_ {
    items(&data(st, "notifications")["popups"]).iter().filter(|n| !vbool(n, "transient")).map(id)
}

fn popups(st: &mut State) -> Vec<Msg> {
    if page(st) == Some(Page::Widgets) {
        let seen: Vec<Msg> = listed(st).map(|id| run(&["notify", "dismiss", &id.to_string()])).collect();
        if !seen.is_empty() {
            return seen;
        }
    }
    let all = items(&data(st, "notifications")["popups"]);
    let want: Vec<Value> = all.iter().take(NOTCH_STACK).cloned().collect();
    let queued = all.len() - want.len();
    let first = !shown(st);
    let m = &mut st.notch.note;
    m.queued = queued;
    if queued > 0 {
        m.behind = queued;
    }
    let mut left = false;
    for c in m.cards.iter_mut().filter(|c| !c.leaving) {
        if !want.iter().any(|n| id(n) == id(&c.note)) {
            c.leaving = true;
            left = true;
        }
    }
    for n in want {
        let follows = m.cards.iter().any(|c| c.leaving) || m.osd.as_ref().is_some_and(|o| o.leaving);
        match m.cards.iter_mut().find(|c| id(&c.note) == id(&n)) {
            Some(c) => (c.note, c.leaving) = (n, false),
            None => {
                sets_off(&open_key(&id(&n).to_string()), 0.0, 1.0);
                shines();
                m.cards.push(Card { note: n, leaving: false, falls: first, follows });
            }
        }
    }
    settle(st, first, left)
}

fn show_osd(st: &mut State, lock: bool) -> Vec<Msg> {
    let first = !shown(st);
    let m = &mut st.notch.note;
    if m.osd.is_none() {
        sets_off(&open_key("osd"), 0.0, 1.0);
    }
    if m.osd.as_ref().is_none_or(|o| o.lock != lock) {
        // Not from the level of something else.
        tween::forget(OSD);
    }
    m.osd = Some(Osd { lock, leaving: false });
    let mut out = settle(st, first, false);
    out.push(Msg::Arm(T_OSD, OSD_MS));
    out
}

fn hide_osd(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.note;
    match m.osd.as_mut().filter(|o| !o.leaving) {
        Some(o) => o.leaving = true,
        None => return Vec::new(),
    }
    let mut out = settle(st, false, true);
    out.push(Msg::Disarm(T_OSD));
    out
}

/// After a change: `first` out of a closed notch, `left` something leaves.
fn settle(st: &mut State, first: bool, left: bool) -> Vec<Msg> {
    let rest = closed(st);
    let m = &mut st.notch.note;
    let mut out = Vec::new();
    if m.fading && !m.empty() {
        m.fading = false;
        out.push(Msg::Disarm(T_FADE));
        tween::forget(FADE);
    }
    if first {
        tween::forget(NOTE);
        tween::value(QUEUED_KEY, 0.0, 0);
        sets_off(WIDTH_KEY, rest.0, target_width(m, rest.0));
        for part in m.cards.iter().map(|c| id(&c.note).to_string()).chain(m.osd.iter().map(|_| "osd".to_owned())) {
            sets_off(&open_key(&part), 0.0, 1.0);
        }
        if !m.cards.is_empty() {
            shines();
        }
    }
    if left {
        out.push(Msg::Arm(T_GONE, u64::from(scaled_ms(if theme::is_glass() { GONE_MS } else { k::MS })) + 30));
    }
    out
}

// ---------------------------------------------------------------- a drop

/// How it moves on glass, where the notch is a drop: one that comes falls out of it
/// and swings once, wider a moment after; another one, or the osd, only makes it longer.
/// It is lit as it comes. When it goes what it says goes first (and it sets off in the last of
/// that, that nobody sees: after it there was a stop of two or three frames).
const FALLS: Spring = Spring { period: 0.46, damping: 0.66, after: 0 };
const WIDENS: Spring = Spring { period: 0.42, damping: 0.84, after: 50 };
const LONGER: Spring = Spring { period: 0.38, damping: 0.80, after: 0 };
const SWELLS: Spring = Spring { period: 0.30, damping: 0.85, after: 0 };
const GOES: Spring = Spring { period: 0.32, damping: 0.95, after: SAID_MS - 10 };
/// A quarter of a pixel of a card.
const NEAR: f32 = 0.002;
/// What it says is gone in this, and all of it in `GONE_MS`: it is within a pixel of the
/// closed notch, which says again what it said.
const SAID_MS: u32 = 80;
const GONE_MS: u32 = 370;
/// The light it comes with goes in this, fast at first.
const SHINE_MS: u32 = 1100;

/// `key` goes from there to `to`.
fn sets_off(key: &str, from: f32, to: f32) {
    if theme::is_glass() {
        // A spring sets off from what is there when it is asked for.
        tween::value(key, from, 0);
    } else {
        tween::glide(key, from, to, k::MS);
    }
}
fn goes(key: &str, to: f32, how: Spring, near: f32) -> f32 {
    if theme::is_glass() { tween::spring(key, to, how, near) } else { tween::value(key, to, k::MS) }
}
fn shines() {
    if theme::is_glass() {
        tween::glide(SHINE_KEY, 1.0, 0.0, SHINE_MS);
    }
}
/// How much of what a part says shows, when that much of it is `open` and `short` px of its
/// width are not there yet: on glass it comes when its place is there, or the sides of the
/// drop would cut it.
fn said(part: &str, open: f32, short: f32, leaving: bool) -> f32 {
    if !theme::is_glass() {
        return open;
    }
    let there = tween::value(&format!("{NOTE}/{part}/said"), f32::from(!leaving), SAID_MS);
    let t = ((open - 0.70) / 0.28).min((22.0 - short) / 18.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t) * there
}

/// The drop with the light it has now in its rim: more of it as it comes, and red as long as
/// something critical is there.
fn lit_up(m: &Model, shape: Element<Msg>, seen: f32) -> Element<Msg> {
    // The glide's time, and as light goes: by the same share each moment.
    let left = tween::value(SHINE_KEY, 0.0, SHINE_MS).clamp(0.0, 1.0).cbrt();
    let shine = ((-3.0 * (1.0 - left)).exp() - 0.05).max(0.0) / 0.95;
    let alarm = m.cards.iter().any(|c| !c.leaving && critical(&c.note));
    // It goes with what it says.
    let red = tween::value(ALARM_KEY, f32::from(alarm), SAID_MS);
    let more = seen * (1.3 * shine + 0.6 * red);
    shape.with(|s| s.lit = (more > 0.0).then(|| ui::Glow { more, color: (red > 0.0).then(k::alarm) }))
}

pub fn timer(st: &mut State, what: &'static str) -> Vec<Msg> {
    match what {
        T_OSD => hide_osd(st),
        T_GONE => {
            let under = page(st).is_some();
            let m = &mut st.notch.note;
            // A value nobody looks at any more would keep the frames coming.
            for c in m.cards.extract_if(.., |c| c.leaving) {
                tween::forget(&format!("{NOTE}/{}", id(&c.note)));
            }
            if m.osd.take_if(|o| o.leaving).is_some() {
                tween::forget(&format!("{NOTE}/osd"));
                tween::forget(OSD);
            }
            if !(m.cards.is_empty() && m.osd.is_none()) {
                return Vec::new();
            }
            if under {
                tween::forget(NOTE);
                return Vec::new();
            }
            m.fading = true;
            tween::glide(FADE_KEY, 1.0, 0.0, FADE_MS);
            vec![Msg::Arm(T_FADE, u64::from(scaled_ms(FADE_MS)) + 20)]
        }
        T_FADE => {
            st.notch.note.fading = false;
            tween::forget(NOTE);
            Vec::new()
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- the box

/// Glides (`ui::tween`): `<window>/<part>/<what>`, so a part is forgotten
/// alone.
const WIDTH_KEY: &str = "notch_note/width";
const QUEUED_KEY: &str = "notch_note/queued";
const TOP_KEY: &str = "notch_note/top";
const AT_KEY: &str = "notch_note/at";
const FADE: &str = "notch_note/fade";
const FADE_KEY: &str = "notch_note/fade/opacity";
const OSD: &str = "notch_note/level";
const LEVEL_KEY: &str = "notch_note/level/now";
const SHINE_KEY: &str = "notch_note/shine";
const ALARM_KEY: &str = "notch_note/alarm";
fn open_key(part: &str) -> String {
    format!("{NOTE}/{part}/open")
}

/// The closed notch it comes out of. Beside the side bar there may be none:
/// then it is the edge of the screen.
fn closed(st: &State) -> (f32, f32) {
    if super::aside() { live::size(st) } else { bar::CLOSED }
}

fn target_width(m: &Model, closed: f32) -> f32 {
    if m.cards.iter().any(|c| !c.leaving) {
        WIDTH
    } else if m.osd.as_ref().is_some_and(|o| !o.leaving) {
        OSD_WIDTH
    } else {
        closed
    }
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let m = &st.notch.note;
    // (Open on another monitor, it is not in the way.)
    let on_top = |p: &Page| frame::spot(st, *p) == frame::Spot::Top;
    let page = page(st).filter(|p| on_top(p) && bar::here(&st.notch.page_out));
    let under = page.map(|p| frame::ends(st, screen, p));
    let rest = closed(st);
    let glass = theme::is_glass();
    let glided = goes(WIDTH_KEY, target_width(m, rest.0), if m.empty() { GOES } else { WIDENS }, 0.25);
    let fade = if m.fading { tween::value(FADE_KEY, 0.0, FADE_MS) } else { 1.0 };
    let width = match under {
        Some(_) if m.cards.is_empty() => OSD_WIDTH,
        Some(_) => WIDTH,
        // One that comes while the last one goes has its speed: it is never narrower than
        // the closed notch it covers.
        // By whole pixels at each side, or the card in the middle of it trembles as it settles:
        // where it starts and where the card is in it are rounded each on its own.
        None if glass => {
            let to = target_width(m, rest.0);
            (to + 2.0 * ui::scale::whole((glided.max(rest.0) - to) / 2.0)).max(rest.0)
        }
        None => glided,
    };
    let air = pieces::around(Some(Side::Top));
    let inner = width - air.left - air.right;
    // A card keeps its size while the notch grows around it.
    let full = WIDTH - air.left - air.right;

    let mut parts = Vec::new();
    if let Some(o) = &m.osd {
        let open = goes(&open_key("osd"), f32::from(!o.leaving), if o.leaving { GOES } else { SWELLS }, NEAR);
        parts.push((open, said("osd", open, 0.0, o.leaving), size::MAIN, osd_row(st, o.lock, inner), inner, "osd".to_owned(), (o.leaving, false)));
    }
    for c in &m.cards {
        let part = id(&c.note).to_string();
        let how = match () {
            () if c.leaving => GOES,
            () if c.falls => FALLS,
            () => LONGER,
        };
        let open = goes(&open_key(&part), f32::from(!c.leaving), how, NEAR);
        let card = card(&c.note, full, m.over == Some(id(&c.note)) && !c.leaving);
        parts.push((open, said(&part, open, if c.leaving { 0.0 } else { WIDTH - width }, c.leaving), tall(&part, &card, full), card, full, part, (c.leaving, c.follows)));
    }
    let queued = tween::value(QUEUED_KEY, f32::from(m.queued > 0 && !m.empty()), k::MS);
    if queued > 0.0 {
        let more = k::label(format!("+{}", m.behind), k::SMALL, FontWeight::Bold);
        // On glass it is on the bare pane, with nothing under it.
        let more = if glass { more } else { k::dim(more) }.halign(Align::Center);
        parts.push((queued, queued, tall("queued", &more, full), more, full, "queued".to_owned(), (false, false)));
    }

    let mut before = 0.0f32;
    // How much shows of what the one over it says.
    let mut over = 0.0f32;
    let mut height = 0.0;
    let mut room = air.top + air.bottom - size::GAP;
    let mut rows = Vec::new();
    // On glass a card may be longer than it is for a moment. What it says stays.
    let (mut swings, mut lies) = (0.0, 0.0);
    // What stays, without the ones that go.
    let mut stays = 0.0f32;
    for (open, said, natural, content, w, name, (leaving, follows)) in parts {
        swings += natural * (open - 1.0).max(0.0);
        let open = open.clamp(0.0, 1.0);
        // They are apart as long as both are there.
        let gap = size::GAP * open.min(before);
        let h = natural * open;
        let (h, gap) = if glass && follows { shared(lies, stays + natural, h, gap) } else { (h, gap) };
        stays += if leaving { 0.0 } else { natural + size::GAP };
        height += h + gap;
        room += natural + size::GAP;
        // As one comes and another goes each ends where the sum of them does: rounded each on its
        // own, what they say went up and down by a pixel.
        let (h, gap) = if glass {
            let (was, from) = (ui::scale::whole(lies), ui::scale::whole(lies + gap));
            lies += gap + h;
            (ui::scale::whole(lies) - from, from - was)
        } else {
            (h, gap)
        };
        let side = (inner - w) / 2.0;
        let content = content.with(|s| {
            s.width = Some(w);
            s.height = Some(natural);
            s.margin = Edges::vh(0.0, side);
            if glass {
                // It hangs from the end of the drop.
                s.margin.top = h - natural;
            }
            s.opacity = said;
        });
        let mut apart = gap;
        if glass && gap > 1.0 && name != "queued" {
            // The drop is their card: only a line between them.
            apart = 0.0;
            rows.push(k::hline().with(|s| {
                s.margin = Edges::vh((gap - 1.0) / 2.0, PAD);
                s.opacity = said.min(over);
            }));
        }
        over = said;
        before = before.max(open);
        rows.push(ui::scroll(format!("notch-note-{name}"), content).with(|s| {
            s.width = Some(inner);
            s.height = Some(h);
            s.margin.top = apart;
        }));
    }
    height += swings;
    let body = ui::column(rows);
    let below = under.map_or(0.0, |bottom| (bottom + k::GAP).min(screen.height as f32 - room - k::GAP).max(0.0));
    // It goes there and back with the page.
    let top = tween::value(TOP_KEY, below, k::MS);
    // Over a fullscreen window there is no closed notch to grow from.
    let alone = data(st, "wm")["bar_fullscreen"] == true || data(st, "privacy")["fullscreen"] == true || !crate::services::places::bar(&bar::output());
    let shape = if top >= LOOSE {
        let free = pieces::around(None);
        pieces::window(None, vec![body]).halign(Align::Center).valign(Align::Start).with(|s| {
            s.width = Some(width);
            s.height = Some(height + free.top + free.bottom);
            s.opacity = before;
        })
    } else {
        let closed = if alone { 0.0 } else { rest.1 };
        let r = lerp(bar::CLOSED.1 / 2.0, size::WINDOW_R, before);
        // Its joints with the edge close, and then it rounds up there too and
        // has a line.
        let loose = 2.0 * top / LOOSE;
        let (joined, round) = ((1.0 - loose).max(0.0), (loose - 1.0).max(0.0));
        let line = size::LINE * round;
        let tall = lerp(closed, air.top + air.bottom + line, before) + height;
        // (On its way to its place under a page it goes by whole pixels, as what is in it.)
        let past = if glass && top == 0.0 {
            let stays = if stays > 0.0 { air.top + air.bottom + stays - size::GAP } else { closed };
            (if under.is_none() { (glided.max(rest.0) - width) / 2.0 } else { 0.0 }, off(tall, [closed, stays, room]))
        } else {
            (0.0, 0.0)
        };
        pieces::window(Some(Side::Top), vec![body.expand(true)]).halign(Align::Center).valign(Align::Start).with(|s| {
            s.width = Some(width);
            s.height = Some(tall);
            s.past = past;
            // The closed notch has no line.
            s.border_color = Some(k::line().mix(k::bg(), before));
            if let Some(sides) = &mut s.border_sides {
                sides.top = line;
            }
            s.padding.top *= before;
            s.padding.bottom = 0.0;
            s.joint *= joined;
            s.radius = Radius { tl: size::WINDOW_R * round, tr: size::WINDOW_R * round, br: r, bl: r };
            s.opacity = fade;
        })
    };
    let shape = shape.on_hover(|on| run(&["notify", "hold", if on { "on" } else { "off" }]));
    let shape = if glass { lit_up(m, shape, before.min(fade)) } else { shape };
    // Out of the notch, or of the page under which it is; of the middle of the
    // edge where there is no bar.
    let sw = screen.width as f32;
    let at = match page {
        Some(p) => {
            let (x, w) = frame::span(st, screen, p);
            x + w / 2.0
        }
        None if alone => sw / 2.0,
        None => frame::middle(st, screen),
    };
    let at = tween::value(AT_KEY, at, k::MS);
    // The room of all of it open: the window keeps its size and only what
    // is painted in it moves.
    let wide = WIDTH + 2.0 * frame::JOINT;
    let all = ui::column(vec![shape]).halign(Align::Center).valign(Align::Start).with(|s| {
        s.background = Some(Color::TRANSPARENT);
        s.width = Some(wide);
        s.height = Some(room.max(bar::CLOSED.1));
        s.margin.top = top;
    });
    ui::column(vec![frame::hung_at(all, at, wide, sw)])
}
/// How far the end of the drop is from the whole pixel its box ends on (`Style::past`). Where it
/// `rests` it is on one, and it comes to it little by little.
fn off(tall: f32, rests: [f32; 3]) -> f32 {
    const NEAR: f32 = 4.0;
    let rest = rests.into_iter().min_by(|a, b| (a - tall).abs().total_cmp(&(b - tall).abs())).unwrap_or(tall);
    let near = (1.0 - (tall - rest).abs() / NEAR).max(0.0);
    tall + (ui::scale::whole(rest) - rest) * near - ui::scale::whole(tall)
}
/// How much of a card is there, and how far it is from what is over it, `lies` px down, that goes
/// while it comes. Each has its own time: both were longer than either of them for a moment, and
/// what the new one says went 2 px past its place (`ends`) and back.
fn shared(lies: f32, ends: f32, h: f32, gap: f32) -> (f32, f32) {
    let past = (lies + gap + h - ends.max(lies)).max(0.0);
    let gap = (gap - past).max(0.0);
    (h.min(ends.max(lies) - lies - gap).max(0.0), gap)
}
/// This far from the edge of the screen it is a box of its own.
const LOOSE: f32 = 40.0;

/// The height `e` takes in `w` px, at this output's scale: a line that fits
/// at one may not at another.
fn height_of(e: &Element<Msg>, w: f32) -> f32 {
    ui::size_of(e, w, 8192.0).1.ceil()
}
/// The same of a part of the notch, which while something only moves is as tall as it was.
fn tall(part: &str, e: &Element<Msg>, w: f32) -> f32 {
    thread_local! {
        static LAST: RefCell<HashMap<(String, u32), f32>> = RefCell::new(HashMap::new());
    }
    let key = (part.to_owned(), ui::scale::viewed().to_bits());
    if let Some(h) = LAST.with_borrow(|l| l.get(&key).copied()).filter(|_| tween::ticking()) {
        return h;
    }
    let h = height_of(e, w);
    LAST.with_borrow_mut(|l| {
        if l.len() > 32 {
            l.clear();
        }
        l.insert(key, h);
    });
    h
}

// ---------------------------------------------------------------- the osd

/// The level, `wide` px long: only read; or an icon and what it says.
fn osd_row(st: &State, lock: bool, wide: f32) -> Element<Msg> {
    let says = |code: &str, text: &str, c: Color| {
        let mut parts = vec![k::glyph(code, size::TILE_ICON).with(|s| s.color = Some(c))];
        if !text.is_empty() {
            parts.push(k::label(text, size::NAME, FontWeight::Bold).valign(Align::Center));
        }
        let parts = ui::row(parts).spacing(size::AIR).halign(Align::Center).expand(true);
        ui::row(vec![parts]).with(|s| s.height = Some(size::MAIN))
    };
    if lock {
        let on = osd::caps(st);
        let text = if on { tr("Bloq Mayús activado", "Caps Lock is on") } else { tr("Bloq Mayús desactivado", "Caps Lock is off") };
        return says(CAPS, text, if on { hue() } else { k::text2() });
    }
    let now = osd::shown(st);
    if now.kind == "profile" {
        let id = data(st, "rog")["profile"].as_u64().unwrap_or(0);
        let code = PROFILES.iter().find(|(p, _)| *p == id).map_or(g::GAUGE, |(_, c)| c);
        return says(code, &super::super::rog::short_profile(id), hue());
    }
    let code = osd_glyph(&now);
    let Some(level) = now.level else {
        let c = if now.muted { k::text2() } else { hue() };
        return match (now.label, now.icon.contains("touchpad")) {
            // GNOME's says it with the icon alone; ours has no crossed one.
            ("", true) if now.muted => says(code, tr("Touchpad apagado", "Touchpad off"), c),
            ("", true) => says(code, tr("Touchpad encendido", "Touchpad on"), c),
            (label, _) => says(code, label, c),
        };
    };
    // What it is about, if the icon doesn't say it all.
    let named = if now.label.is_empty() { 0.0 } else { ui::width_of(&k::label(now.label, size::NAME, FontWeight::Bold), 8192.0, size::MAIN) + size::ENDS };
    let track = Track::new().head((size::MAIN + named).min((wide * 0.45).round())).reads(pieces::READS);
    pieces::level(Level {
        icon: Some(pieces::level_icon(code)),
        name: now.label,
        ..osd_level(level, now.muted, track, LEVEL_KEY, &format!("{level:.0}"))
    })
}
/// A level as an osd says it, on its way there; `key` is its glide.
pub(super) fn osd_level<'a>(level: f64, muted: bool, track: Track, key: &'a str, says: &'a str) -> Level<'a> {
    let shown = tween::value(key, level as f32, 120);
    Level { value: Some(shown / 100.0), says, silent: muted, loud: level > 100.0 && !muted, id: key, ..Level::new(track) }
}
const CAPS: &str = "\u{e522}";

// ---------------------------------------------------------------- a notification

pub fn id(n: &Value) -> i64 {
    n["id"].as_i64().unwrap_or(0)
}
pub fn critical(n: &Value) -> bool {
    vstr(n, "urgency") == "critical"
}
fn on(n: &Value, what: &str) -> Msg {
    run(&["notify", what, &id(n).to_string()])
}

/// A notification `w` px wide: a click opens it. `over`: the pointer is on it.
pub fn card(n: &Value, w: f32, over: bool) -> Element<Msg> {
    let texts = w - 2.0 * PAD - 7.0 - size::FACE - size::SIDES - size::BETWEEN - size::MAIN;
    let says = ui::column(std::iter::once(head(n, texts)).chain(body(n)).collect());
    // With more than a line of text its face and its cross stay at the top.
    let long = height_of(&says, texts) > size::MAIN;
    let face = face(n, size::FACE).tooltip(vstr(n, "app_name")).arrives(format!("note/{}", id(n)), true);
    let notice = Notice { actions: actions(n, over), close: Some(close(n, over)), under: true, pointed: over, ..Notice::new(face, says) };
    let id = id(n);
    let e = pieces::notice(notice, on(n, "activate")).on_hover(move |on| Msg::Notch(super::Act::Note(Act::Over(id, on))));
    let glass = theme::is_glass();
    // On glass the drop is its card, and the pointer lights its edge alone: with a veil under
    // them its buttons would be too light for what they say.
    let edge = || ui::Style { background: None, ..pieces::lit() };
    let e = if glass { e.hover(edge()).pressed(edge()) } else { e };
    let mut e = e.with(|s| {
        s.width = Some(w);
        s.padding = Edges::all(PAD);
        s.background = if glass { None } else { s.background.or_else(|| Some(k::pane())) };
    });
    let ui::Kind::Box { children, .. } = &mut e.kind else { return e };
    if let Some(ui::Kind::Box { children: line, .. }) = children.first_mut().map(|line| &mut line.kind).filter(|_| long) {
        let last = line.len() - 1;
        line[0].valign = Align::Start;
        line[0].style.margin.top = (size::MAIN - size::FACE) / 2.0;
        line[last].valign = Align::Start;
    }
    // On glass the light of the drop says it (`lit_up`).
    if critical(n) && !theme::is_glass() {
        children.insert(0, stripes());
        children.push(stripes());
    }
    e
}
/// What a critical one says, or the color of any other: on glass its text is as the rest.
fn warned(n: &Value, c: Color) -> Color {
    if critical(n) && !theme::is_glass() { k::orange() } else { c }
}
/// The accent as a glyph of a notice: on glass it is the one that reads there.
fn hue() -> Color {
    if theme::is_glass() { k::accent_ink() } else { k::accent() }
}

/// The one that closes it: of a critical one, red. `over`: its card has all of
/// its buttons lit, and the one under the pointer still has to be told apart.
fn close(n: &Value, over: bool) -> Element<Msg> {
    let e = pieces::close(on(n, "close")).tooltip(tr("Cerrar", "Close")).key(format!("note-close-{}", id(n)));
    if !critical(n) {
        return if over { e.hover(ui::Style { background: Some(pieces::raised().mix(k::text(), 0.92)), ..ui::Style::new() }) } else { e };
    }
    let over = { let mut s = ui::Style::new(); s.fill(k::geled(k::orange())); s };
    let mut e = e.with(|s| s.fill(k::geled(k::alarm()))).hover(over);
    if let ui::Kind::Box { children, .. } = &mut e.kind {
        for x in children {
            x.style.color = Some(k::bg());
        }
    }
    e
}

/// Title and age in one line `w` px wide.
fn head(n: &Value, w: f32) -> Element<Msg> {
    let age = k::label(age(n), size::SMALL, FontWeight::Medium).valign(Align::Center).with(|s| {
        s.color = Some(warned(n, pieces::dim()));
        // On the line of the title.
        s.margin.top = 2.0;
    });
    let (age_w, age) = super::super::settings::natural_width(age);
    let text = Some(vstr(n, "summary")).filter(|t| !t.is_empty()).unwrap_or(vstr(n, "app_name"));
    let title = k::label(text, size::NOTE, FontWeight::Bold).valign(Align::Center).with(|s| {
        s.color = Some(warned(n, k::text()));
        s.max_width = Some((w - age_w - size::GAP - 1.0).max(0.0));
    });
    ui::row(vec![title, age]).spacing(size::GAP)
}

/// Up to three lines of text.
fn body(n: &Value) -> Option<Element<Msg>> {
    let text = vstr(n, "body");
    (!text.is_empty()).then(|| {
        ui::text_with(text, Ellipsize::EndThirdLine, true, None).halign(Align::Start).with(|s| {
            s.font = Some(ui::Font::Condensed);
            s.font_size = Some(size::SAYS);
            s.color = Some(warned(n, pieces::dim()));
        })
    })
}

pub fn age(n: &Value) -> String {
    super::super::notification::relative_time(n, chrono::Local::now().timestamp())
}

/// Its picture with the app in a corner, the app, or a glyph, in a box.
pub(super) fn face(n: &Value, side: f32) -> Element<Msg> {
    let round = (side * size::FACE_R / size::FACE).round();
    let (picture, app) = (vstr(n, "image"), vstr(n, "app_icon"));
    // An icon of the theme in the place of the picture is the app's.
    let (picture, app) = if picture.contains("/icons/") { ("", picture) } else { (picture, app) };
    let app = &if app.is_empty() { String::new() } else { crate::services::tray_icon::seen(app, theme::is_light()) };
    let icon = |size: f32| {
        let e = if app.starts_with('/') { ui::image(app, false) } else { ui::icon(app.as_str(), size) };
        e.halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
    };
    let boxed = |e: Element<Msg>, fill: Color| {
        ui::row(vec![e.halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
            s.width = Some(side);
            s.height = Some(side);
            s.radius = Radius::all(round);
            s.background = Some(fill);
        })
    };
    if !picture.is_empty() && picture != app.as_str() {
        let picture = ui::image(picture, true).with(|s| {
            s.width = Some(side);
            s.height = Some(side);
            s.radius = Radius::all(round);
            // A white capture would melt into the card.
            s.border_width = 1.0;
            s.border_color = Some(k::line());
        });
        if app.is_empty() {
            // What happened to it, if it is one of ours.
            let Some(code) = named_glyph(vstr(n, "symbol")).filter(|_| n["local"] == true) else {
                return boxed(picture, Color::TRANSPARENT);
            };
            let mark = (side * 0.56).round();
            let mark = ui::row(vec![k::glyph(code, (mark * 0.72).round()).expand(true)]).halign(Align::End).valign(Align::End).with(|s| {
                (s.width, s.height) = (Some(mark), Some(mark));
                s.radius = Radius::all(mark / 2.0);
                s.background = Some(k::bg());
                s.color = Some(k::orange());
                s.margin = Edges::trbl(0.0, -4.0, -4.0, 0.0);
            });
            return ui::overlay(vec![boxed(picture, Color::TRANSPARENT), mark]).with(|s| {
                s.width = Some(side);
                s.height = Some(side);
            });
        }
        let badge = (side * 0.4).round();
        let badge = ui::row(vec![icon(badge)]).halign(Align::End).valign(Align::End).with(|s| s.margin = Edges::trbl(0.0, -4.0, -4.0, 0.0));
        return ui::overlay(vec![picture, badge]).with(|s| {
            s.width = Some(side);
            s.height = Some(side);
        });
    }
    if critical(n) && theme::is_glass() {
        return boxed(k::glyph(g::WARNING, (side * 0.5).round()).with(|s| s.color = Some(k::text())), k::alarm().alpha(0.42));
    }
    if critical(n) {
        return boxed(k::glyph(g::WARNING, (side * 0.5).round()).with(|s| s.color = Some(k::orange())), k::alarm().alpha(0.18)).with(|s| {
            s.border_width = 2.0;
            s.border_color = Some(k::alarm());
        });
    }
    if !app.is_empty() {
        return boxed(icon((side * 0.84).round()), Color::TRANSPARENT);
    }
    let code = named_glyph(vstr(n, "symbol")).unwrap_or(g::BELL);
    boxed(k::glyph(code, (side * 0.45).round()).with(|s| s.color = Some(hue())), k::common())
}

/// Its buttons, all as wide. `over`: as in `close`.
fn actions(n: &Value, over: bool) -> Vec<Element<Msg>> {
    let id = id(n).to_string();
    let one = |(i, a): (usize, &Value)| {
        let index = a["index"].as_u64().unwrap_or(i as u64).to_string();
        // Nobody knows here what it does: it may delete something.
        pieces::named(Over::Card, if over { Is::Main } else { Is::Plain }, None, vstr(a, "label"), run(&["notify", "action", &id, &index]))
            .on_release()
            .key(format!("note-action-{id}-{i}"))
            .with(|s| s.color = Some(warned(n, k::text())))
    };
    items(&n["actions"]).iter().take(4).enumerate().map(one).collect()
}

/// Red stripes, over and under what a critical one says.
fn stripes() -> Element<Msg> {
    let c = k::red();
    ui::canvas(u64::from(theme::is_light()) | 0x9a7d << 8, move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        paint.set_color_rgba8(c.r, c.g, c.b, c.a);
        let (w, h) = (w as f32, h as f32);
        // Bars as wide as their gaps, leaning 45 degrees.
        let step = (w / (w / (h * 4.0)).round().max(1.0)).max(1.0);
        let mut p = tiny_skia::PathBuilder::new();
        let mut x = -h;
        while x < w {
            p.move_to(x + h, 0.0);
            p.line_to(x + h + step / 2.0, 0.0);
            p.line_to(x + step / 2.0, h);
            p.line_to(x, h);
            p.close();
            x += step;
        }
        pm.fill_path(&p.finish()?, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        Some(pm)
    })
    .with(|s| {
        s.height = Some(5.0);
        s.radius = Radius::all(2.0);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::transition::set_now;
    use serde_json::json;
    use std::time::{Duration, Instant};

    const SCREEN: Screen = Screen { width: 1600, height: 1000 };

    pub(super) fn note(id: i64, app: &str, title: &str, body: &str) -> Value {
        json!({"id": id, "app_name": app, "summary": title, "body": body, "actions": [], "urgency": "normal",
               "timestamp": chrono::Local::now().timestamp() - 300 * id})
    }
    fn state(popups: &[i64]) -> State {
        let mut st = crate::views::ShellApp::new().st;
        set(&mut st, popups);
        st
    }
    fn set(st: &mut State, popups: &[i64]) {
        let list: Vec<Value> = popups.iter().map(|i| note(*i, "App", "Título", "")).collect();
        st.topics.insert("notifications", json!({"notifications": list, "popups": list}));
    }
    fn ids(st: &State, leaving: bool) -> Vec<i64> {
        st.notch.note.cards.iter().filter(|c| c.leaving == leaving).map(|c| id(&c.note)).collect()
    }
    fn arms(msgs: &[Msg]) -> Vec<&'static str> {
        msgs.iter().filter_map(|m| if let Msg::Arm(t, _) = m { Some(*t) } else { None }).collect()
    }
    fn height(st: &State) -> f32 {
        let el = view(st, SCREEN).key("root").valign(Align::Start);
        let mut at = &el;
        for i in [0, 0] {
            let ui::Kind::Box { children, .. } = &at.kind else { panic!() };
            at = &children[i];
        }
        at.style.height.unwrap()
    }

    #[test]
    fn cards_wait_their_turn_and_leave_before_the_notch_closes() {
        let mut st = state(&[1, 2, 3, 4, 5]);
        assert!(!shown(&st));
        topic(&mut st, "notifications");
        assert!(shown(&st));
        assert_eq!((ids(&st, false), st.notch.note.queued), (vec![1, 2, 3], 2));
        set(&mut st, &[2, 3, 4, 5]);
        assert_eq!(arms(&topic(&mut st, "notifications")), [T_GONE]);
        assert_eq!((ids(&st, false), ids(&st, true)), (vec![2, 3, 4], vec![1]));
        timer(&mut st, T_GONE);
        assert_eq!(ids(&st, true), Vec::<i64>::new());
        // One that changes while it leaves stays.
        set(&mut st, &[2]);
        topic(&mut st, "notifications");
        set(&mut st, &[2, 3]);
        topic(&mut st, "notifications");
        assert_eq!(ids(&st, false), [2, 3]);
        set(&mut st, &[]);
        topic(&mut st, "notifications");
        assert!(shown(&st));
        assert_eq!(arms(&timer(&mut st, T_GONE)), [T_FADE]);
        assert!(shown(&st));
        timer(&mut st, T_FADE);
        assert!(!shown(&st) && !tween::moving(NOTE));
    }

    #[test]
    fn the_notch_grows_from_the_closed_one_and_back() {
        let t0 = Instant::now();
        let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        at(0);
        let mut st = state(&[1]);
        topic(&mut st, "notifications");
        assert_eq!(height(&st), bar::CLOSED.1);
        at(60);
        let some = height(&st);
        if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
            // Another test turned the animations off for the whole process.
            return set_now(None);
        }
        at(1000);
        let full = height(&st);
        assert!(bar::CLOSED.1 < some && some < full, "{some} {full}");
        // The window's air and its line, the card's, and a button.
        assert_eq!(full, 82.0);
        assert!(!tween::moving(NOTE));
        set(&mut st, &[]);
        topic(&mut st, "notifications");
        assert_eq!(height(&st), full);
        at(2000);
        assert_eq!(height(&st), bar::CLOSED.1);
        set_now(None);
    }

    /// One that comes while another goes ends where it is to be, and does not go past it and back.
    #[test]
    fn on_glass_one_that_follows_does_not_bounce() {
        if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
            return;
        }
        crate::theme::scoped_palette(Some(crate::theme::Palette::Glass));
        // Whatever the first one has left when the second one comes.
        for wait in [0, 40, 100, 160, 240] {
            tween::forget(NOTE);
            let t0 = Instant::now();
            let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
            at(0);
            let mut st = state(&[1]);
            topic(&mut st, "notifications");
            // (A view of each moment, as the engine has them. The end of the line: its start may be
            // out of what is there of the card.)
            let look = |st: &State| ui::marks(&view(st, SCREEN), 1600.0, 1000.0).iter().filter(|m| m.0 == "Otra").map(|m| (m.1.1 + m.1.3, m.2)).last();
            (0..500).for_each(|i| { at(i * 4); look(&st); });
            set(&mut st, &[]);
            topic(&mut st, "notifications");
            (0..wait / 4).for_each(|i| { at(2000 + i * 4); look(&st); });
            at(2000 + wait);
            let list = vec![note(2, "App", "Otra", "")];
            st.topics.insert("notifications", json!({"notifications": list, "popups": list}));
            topic(&mut st, "notifications");
            assert_eq!((ids(&st, true), ids(&st, false)), (vec![1], vec![2]), "{wait}");
            let mut rows: Vec<f32> = Vec::new();
            for i in 0..400 {
                at(2000 + wait + i * 4);
                rows.extend(look(&st).filter(|m| m.1 > 0.02).map(|m| m.0));
            }
            // From where it is first read to where it stays, and nowhere else.
            let (first, end) = (rows[0], *rows.last().unwrap());
            let (low, high) = (first.min(end) - 0.6, first.max(end) + 0.6);
            assert!(rows.iter().all(|y| (low..=high).contains(y)), "{wait}: from {first} to {end} by {rows:?}");
        }
        set_now(None);
        crate::theme::scoped_palette(None);
    }

    /// On glass it is a drop: it goes past where it stops and comes back, it says nothing
    /// until its place is there, and once it is still it is as big as in ink.
    #[test]
    fn on_glass_it_falls_and_says_it_when_there_is_room() {
        let ink = {
            let st = { let mut st = state(&[1]); topic(&mut st, "notifications"); st };
            tween::at_rest(|| height(&st))
        };
        if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
            return;
        }
        crate::theme::scoped_palette(Some(crate::theme::Palette::Glass));
        tween::forget(NOTE);
        let t0 = Instant::now();
        let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        // Its size, and how much shows of what it says.
        let seen = |st: &State| {
            let e = view(st, SCREEN);
            let panes = ui::panes(&e, 1600.0, 1000.0);
            let (_, _, w, h) = panes[0].0;
            let says = ui::marks(&e, 1600.0, 1000.0).iter().filter(|m| !m.0.is_empty()).map(|m| m.2).fold(0.0, f32::max);
            (w, h, says)
        };
        at(0);
        let mut st = state(&[1]);
        topic(&mut st, "notifications");
        let first = seen(&st);
        assert_eq!((first.1, first.2), (bar::CLOSED.1, 0.0));
        // Where its words start, while they show: always there.
        let starts = |st: &State| ui::marks(&view(st, SCREEN), 1600.0, 1000.0).iter().filter(|m| m.0 == "Título").map(|m| m.1.0).next();
        let mut words = Vec::new();
        let (mut most, mut was) = (0.0f32, first.1);
        for ms in (4..1500).step_by(4) {
            at(ms);
            words.extend(starts(&st));
            let (w, h, says) = seen(&st);
            assert!((h - was).abs() <= 4.0, "{ms} ms: from {was} to {h} at once");
            assert!(says <= 0.02 || WIDTH - w < 22.0 && h > 0.6 * ink, "{ms} ms: {says} of it said in {w}x{h}");
            (most, was) = (most.max(h), h);
        }
        assert!(most > ink + 1.0 && most < ink * 1.12, "{most} of {ink}");
        assert_eq!((was, seen(&st).2), (ink, 1.0));
        words.dedup();
        assert_eq!(words.len(), 1, "its words tremble: {words:?}");
        assert!(!tween::moving(NOTE), "and nothing moves");
        set(&mut st, &[]);
        assert_eq!(arms(&topic(&mut st, "notifications")), [T_GONE]);
        at(1500);
        assert_eq!(seen(&st).1, ink);
        at(1500 + u64::from(GONE_MS) + 30);
        let (w, h, _) = seen(&st);
        assert!((h - bar::CLOSED.1).abs() < 0.5 && (w - bar::CLOSED.0).abs() < 1.0, "it is gone when it is taken away: {w}x{h}");
        // One that comes while the last one goes has the speed it went with: it covers the
        // closed notch all the same.
        for turns in [120, 180, 240, 330] {
            tween::forget(NOTE);
            at(3000);
            let mut st = state(&[1]);
            topic(&mut st, "notifications");
            at(4500);
            seen(&st);
            set(&mut st, &[]);
            topic(&mut st, "notifications");
            for ms in (4500..6000).step_by(5) {
                at(ms);
                if ms == 4500 + turns {
                    set(&mut st, &[2]);
                    topic(&mut st, "notifications");
                }
                let (w, h, _) = seen(&st);
                assert!(w >= bar::CLOSED.0 - 0.01 && h >= bar::CLOSED.1 - 0.01, "{turns}, {ms}: {w}x{h}");
            }
        }
        tween::forget(NOTE);
        crate::theme::scoped_palette(None);
        set_now(None);
    }

    /// A drop that comes to its place, or sets off from it, goes slower than a pixel each frame:
    /// its outline is somewhere else in each of them all the same, and it rests on whole pixels.
    #[test]
    fn on_glass_a_slow_drop_moves_at_every_frame() {
        if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
            return;
        }
        crate::theme::scoped_palette(Some(crate::theme::Palette::Glass));
        tween::forget(NOTE);
        let t0 = Instant::now();
        let at = |ms: f32| set_now(Some(t0 + Duration::from_secs_f32(ms / 1000.0)));
        const PX: f32 = 1.25;
        // Where its side and its end are drawn, px, and how far that is from its box.
        let edges = |st: &State| {
            ui::scale::viewing(ui::scale::Scale::new(PX), || {
                let el = view(st, SCREEN);
                let mut at = &el;
                for i in [0, 0] {
                    let ui::Kind::Box { children, .. } = &at.kind else { panic!() };
                    at = &children[i];
                }
                let (s, past) = (&at.style, at.style.past);
                let box_ = ((s.width.unwrap() / 2.0 * PX), (s.height.unwrap() * PX).round());
                ((box_.0 + past.0 * PX, box_.1 + past.1 * PX), past)
            })
        };
        at(0.0);
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("osd", json!({"kind": "volume", "seq": 1, "level": 40, "muted": false}));
        topic(&mut st, "osd");
        let mut was = edges(&st).0;
        let mut goes = |st: &State, from: f32, moves: std::ops::Range<f32>| {
            let (mut still, mut ms) = (0, from);
            while ms < from + 1400.0 {
                ms += 1000.0 / 240.0;
                at(ms);
                let (is, _) = edges(st);
                let by = ((is.0 - was.0).abs(), (is.1 - was.1).abs());
                // (At a pixel each time, in a pane that goes at a few of them.)
                assert!(by.0 < 6.0 && by.1 < 6.0, "{ms} ms: {by:?} at once");
                still += usize::from(moves.contains(&(ms - from)) && by.0.max(by.1) < 0.004);
                was = is;
            }
            still
        };
        assert_eq!(goes(&st, 0.0, 4.0..200.0), 0, "it stops as it comes");
        assert_eq!(edges(&st).1, (0.0, 0.0), "it rests between two pixels");
        timer(&mut st, T_OSD);
        assert_eq!(goes(&st, 1400.0, SAID_MS as f32..260.0), 0, "it stops as it goes");
        assert_eq!(edges(&st).1, (0.0, 0.0), "it is gone between two pixels");
        tween::forget(NOTE);
        crate::theme::scoped_palette(None);
        set_now(None);
    }

    fn beside_the_bar(pos: &str) {
        use crate::settings::{self as cfg, Settings, Val};
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(pos.into())).unwrap();
        cfg::install(s);
    }

    #[test]
    fn beside_the_side_bar_it_grows_from_the_edge_or_from_what_goes_on() {
        let t0 = Instant::now();
        set_now(Some(t0));
        for pos in ["left", "right"] {
            beside_the_bar(pos);
            let mut st = state(&[1]);
            topic(&mut st, "notifications");
            if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
                return set_now(None);
            }
            assert_eq!(height(&st), 0.0);
            st.topics.insert("privacy", json!({"mic": ["App"]}));
            live::follow(&mut st);
            topic(&mut st, "notifications");
            assert_eq!(height(&st), bar::CLOSED.1);
        }
        set_now(None);
    }

    #[test]
    fn under_a_page_it_goes_down_with_it() {
        let t0 = Instant::now();
        let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        let top = |st: &State| {
            let ui::Kind::Box { children, .. } = view(st, SCREEN).kind else { panic!() };
            children[0].style.margin.top
        };
        for pos in ["left", "top"] {
            at(0);
            beside_the_bar(pos);
            let mut st = state(&[1]);
            topic(&mut st, "notifications");
            top(&st);
            at(1000);
            assert_eq!(top(&st), 0.0);
            if crate::ui::transition::motion() != crate::ui::transition::Motion::Full {
                return set_now(None);
            }
            st.open.insert(super::super::NOTCH);
            st.notch.page = Some(Page::Launcher);
            assert_eq!(top(&st), 0.0);
            at(1060);
            let some = top(&st);
            at(2000);
            let full = top(&st);
            assert!(full > LOOSE && some > 0.0 && some < full, "{pos} {some} {full}");
            st.open.remove(super::super::NOTCH);
            top(&st);
            at(3000);
            assert!(top(&st) == 0.0 && !tween::moving(NOTE));
        }
        set_now(None);
    }

    #[test]
    fn a_held_key_keeps_one_osd() {
        let mut st = crate::views::ShellApp::new().st;
        for seq in 1..4 {
            st.topics.insert("osd", json!({"kind": "volume", "seq": seq, "level": 40 + seq, "muted": false}));
            assert_eq!(arms(&topic(&mut st, "osd")), [T_OSD]);
        }
        assert!(shown(&st) && st.notch.note.cards.is_empty());
        assert_eq!(arms(&timer(&mut st, T_OSD)), [T_GONE]);
        // Another key while it leaves brings it back.
        topic(&mut st, "osd");
        timer(&mut st, T_GONE);
        assert!(st.notch.note.osd.is_some());
        st.topics.insert("osd", json!({"kind": "none", "seq": 9}));
        assert_eq!(arms(&topic(&mut st, "osd")), [T_GONE]);
        assert!(topic(&mut st, "osd").is_empty());
    }

    #[test]
    fn the_dashboard_takes_the_popups_it_lists() {
        let mut st = state(&[1]);
        st.open.insert(super::super::NOTCH);
        st.notch.page = Some(Page::Widgets);
        assert!(matches!(&topic(&mut st, "notifications")[..], [Msg::Motion(..), Msg::Run(w)] if w[1] == "dismiss"));
        assert!(!shown(&st));
        // A transient one is nowhere else.
        let mut t = note(2, "App", "Copiado", "");
        t["transient"] = json!(true);
        st.topics.insert("notifications", json!({"notifications": [], "popups": [t]}));
        topic(&mut st, "notifications");
        assert!(shown(&st));
    }

    /// Its buttons do what the app wants, and closing it cannot be undone.
    #[test]
    fn the_buttons_of_a_card_wait_for_the_release() {
        let mut n = note(1, "Captura", "Captura copiada", "");
        n["actions"] = json!([{"key": "edit", "label": "Editar"}, {"key": "delete", "label": "Borrar"}]);
        let e = card(&n, WIDTH, false);
        for key in ["note-action-1-0", "note-action-1-1", "note-close-1"] {
            assert_eq!(ui::acts_on(&e, key, 1), ui::Acts::Release, "{key}");
        }
    }

    /// The lines of a body are taller at 1.25: with the room they take at 1
    /// the buttons under it lost their bottom.
    #[test]
    fn a_card_is_measured_at_the_scale_it_shows_at() {
        let w = WIDTH - 24.0;
        let height = |scale: f32| {
            let n = note(1, "Captura", "Captura copiada", &"palabra ".repeat(30));
            ui::scale::viewing(ui::scale::Scale::output(scale), || height_of(&card(&n, w, false), w))
        };
        assert!(height(1.25) > height(1.0));
    }

    /// What is pressed in a toast is as big as in the dashboard's list, with
    /// one line of text or with three, and is all of it on the card.
    #[test]
    fn its_buttons_are_easy_to_press() {
        let w = WIDTH - 24.0;
        for (body, urgency) in [("", "normal"), ("Hoy a las 9:00", "normal"), (&*"palabra ".repeat(40), "normal"), (&*"palabra ".repeat(40), "critical")] {
            let mut n = note(1, "Captura", "Captura copiada", body);
            n["urgency"] = json!(urgency);
            n["actions"] = json!([{"label": "Editar"}, {"label": "Borrar"}]);
            for scale in ui::fit::SCALES {
                ui::scale::viewing(ui::scale::Scale::output(scale), || {
                    let h = height_of(&card(&n, w, false), w);
                    let e = card(&n, w, false);
                    for key in ["note-action-1-0", "note-action-1-1", "note-close-1"] {
                        let (x, y, bw, bh) = ui::locate(&e, w, h, key).unwrap();
                        assert!(bw >= 47.5 && bh >= 47.5, "{key} {bw}x{bh} at {scale}");
                        assert!(x >= PAD - 0.5 && y >= PAD - 0.5 && x + bw <= w - PAD + 0.5 && y + bh <= h - PAD + 0.5, "{key} at {scale}: {:?} of {w}x{h}", (x, y, bw, bh));
                    }
                });
            }
        }
    }

    /// The popups and the column, to look at them:
    /// `scripts/dev/cargo-prueba test --lib avisos_shots -- --ignored --test-threads 1`.
    #[test]
    #[ignore = "changes the global theme; writes target/avisos"]
    fn avisos_shots() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/avisos");
        std::fs::create_dir_all(&out).unwrap();
        let mut telegram = note(1, "Telegram", "Ana", "¿Ya viste el partido? Te guardo un lugar, llegamos como a las ocho y media, si quieres trae algo de tomar porque ya no hay nada aquí en la casa y todos llegan con sed");
        telegram["actions"] = json!([{"label": "Responder", "index": 0}, {"label": "Marcar leído", "index": 1}]);
        let icon = |name: &str| crate::services::apps::icon_path(name).unwrap_or_default();
        telegram["app_icon"] = json!(icon("org.gnome.Nautilus"));
        let mut battery = note(2, "Energía", "Batería crítica", "Queda 4 %. Conecta el cargador.");
        battery["urgency"] = json!("critical");
        battery["actions"] = json!([{"label": "Ahorro de energía", "index": 0}]);
        let mut photo = note(3, "Capturas", "Captura guardada", "~/Pictures/Capturas/2026-12-23.png");
        photo["image"] = json!("/usr/share/pixmaps/archlinux-logo.png");
        photo["app_icon"] = json!(icon("firefox"));
        let many = [telegram.clone(), battery.clone(), photo.clone(), note(4, "Telegram", "Ada", "Va"), note(5, "Telegram", "Ana", "Ok")];
        let base = crate::ui::transition::now();
        for (theme, name) in [(theme::Theme::Dark, "oscuro"), (theme::Theme::Light, "claro")] {
            theme::set(theme);
            let save = |what: &str, st: &State, el: &dyn Fn(&State) -> Element<Msg>, w: u32, h: u32| {
                // Once at the start of every glide and then where it ends.
                set_now(Some(base));
                let _ = el(st);
                set_now(Some(base + Duration::from_secs(5)));
                let wall = Color::hex(if name == "claro" { 0xb9c4d6 } else { 0x4a5262 });
                let e = ui::overlay(vec![ui::spacer().with(|s| s.background = Some(wall)), el(st)]);
                let e = e.with(|s| {
                    s.font = Some(ui::Font::Condensed);
                    s.font_size = Some(k::BODY);
                    s.color = Some(k::text());
                });
                ui::render_pixmap_scaled(e, w, h, ui::scale::Scale::output(1.25)).unwrap().save_png(out.join(format!("{what}-{name}.png"))).unwrap();
                set_now(None);
            };
            let popup = |st: &State| view(st, Screen { width: 700, height: 500 });
            for (what, popups) in [("una", vec![&telegram]), ("critica", vec![&battery]), ("varias", vec![&telegram, &battery, &photo, &photo])] {
                let mut st = crate::views::ShellApp::new().st;
                st.topics.insert("notifications", json!({"notifications": [], "popups": popups}));
                topic(&mut st, "notifications");
                save(what, &st, &popup, 700, 500);
            }
            for (what, topic_name, v) in [
                ("osd-volumen", "osd", json!({"kind": "volume", "level": 55, "muted": false})),
                ("osd-silencio", "osd", json!({"kind": "volume", "level": 30, "muted": true})),
                ("osd-avion", "osd", json!({"kind": "other", "icon": "airplane-mode-symbolic", "label": "Modo avión activado"})),
                ("osd-mayusculas", "lock_osd", json!({"caps": true})),
            ] {
                let mut st = crate::views::ShellApp::new().st;
                st.topics.insert(topic_name, v);
                topic(&mut st, topic_name);
                save(what, &st, &popup, 700, 90);
            }
            let mut st = crate::views::ShellApp::new().st;
            st.topics.insert("notifications", json!({"dnd": {"enabled": false}, "notifications": many, "popups": []}));
            let list = |st: &State| super::super::widgets_notes::view(st, (540.0, 332.0));
            save("lista", &st, &list, 564, 332);
            st.notch.note.list.unfold("Telegram");
            save("lista-abierta", &st, &|st: &State| super::super::widgets_notes::view(st, (540.0, 700.0)), 564, 700);
            st.topics.insert("notifications", json!({"dnd": {"enabled": true, "active": true}, "notifications": [], "popups": []}));
            save("lista-vacia", &st, &list, 564, 332);
        }
    }
}
