//! Workspaces in the bar: a pill with every workspace, each with what
//! `workspaces.style` says it shows, and the current one told apart by
//! `workspaces.current`: the ghost on an accent that stretches towards the
//! next, what the others show on that accent, or a line of it. With the empty
//! ones left out (`workspaces.empty`) the pill grows and shrinks with them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::super::app_glyphs::{self, Glyph};
use super::super::bar::{here, json_f64, json_list, json_str, own_workspaces, shown_workspaces, workspace_app, workspace_icon, workspace_tooltip};
use super::super::{Msg, State};
use super::kit as k;
use super::{bar, pieces as p, Act as Notch};
use crate::settings as cfg;
use crate::theme;
use crate::ui::{self, tween, Align, Color, Edges, Element, Font, FontWeight, Radius, Screen, ScrollDir, Style};

/// Side of a workspace, of the mark under the current one and of an icon.
const CELL: f32 = 28.0;
const MARK: f32 = 24.0;
const ICON: f32 = 18.0;
const GHOST: f32 = 17.0;
const PAD: f32 = 4.0;
/// The dot of an app that asks for attention, on its icon.
const DOT: f32 = 8.0;
/// The ring of a workspace, its line and the dot of the busy ones.
const RING: (f32, f32) = (14.0, 1.5);
const BUSY: f32 = 5.5;
/// `Look::Dots`: an empty one and a busy one.
const DOTS: (f32, f32) = (4.0, 8.0);
/// The line of the current one: how long and how thick.
const LINE: (f32, f32) = (14.0, 3.0);
/// Most workspaces at once; the rest come in pages.
const PAGE: usize = 10;
/// One step of the wheel or the touchpad at most this often, like GNOME.
const STEP: Duration = Duration::from_millis(150);

/// What each workspace shows (`workspaces.style`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// A ring, with a dot in it in the busy ones.
    Circles,
    Dots,
    Numbers,
    Kanji,
    /// The last used app: one glyph in the color of the text.
    Glyphs,
    /// Its own icon, on the background of the busy ones.
    Icons,
}

impl Look {
    pub fn parse(name: &str) -> Self {
        match name {
            "dots" => Self::Dots,
            "numbers" => Self::Numbers,
            "kanji" => Self::Kanji,
            "glyphs" => Self::Glyphs,
            "icons" => Self::Icons,
            _ => Self::Circles,
        }
    }
    pub fn of(s: &cfg::Settings) -> Self {
        Self::parse(&s.s("workspaces.style"))
    }
    fn now() -> Self {
        cfg::with(Self::of)
    }
}

/// How the current one is told apart (`workspaces.current`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The ghost, in the place of what it shows.
    Ghost,
    /// What it shows, on the accent.
    Fill,
    /// A line of the accent beside it.
    Line,
}

impl Mark {
    pub fn parse(name: &str) -> Self {
        match name {
            "fill" => Self::Fill,
            "line" => Self::Line,
            _ => Self::Ghost,
        }
    }
    pub fn of(s: &cfg::Settings) -> Self {
        Self::parse(&s.s("workspaces.current"))
    }
}

#[derive(Default)]
pub struct Model {
    stepped: Option<Instant>,
    /// Last icon and glyph of each workspace: they fade out once the app is
    /// gone.
    icons: HashMap<i64, String>,
    glyphs: HashMap<i64, Glyph>,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// On the bar of this output.
    Scroll(ScrollDir, String),
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Scroll(dir, out) => {
            let m = &mut st.notch.bar.ws;
            let now = Instant::now();
            if m.stepped.is_some_and(|t| now.duration_since(t) < STEP) {
                return Vec::new();
            }
            m.stepped = Some(now);
            let up = dir == ScrollDir::Up;
            let wm = st.topic("wm");
            let to = if wm["monitors"][&out].is_null() {
                if up { "prev" } else { "next" }.to_owned()
            } else {
                // The one of this monitor, wherever the user is.
                let (active, own) = own_workspaces(wm, &out);
                let to = active + if up { -1 } else { 1 };
                if !own.contains(&to) {
                    return Vec::new();
                }
                to.to_string()
            };
            vec![Msg::Run(vec!["workspace".into(), to])]
        }
    }
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    match (name, Look::now()) {
        ("wm" | "wsicons", Look::Icons) => {
            let icons: Vec<(i64, String)> =
                json_list(st.topic("wm"), "workspaces").iter().filter_map(|w| Some((id(w), icon(st, w)?))).collect();
            st.notch.bar.ws.icons.extend(icons);
        }
        ("wm", Look::Glyphs) => {
            let glyphs: Vec<(i64, Glyph)> =
                json_list(st.topic("wm"), "workspaces").iter().filter_map(|w| Some((id(w), glyph(w)?))).collect();
            st.notch.bar.ws.glyphs.extend(glyphs);
        }
        _ => {}
    }
    Vec::new()
}

fn id(w: &Value) -> i64 {
    json_f64(w, "id") as i64
}
fn busy(w: &Value) -> bool {
    json_f64(w, "windows") > 0.0
}
fn icon(st: &State, w: &Value) -> Option<String> {
    workspace_icon(st, w, ICON, k::text())
}
fn glyph(w: &Value) -> Option<Glyph> {
    workspace_app(w).map(|a| app_glyphs::of(json_str(a, "class"), json_str(a, "instance")))
}

/// Workspaces that fit before the notch, next to the two round buttons.
fn room(screen: Screen) -> usize {
    let (length, notch) = if bar::upright() { (screen.height, super::side::LEAST) } else { (screen.width, bar::CLOSED.0) };
    let side = (length as f32 - notch - bar::AROUND) / 2.0;
    let buttons = 2.0 * (super::bar::PILL + super::bar::GAP) + super::bar::GAP;
    (((side - buttons - 2.0 * PAD) / ui::whole(CELL)).floor().max(1.0) as usize).min(PAGE)
}

/// The ones on screen: without room, the empty ones far from the current
/// one go first; if they still don't fit, its page.
fn shown(st: &State, room: usize) -> (Vec<&Value>, bool) {
    let (active, _) = here(st);
    let mut list = shown_workspaces(st, 0);
    if list.len() > room && room < PAGE {
        list = shown_workspaces(st, list.len() - room);
    }
    let paged = list.len() > room;
    let at = list.iter().position(|w| id(w) == active).unwrap_or(0);
    (list.chunks(room).nth(at / room).map(<[_]>::to_vec).unwrap_or_default(), paged)
}

/// A workspace as it is right now.
#[derive(Clone, Copy)]
struct Spot<'a> {
    w: &'a Value,
    active: bool,
    /// How much it is busy.
    fill: f32,
    /// How much of its cell it takes: less while it comes or goes.
    here: f32,
}

/// Where the cells begin and, last, where they end, in cells.
fn edges(spots: &[Spot]) -> Vec<f32> {
    let mut at = 0.0;
    std::iter::once(0.0)
        .chain(spots.iter().map(|s| {
            at += s.here;
            at
        }))
        .collect()
}

/// How much of the cell from `l` to `r` the mark covers, from `a` to `b`.
fn covered((l, r): (f32, f32), a: f32, b: f32) -> f32 {
    if r <= l {
        return 0.0;
    }
    ((b.min(r) - a.max(l)) / (r - l)).clamp(0.0, 1.0)
}

/// The pill (None = nothing to show yet).
pub fn view(st: &State, screen: Screen) -> Option<Element<Msg>> {
    let (list, paged) = shown(st, room(screen));
    let (active, _) = here(st);
    let at = list.iter().position(|w| id(w) == active)?;
    let (look, mark, wheel) = cfg::with(|s| (Look::of(s), Mark::of(s), s.b("workspaces.wheel")));

    // Every glide is asked for on every view, also the ones of workspaces
    // that are gone: one left halfway would keep the bar awake.
    let glide = |what: &str, to: f32, ms: u32| tween::value(&bar::slot(&format!("ws-{what}")), to, ms);
    let yes = |b: bool| f32::from(u8::from(b));
    // What is on its way out may not be a workspace anymore.
    let gone: Vec<Value> = (1..=PAGE).map(|n| json!({"id": n, "windows": 0})).collect();
    let mut spots = Vec::with_capacity(PAGE);
    for (n, gone) in (1..).zip(&gone) {
        let on = list.iter().find(|w| id(w) == n);
        let fill = glide(&n.to_string(), yes(on.is_some_and(|w| busy(w))), 160);
        // Another page takes its place at once.
        let here = glide(&format!("here-{n}"), yes(on.is_some()), if paged { 0 } else { k::MS });
        if here > 0.0 {
            let known = || json_list(st.topic("wm"), "workspaces").iter().find(|w| id(w) == n);
            spots.push(Spot { w: on.copied().or_else(known).unwrap_or(gone), active: n == active, fill, here });
        }
    }
    let rest = list.iter().filter(|w| !(1..=PAGE as i64).contains(&id(w)));
    spots.extend(rest.map(|w| Spot { w, active: id(w) == active, fill: yes(busy(w)), here: 1.0 }));
    // The two edges of the mark: the one ahead gets there first. On glass it is the lens.
    let lens = if theme::is_glass() {
        k::Lens::at(&bar::slot("ws-lens"), at)
    } else {
        let (a, b) = (glide("lead", at as f32, 120), glide("trail", at as f32, 260));
        k::Lens { ends: (a.min(b), a.max(b)), up: 0.0 }
    };

    let used = glide("used", yes(in_use(st)), k::MS);
    let pill = pill(st, &spots, (look, mark), lens, used, bar::upright(), |s, e| button(st, s, look, e)).key(bar::key("workspaces"));
    let out = bar::output();
    Some(if wheel { pill.on_scroll(move |d| Msg::Notch(Notch::Bar(super::bar::Act::Ws(Act::Scroll(d, out.clone()))))) } else { pill })
}

/// The user is on the monitor of this bar: with several, each has its current
/// one, and the accent is whole only where the keyboard is.
fn in_use(st: &State) -> bool {
    let wm = st.topic("wm");
    wm["monitors"][bar::output().as_str()]["active"].as_i64().is_none_or(|on| on == json_f64(wm, "active") as i64)
}

/// The mark under the current one and what is read on it, on the monitor that
/// is `used` or on another: there it is something that is on.
fn marked(used: f32, mark: Mark) -> (Color, Color) {
    match mark {
        _ if used >= 1.0 => (k::accent(), k::on_accent()),
        // As thin as it is, a soft one is not seen.
        Mark::Line => (k::accent_glyph().mix(k::text3(), used), k::on_accent()),
        _ => (k::accent().mix(p::on_soft().0, used), k::on_accent().mix(p::on_ink(), used)),
    }
}

/// `spots` one after another, with the mark from `from` to `to` (in cells);
/// `with` makes each what it is on the bar.
#[expect(clippy::too_many_arguments)]
fn pill<'a>(
    st: &State,
    spots: &[Spot<'a>],
    (look, mark): (Look, Mark),
    lens: k::Lens,
    used: f32,
    up: bool,
    with: impl Fn(&Spot<'a>, Element<Msg>) -> Element<Msg>,
) -> Element<Msg> {
    let edges = edges(spots);
    let total = edges.last().copied().unwrap_or(0.0);
    // One that is still coming has no room for all of it yet.
    let to = (lens.ends.1 + 1.0).min(total);
    let from = lens.ends.0.min(to - 0.5).max(0.0);
    // As the cells are drawn, or the mark is not on its own.
    let step = ui::whole(CELL);
    let line = |e: Vec<Element<Msg>>| if up { ui::column(e) } else { ui::row(e) };
    let along = |s: &mut Style, length: f32, across: f32| (s.width, s.height) = if up { (Some(across), Some(length)) } else { (Some(length), Some(across)) };

    // Only the icons need it, the others say it by themselves.
    let trail = (look == Look::Icons).then(|| {
        let fills: Vec<f32> = spots.iter().map(|s| s.fill * s.here).collect();
        line((0..spots.len()).map(|i| run(&fills, i, up).with(|s| along(s, step * spots[i].here, CELL))).collect())
    });
    let (size, thick) = if mark == Mark::Line { LINE } else { (MARK, MARK) };
    let (fill, ink) = marked(used, mark);
    // The lens is clear on its way: what it is about to say is read on the glass.
    let down = if lens.up > 0.0 { settled(1.0 - lens.up) } else { 1.0 };
    let ghost = (mark == Mark::Ghost).then(|| k::glyph(super::frame::GHOST, GHOST).expand(true).with(|s| s.color = Some(ink.mix(k::text(), down))));
    let drop = (theme::is_glass() && mark != Mark::Line).then(|| drop(lens, (from * step, to * step), total * step, step - size, up).with(|s| s.opacity = used));
    // The line is below what it is about, or on the side of the screen's edge.
    let across = match mark {
        Mark::Line if !up => Align::End,
        Mark::Line if bar::window() == "bar_right" => Align::End,
        Mark::Line => Align::Start,
        _ => Align::Center,
    };
    let (halign, valign) = if up { (across, Align::Start) } else { (Align::Start, across) };
    let under = ui::row(ghost.into_iter().collect()).halign(halign).valign(valign).with(|s| {
        along(s, (to - from) * step - (step - size), thick);
        let at = from * step + (step - size) / 2.0;
        if up { s.margin.top = at } else { s.margin.left = at }
        s.radius = Radius::all((thick / 2.0).min(8.0));
        s.background = Some(if drop.is_some() { bar::part(p::on_soft().0, 1.0 - used) } else { fill });
    });
    let cells = spots.iter().zip(edges.windows(2)).map(|(s, e)| {
        let on = covered((e[0], e[1]), from, to);
        // A number that is half under it is not half of each ink: it is the one of where most of it is.
        let on = if theme::is_glass() { ((on - 0.5) / 0.2 + 0.5).clamp(0.0, 1.0) } else { on };
        let on = on * if mark == Mark::Fill { down } else { 1.0 };
        let face = face(st, s, look, mark, on, ink).with(|c| {
            along(c, step * s.here, CELL);
            // Half of its cell is enough for what it shows.
            c.opacity = (2.0 * s.here - 1.0).clamp(0.0, 1.0);
        });
        with(s, face)
    });
    let cells = line(cells.collect());
    ui::overlay(trail.into_iter().chain(drop).chain([under, cells]).collect()).with(|s| {
        along(s, total * step + 2.0 * ui::whole(PAD), bar::PILL);
        s.padding = Edges::all(PAD);
        s.radius = Radius::all(super::bar::PILL / 2.0);
        s.background = (!theme::is_glass()).then(k::bg);
    })
}

/// How much of the ink that goes on the accent a number has on a lens that is `full` of its gel
/// (0 lifted, 1 down): it goes from one to the other in a moment, and where it reads as well in
/// both. That depends on the accent: half of each is no more than the color of the gel.
fn settled(full: f32) -> f32 {
    let (dark, light) = theme::BODY;
    let body = Color::hex(if theme::is_light() { light } else { dark }).mix(k::bg(), 0.5);
    let under = theme::notch_gel().mix(body, 1.0 - CLEARS + CLEARS * full);
    let better = theme::contrast(k::on_accent(), under) / theme::contrast(k::text2(), under);
    (better.ln() as f32 / 0.16 + 0.5).clamp(0.0, 1.0)
}

/// How much of its accent a mark on its way lets go of.
const CLEARS: f32 = 0.75;

/// What marks the current one on glass, from `a` to `b` in a line of cells `long`: a drop of
/// the accent, `gap` shorter than its cells, as `k::choices` has it.
fn drop(lens: k::Lens, (a, b): (f32, f32), long: f32, gap: f32, up: bool) -> Element<Msg> {
    const LIFT: f32 = k::Lens::LIFT;
    let (color, light) = (theme::notch_gel(), theme::is_light());
    let lift = LIFT * lens.up;
    let thin = lens.thin() * MARK;
    // Along the bar and across it, from the corner of its picture.
    let along = (a + gap / 2.0 + LIFT - lift, b - gap / 2.0 + LIFT + lift);
    let across = (LIFT - lift + thin, LIFT + MARK + lift - thin);
    let round = (across.1 - across.0) / 2.0;
    let of = |v: f32| (v * 64.0).round() as i32;
    let gen = super::widgets::draw::gen(("ws-drop", [along.0, along.1, across.0, across.1, lens.up * 8.0].map(of), of(long), up, color, light));
    let picture = ui::canvas(gen, move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        // Each way at its own: on whole pixels one is a bit off, and along the bar it adds up.
        let (w, h) = (w as f32, h as f32);
        let (wide, far) = if up { (w, h) } else { (h, w) };
        let (scale, step) = (wide / (MARK + 2.0 * LIFT), far / (long + 2.0 * LIFT));
        let (across, along) = ((across.0 * scale, across.1 * scale), (along.0 * step, along.1 * step));
        let (x, y) = if up { (across, along) } else { (along, across) };
        k::drop_of_gel(&mut pm, (x.0, y.0, x.1, y.1), round * scale, scale, color, 1.0 - CLEARS * lens.up, light)?;
        if lens.up > 0.0 {
            // On its way it is clear, and it is its outline that shows it.
            use ui::glass::piece::{on, Cast, Look, Piece};
            let veil = Color::hex(0xffffff).alpha(if light { 0.34 } else { 0.10 });
            let edge = Piece::new(ui::RectF::new(x.0, y.0, x.1 - x.0, y.1 - y.0), Radius::all(round * scale), Look::of(Cast::Pill, veil, light), scale);
            on(&mut pm, &Piece { there: lens.up, ..edge });
        }
        Some(pm)
    });
    // It goes past the cells, where the pill has its air.
    let past = (CELL - MARK) / 2.0 - LIFT;
    picture.with(|s| s.margin = if up { Edges::vh(-LIFT, past) } else { Edges::vh(past, -LIFT) })
}

/// All of its cell is the button.
fn button(st: &State, spot: &Spot, look: Look, e: Element<Msg>) -> Element<Msg> {
    let n = id(spot.w);
    let mut e = e.key(format!("notch-ws-{n}")).on_click(Msg::Run(vec!["workspace".into(), n.to_string()]));
    if !spot.active {
        let over = match (look, busy(spot.w)) {
            (Look::Icons, true) => k::common_hover(),
            // On glass a pane takes light away, and the pointer brings it.
            (Look::Icons, false) if !theme::is_glass() => k::pane(),
            _ => k::common(),
        };
        e = e.hover(Style { background: Some(over), ..Style::new() });
    }
    match workspace_tooltip(st, spot.w) {
        Some(tip) => e.tooltip(tip),
        None => e,
    }
}

/// The background of a busy workspace, joined with its busy neighbours.
fn run(fills: &[f32], i: usize, up: bool) -> Element<Msg> {
    let near = |j: Option<usize>| j.and_then(|j| fills.get(j)).copied().unwrap_or(0.0);
    let round = |f: f32| CELL / 2.0 * (1.0 - f);
    let (l, r) = (round(near(i.checked_sub(1))), round(near(Some(i + 1))));
    ui::row(vec![]).with(|s| {
        s.radius = if up { Radius { tl: l, tr: l, br: r, bl: r } } else { Radius { tl: l, tr: r, br: r, bl: l } };
        s.background = Some(bar::part(k::common(), fills[i]));
    })
}

fn center(e: Element<Msg>) -> Element<Msg> {
    e.halign(Align::Center).valign(Align::Center)
}

/// `v` px, or what is nearest of it on whole pixels as odd as those of
/// `inside`: a circle in the middle of another is as far from all of it.
fn centered(v: f32, inside: f32) -> f32 {
    let f = ui::scale::global().factor();
    let odd = (inside * f).round().rem_euclid(2.0);
    (((v * f - odd) / 2.0).round() * 2.0 + odd) / f
}

/// `side` px wide, in the middle of its cell.
fn round(side: f32) -> Element<Msg> {
    let side = centered(side, CELL);
    center(ui::row(vec![])).with(|s| {
        (s.width, s.height) = (Some(side), Some(side));
        s.radius = Radius::all(side / 2.0);
    })
}

/// A ring, and a dot in it as busy as it is.
fn ring(fill: f32, color: Color) -> Element<Msg> {
    let mut layers = vec![round(RING.0).with(|s| {
        s.border_width = ui::whole(RING.1);
        s.border_color = Some(color);
    })];
    if fill > 0.0 {
        layers.push(round(BUSY).with(|s| {
            s.background = Some(color);
            s.opacity = fill;
        }));
    }
    center(ui::overlay(layers))
}

const KANJI: [&str; 10] = ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"];

/// What a workspace shows, `on` = how much of the mark is under it. The ghost
/// takes its place: it is gone once half of it is covered. The accent takes
/// its color, and the line leaves it as strong as a busy one.
fn face(st: &State, spot: &Spot, look: Look, mark: Mark, on: f32, over: Color) -> Element<Msg> {
    let Spot { w, active, fill, .. } = *spot;
    let urgent = w["urgent"] == true && !active;
    let (clear, lit, strong) = match mark {
        Mark::Ghost => ((1.0 - 2.0 * on).max(0.0), 0.0, fill),
        Mark::Fill => (1.0, on, fill),
        Mark::Line => (1.0, 0.0, fill.max(on)),
    };
    // A number is read, a ring is seen.
    let red = if matches!(look, Look::Numbers | Look::Kanji | Look::Icons) { k::red() } else { bar::alarm() };
    let base = |weak: Color| if urgent { red } else { k::text().mix(weak, strong) };
    let faint = if theme::is_glass() { k::text2() } else { k::text3() };
    // On the accent, its own ink.
    let ink = |weak: Color| over.mix(base(weak), lit);
    let inked = |s: &mut Style, base: Color| {
        k::inked(s, base, lit);
        if lit > 0.0 && over != k::on_accent() {
            s.color = Some(over.mix(crate::theme::readable_text(base), lit));
        }
    };
    let written = |e: Element<Msg>| center(e).with(|s| inked(s, base(faint)));
    let number = |weight: FontWeight| written(k::label(id(w).to_string(), k::BODY, weight));
    let weight = if busy(w) || (active && mark != Mark::Ghost) { FontWeight::Bold } else { FontWeight::Medium };
    let layers = match look {
        _ if clear <= 0.0 => Vec::new(),
        Look::Circles => vec![ring(fill, ink(k::text2()))],
        Look::Dots => vec![round(DOTS.0 + (DOTS.1 - DOTS.0) * fill).with(|s| s.background = Some(ink(k::text3())))],
        Look::Numbers => vec![number(weight)],
        Look::Kanji => match usize::try_from(id(w) - 1).ok().and_then(|i| KANJI.get(i)) {
            Some(n) => vec![written(ui::text(*n).with(|s| (s.font, s.font_size) = (Some(Font::Numerals), Some(k::BODY + 1.0))))],
            None => vec![number(weight)],
        },
        Look::Glyphs => {
            let its = glyph(w).or_else(|| st.notch.bar.ws.glyphs.get(&id(w)).filter(|_| !busy(w)).copied());
            let its = its.unwrap_or_else(|| app_glyphs::of("", ""));
            let empty = (fill < 1.0).then(|| ring(0.0, ink(k::text2())).with(|s| s.opacity = 1.0 - fill));
            let app = (fill > 0.0).then(|| its.draw(ICON).with(|s| {
                inked(s, base(k::text()));
                s.opacity = fill;
            }));
            empty.into_iter().chain(app).collect()
        }
        Look::Icons => pictured(st, w, fill, urgent, |s| inked(s, if busy(w) || strong > fill { k::text() } else { faint })),
    };
    let layers = if clear < 1.0 && !layers.is_empty() { vec![ui::overlay(layers).with(|s| s.opacity = clear)] } else { layers };
    ui::overlay(layers).with(|s| {
        s.radius = Radius::all(CELL / 2.0);
        s.background = Some(Color::TRANSPARENT);
    })
}

/// The icon of its last used app, or its number.
fn pictured(st: &State, w: &Value, fill: f32, urgent: bool, inked: impl Fn(&mut Style)) -> Vec<Element<Msg>> {
    let n = id(w);
    let image = icon(st, w).or_else(|| st.notch.bar.ws.icons.get(&n).filter(|_| !busy(w) && fill > 0.0).cloned());
    let number = if image.is_some() { 1.0 - fill } else { 1.0 };
    let mut layers = Vec::new();
    if number > 0.0 {
        layers.push(center(k::label(n.to_string(), k::BODY, FontWeight::Medium)).with(|s| {
            inked(s);
            s.opacity = number;
        }));
    }
    if let Some(path) = image {
        layers.push(center(ui::image(path, false)).with(|s| {
            s.width = Some(ICON);
            s.height = Some(ICON);
            s.opacity = fill;
        }));
    }
    if urgent {
        let dot = |side: f32, color: Color, child: Vec<Element<Msg>>| {
            ui::row(child).with(|s| {
                s.width = Some(side);
                s.height = Some(side);
                s.radius = Radius::all(side / 2.0);
                s.background = Some(color);
            })
        };
        // A ring of the background sets it apart from the icon.
        let ring = dot(DOT + 4.0, k::common(), vec![dot(DOT, bar::alarm(), vec![]).with(|s| s.margin = Edges::all(2.0))]);
        layers.push(ring.halign(Align::End).valign(Align::Start));
    }
    layers
}

/// Three busy workspaces, the second the current one, and an empty one, as
/// they look with `look` and `mark`: with the apps that are open, to see one's
/// own bar in them.
pub fn sample(st: &State, look: Look, mark: Mark) -> Element<Msg> {
    let open = json_list(st.topic("wm"), "workspaces").iter().filter_map(workspace_app);
    let usual = [("org.gnome.Nautilus", "org.gnome.Nautilus"), ("firefox", "firefox"), ("org.gnome.Settings", "org.gnome.Settings")]
        .map(|(class, instance)| json!({"class": class, "instance": instance, "window": 0}));
    let mut apps: Vec<&Value> = Vec::new();
    for app in open.chain(&usual) {
        if apps.len() < 3 && apps.iter().all(|a| a["class"] != app["class"]) {
            apps.push(app);
        }
    }
    let spaces: Vec<Value> = (1..=4)
        .map(|n| match apps.get(n - 1) {
            Some(app) => json!({"id": n, "windows": 1, "apps": [app], "top": 0}),
            None => json!({"id": n, "windows": 0}),
        })
        .collect();
    let spots: Vec<Spot> = spaces.iter().map(|w| Spot { w, active: id(w) == 2, fill: f32::from(u8::from(busy(w))), here: 1.0 }).collect();
    pill(st, &spots, (look, mark), k::Lens { ends: (1.0, 1.0), up: 0.0 }, 1.0, false, |_, e| e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use crate::views::ShellApp;
    use serde_json::json;

    const WIDE: Screen = Screen { width: 2048, height: 1280 };

    const LOOKS: [(&str, Look); 6] = [
        ("circles", Look::Circles),
        ("dots", Look::Dots),
        ("numbers", Look::Numbers),
        ("kanji", Look::Kanji),
        ("glyphs", Look::Glyphs),
        ("icons", Look::Icons),
    ];

    /// `busy`: workspaces with a window, of `total`.
    fn app(total: i64, active: i64, busy: &[(i64, &str)]) -> ShellApp {
        let mut app = ShellApp::new();
        let spaces: Vec<Value> = (1..=total)
            .map(|n| {
                let apps: Vec<Value> = busy
                    .iter()
                    .filter(|(b, _)| *b == n)
                    .map(|(_, class)| json!({"class": class, "instance": class, "title": "", "window": 1}))
                    .collect();
                let top = (!apps.is_empty()).then_some(0);
                json!({"id": n, "windows": apps.len(), "apps": apps, "top": top, "urgent": n == 5})
            })
            .collect();
        app.st.topics.insert("wm", json!({"workspaces": spaces, "active": active}));
        app
    }

    fn ids(app: &ShellApp, room: usize) -> Vec<i64> {
        shown(&app.st, room).0.into_iter().map(id).collect()
    }

    #[test]
    fn a_narrow_monitor_drops_the_far_empty_ones_first() {
        assert_eq!(room(WIDE), 10);
        assert_eq!(room(Screen { width: 1200, height: 1920 }), 10);
        assert_eq!(room(Screen { width: 1080, height: 1920 }), 9);
        let narrow = room(Screen { width: 900, height: 600 });
        assert!((4..10).contains(&narrow), "{narrow}");
        let app = app(10, 2, &[(1, "kitty"), (9, "zen")]);
        assert_eq!(ids(&app, 10), (1..=10).collect::<Vec<_>>());
        assert_eq!(ids(&app, 5), [1, 2, 3, 4, 9]);
    }

    /// Two monitors, the first five on one and the rest on the other.
    fn split(active: i64, laptop: i64, external: i64, busy: &[(i64, &str)]) -> ShellApp {
        let mut app = app(10, active, busy);
        app.st.topics.get_mut("wm").unwrap()["monitors"] = json!({
            "eDP-1": {"active": laptop, "from": 1, "to": 5},
            "HDMI-1": {"active": external, "from": 6, "to": 10},
        });
        app
    }

    #[test]
    fn each_monitor_has_its_own_and_its_current_one() {
        let busy = [(1, "kitty"), (3, "zen"), (6, "teams"), (9, "obsidian")];
        let app = split(7, 3, 7, &busy);
        let on = |out: &str| bar::on_output(out, || (ids(&app, 10), here(&app.st).0));
        assert_eq!(on("eDP-1"), ((1..=5).collect(), 3));
        assert_eq!(on("HDMI-1"), ((6..=10).collect(), 7));
        // A third one has none of its own: all of them, and where the user is.
        assert_eq!(on("DP-3"), ((1..=10).collect(), 7));
        for window in [super::super::BAR, "bar_left"] {
            for (out, own, current) in [("eDP-1", 1..=5, 3), ("HDMI-1", 6..=10, 7)] {
                with(&[("workspaces.style", "numbers")]);
                tween::forget(window);
                let pill = bar::on_output(out, || bar::standing(window, || view(&app.st, WIDE).unwrap()));
                let (w, h) = ui::size_of(&pill, 999.0, 999.0);
                let long = if window == super::super::BAR { w } else { h };
                assert_eq!(long, 5.0 * ui::whole(CELL) + 8.0, "{window} {out}");
                let ink = ui::probe::Probe::new().ink(&pill, w, h);
                for n in 1..=10 {
                    assert_eq!(ui::locate(&pill, w, h, &format!("notch-ws-{n}")).is_some(), own.contains(&n), "{window} {out} {n}");
                    // The ghost is on the one it shows.
                    let read = ink.iter().any(|i| i.what == format!("text:{n}"));
                    assert_eq!(read, own.contains(&n) && n != current, "{window} {out} {n}");
                }
            }
        }
        // Without the empty ones: the busy ones of that monitor and its current one.
        with(&[("workspaces.empty", "off")]);
        assert_eq!((on("eDP-1").0, on("HDMI-1").0), (vec![1, 3], vec![6, 7, 9]));
        done();
    }

    /// The accent is whole on the monitor in use, and what is on the mark of
    /// the other one is read as well.
    #[test]
    fn only_the_monitor_in_use_has_the_whole_accent() {
        let used = |st: &State, out: &str| bar::on_output(out, || in_use(st));
        let two = split(7, 3, 7, &[(3, "zen")]);
        assert_eq!((used(&two.st, "eDP-1"), used(&two.st, "HDMI-1")), (false, true));
        // With one monitor there is nothing to tell apart.
        assert!(used(&app(5, 3, &[]).st, "eDP-1"));
        for mark in [Mark::Ghost, Mark::Fill, Mark::Line] {
            assert_eq!(marked(1.0, mark), (k::accent(), k::on_accent()), "{mark:?}");
            assert_ne!(marked(0.0, mark).0, k::accent(), "{mark:?}");
        }
        assert_eq!(marked(0.0, Mark::Ghost), (p::on_soft().0, p::on_ink()));
    }

    #[test]
    fn the_wheel_moves_the_monitor_it_is_over_and_stays_in_it() {
        let mut app = split(3, 3, 10, &[]);
        let mut step = |dir, out: &str| {
            app.st.notch.bar.ws.stepped = None;
            match update(&mut app.st, Act::Scroll(dir, out.into())).pop() {
                Some(Msg::Run(args)) => args.join(" "),
                _ => String::new(),
            }
        };
        assert_eq!(step(ScrollDir::Up, "HDMI-1"), "workspace 9");
        assert_eq!(step(ScrollDir::Down, "HDMI-1"), "");
        assert_eq!(step(ScrollDir::Down, "eDP-1"), "workspace 4");
        // One that has none of its own, as with a single monitor.
        assert_eq!(step(ScrollDir::Down, "DP-3"), "workspace next");
    }

    #[test]
    fn more_than_ten_come_in_pages() {
        let busy: Vec<(i64, &str)> = (1..=14).map(|n| (n, "kitty")).collect();
        assert_eq!(ids(&app(14, 3, &busy), 10), (1..=10).collect::<Vec<_>>());
        assert_eq!(ids(&app(14, 12, &busy), 10), (11..=14).collect::<Vec<_>>());
        // Not even the busy ones fit: the page of the current one.
        assert_eq!(ids(&app(14, 7, &busy), 4), [5, 6, 7, 8]);
    }

    #[test]
    fn the_mark_covers_the_cells_it_crosses() {
        assert_eq!(covered((2.0, 3.0), 2.0, 3.0), 1.0);
        assert_eq!(covered((1.0, 2.0), 2.0, 3.0), 0.0);
        assert_eq!(covered((3.0, 4.0), 2.25, 3.5), 0.5);
        assert_eq!(covered((2.0, 3.0), 1.0, 5.0), 1.0);
        // Half of a cell that is still coming.
        assert_eq!(covered((2.0, 2.5), 2.25, 3.25), 0.5);
        assert_eq!(covered((2.0, 2.0), 0.0, 3.0), 0.0);
    }

    #[test]
    fn the_ghost_takes_the_place_of_the_current_one() {
        let app = app(3, 2, &[(1, "kitty"), (2, "zen")]);
        let current = &app.st.topic("wm")["workspaces"][1];
        let parts = |look, mark, on: f32| {
            let e = face(&app.st, &Spot { w: current, active: true, fill: 0.0, here: 1.0 }, look, mark, on, k::on_accent());
            let ui::Kind::Overlay { children } = e.kind else { unreachable!() };
            children.len()
        };
        for look in LOOKS.map(|(_, look)| look) {
            let ghost = |on| parts(look, Mark::Ghost, on);
            assert!(ghost(0.0) > 0 && ghost(0.25) == ghost(0.0), "{look:?}");
            assert_eq!((ghost(0.5), ghost(1.0)), (0, 0), "{look:?}");
            // The other marks leave it where it is.
            for mark in [Mark::Fill, Mark::Line] {
                assert_eq!((parts(look, mark, 0.0), parts(look, mark, 1.0)), (ghost(0.0), ghost(0.0)), "{look:?} {mark:?}");
            }
        }
    }

    fn with(settings: &[(&str, &str)]) {
        let mut s = cfg::Settings::builtin();
        for (key, value) in settings {
            s.set_cli(key, value).unwrap();
        }
        cfg::install(s);
    }
    fn done() {
        cfg::install(cfg::Settings::builtin());
        tween::forget(super::super::BAR);
        tween::forget("bar_left");
    }

    /// Every look says its own thing, on top and on a side, and the clicks are
    /// the same ones and as big, whatever tells the current one apart.
    #[test]
    fn each_look_shows_what_it_says_and_keeps_its_buttons() {
        let builtin = cfg::Settings::builtin();
        assert_eq!((Look::of(&builtin), Mark::of(&builtin)), (Look::Circles, Mark::Ghost), "as it was");
        let app = app(6, 2, &[(1, "kitty"), (2, "zen"), (5, "org.telegram.desktop")]);
        for window in [super::super::BAR, "bar_left"] {
            for (name, look) in LOOKS {
                for mark in ["ghost", "fill", "line"] {
                    with(&[("workspaces.style", name), ("workspaces.current", mark)]);
                    assert_eq!(Look::now(), look);
                    tween::forget(window);
                    let (pill, step) = bar::standing(window, || (view(&app.st, WIDE).unwrap(), ui::whole(CELL)));
                    let long = 6.0 * step + 8.0;
                    let (w, h) = if window == super::super::BAR { (long, 36.0) } else { (36.0, long) };
                    let what = format!("{window} {name} {mark}");
                    assert_eq!(ui::size_of(&pill, 999.0, 999.0), (w, h), "{what}");
                    let ink = ui::probe::Probe::new().ink(&pill, w, h);
                    let read = |n: &str| ink.iter().any(|i| i.what == format!("text:{n}"));
                    // An empty one, a busy one and the current one.
                    let current = mark != "ghost";
                    let digits = (matches!(look, Look::Numbers | Look::Icons), look == Look::Numbers, look == Look::Numbers && current);
                    assert_eq!((read("3"), read("1") && look != Look::Icons, read("2") && look != Look::Icons), digits, "{what}");
                    assert_eq!((read("三"), read("一"), read("二")), (look == Look::Kanji, look == Look::Kanji, look == Look::Kanji && current), "{what}");
                    let glyph = |app| read(app_glyphs::of(app, app).nerd());
                    assert_eq!((glyph("kitty"), glyph("zen")), (look == Look::Glyphs, look == Look::Glyphs && current), "{what}");
                    assert_eq!(read(super::super::frame::GHOST), !current, "{what}");
                    for n in 1..=6 {
                        let (.., w, h) = ui::locate(&pill, w, h, &format!("notch-ws-{n}")).unwrap();
                        assert_eq!((w, h), (CELL, CELL), "{what} {n}: all of its cell is the button");
                    }
                }
            }
        }
        done();
    }

    /// An app that asks for attention is seen in every look.
    #[test]
    fn urgent_is_seen_in_every_look() {
        let app = app(6, 2, &[(5, "kitty")]);
        let urgent = json_list(app.st.topic("wm"), "workspaces")[4].clone();
        let mut calm = urgent.clone();
        calm["urgent"] = json!(false);
        for (_, look) in LOOKS {
            let shot = |w: &Value| {
                let e = face(&app.st, &Spot { w, active: false, fill: 1.0, here: 1.0 }, look, Mark::Ghost, 0.0, k::on_accent());
                let e = e.with(|s| (s.width, s.height) = (Some(CELL), Some(CELL)));
                ui::render_pixmap_scaled(e, 28, 28, ui::scale::Scale::new(1.0)).unwrap()
            };
            let reds = |w: &Value| shot(w).pixels().iter().filter(|p| p.red() > 120 && p.red() / 3 > p.green() / 2 && p.alpha() > 200).count();
            assert!(reds(&urgent) > 8, "{look:?}: {}", reds(&urgent));
            assert_eq!(reds(&calm), 0, "{look:?}");
        }
    }

    /// Without the empty ones the pill is as long as what is left, and gets
    /// there little by little with the mark always inside of it.
    #[test]
    fn the_empty_ones_come_and_go_without_a_jump() {
        with(&[("workspaces.empty", "off")]);
        let t0 = Instant::now();
        let mut app = app(10, 2, &[(1, "kitty"), (2, "zen"), (7, "obsidian")]);
        assert_eq!(ids(&app, 10), [1, 2, 7]);
        for window in [super::super::BAR, "bar_left"] {
            tween::forget(window);
            let up = window != super::super::BAR;
            let long = |app: &ShellApp, ms: u64| {
                ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
                let pill = bar::standing(window, || view(&app.st, WIDE).unwrap());
                let (w, h) = ui::size_of(&pill, 999.0, 999.0);
                if up { h } else { w }
            };
            let cells = |n: f32| n * ui::whole(CELL) + 8.0;
            app.st.topics.get_mut("wm").unwrap()["active"] = json!(2);
            assert_eq!(long(&app, 0), cells(3.0));
            // To an empty one: it was not there.
            app.st.topics.get_mut("wm").unwrap()["active"] = json!(4);
            assert_eq!(ids(&app, 10), [1, 2, 4, 7]);
            let mut was = long(&app, 1000);
            assert_eq!(was, cells(3.0), "{window}: it jumped");
            for ms in (1008..=1300).step_by(8) {
                let now = long(&app, ms);
                assert!(now >= was && now - was < CELL / 2.0, "{window} {ms}: from {was} to {now}");
                was = now;
            }
            assert_eq!(was, cells(4.0));
            assert!(!tween::moving(window), "{window}: at rest");
            // And back: it goes the same way.
            app.st.topics.get_mut("wm").unwrap()["active"] = json!(1);
            assert_eq!(long(&app, 2000), cells(4.0));
            assert!(long(&app, 2080) < cells(4.0) && long(&app, 2080) > cells(3.0));
            assert_eq!((long(&app, 2300), tween::moving(window)), (cells(3.0), false));
            // Measured at rest it is already as it will be.
            app.st.topics.get_mut("wm").unwrap()["active"] = json!(9);
            assert_eq!(tween::at_rest(|| long(&app, 3000)), cells(4.0));
        }
        ui::transition::set_now(None);
        done();
    }

    /// GNOME takes away the last empty one: what is no workspace anymore goes
    /// like the rest.
    #[test]
    fn one_that_is_gone_for_good_leaves_little_by_little() {
        let t0 = Instant::now();
        let window = super::super::BAR;
        tween::forget(window);
        let long = |app: &ShellApp, ms: u64| {
            ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
            ui::size_of(&view(&app.st, WIDE).unwrap(), 999.0, 999.0).0
        };
        let all = long(&app(5, 1, &[(1, "kitty")]), 0);
        let less = app(4, 1, &[(1, "kitty")]);
        assert_eq!(long(&less, 1000), all);
        assert_eq!(long(&less, 1300), all - ui::whole(CELL));
        ui::transition::set_now(None);
        done();
    }

    #[test]
    fn the_wheel_can_be_left_out() {
        let app = app(3, 1, &[]);
        for (wheel, on) in [("on", true), ("off", false)] {
            with(&[("workspaces.wheel", wheel)]);
            assert_eq!(view(&app.st, WIDE).unwrap().on_scroll.is_some(), on);
        }
        done();
    }

    #[test]
    fn the_dot_is_in_the_very_middle_at_any_scale() {
        for factor in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 5.0 / 3.0, 1.75, 2.0] {
            ui::scale::viewing(ui::scale::Scale::output(factor), || {
                let px = |v: f32| (v * factor).round() as i32;
                let (cell, ring, dot) = (px(CELL), px(centered(RING.0, CELL)), px(centered(BUSY, CELL)));
                assert_eq!(((cell - ring) % 2, (ring - dot) % 2), (0, 0), "{factor}: {dot} in {ring} in {cell}");
                // It reads as one: a line, air and a dot.
                let air = (ring - dot) / 2 - px(RING.1);
                assert!(air >= px(1.5) && dot >= px(5.0), "{factor}: {dot} in {ring} leaves {air}");
            });
        }
    }

    #[test]
    fn a_burst_of_scroll_is_one_step() {
        let mut app = app(10, 2, &[]);
        let step = |app: &mut ShellApp| update(&mut app.st, Act::Scroll(ScrollDir::Down, String::new())).len();
        assert_eq!((step(&mut app), step(&mut app)), (1, 0));
        app.st.notch.bar.ws.stepped = Instant::now().checked_sub(STEP);
        assert_eq!(step(&mut app), 1);
    }

    /// Every look with every mark, on top and on the left, in the four
    /// themes: `OUT=… scripts/dev/cargo-prueba test --lib workspace_sheet -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn workspace_sheet() {
        let out = std::path::PathBuf::from(std::env::var("OUT").unwrap());
        let dir = out.join("iconos");
        std::fs::create_dir_all(&dir).unwrap();
        let busy = [(1, "kitty"), (2, "firefox"), (3, "code"), (4, "obsidian"), (5, "spotify"), (7, "steam")];
        for (theme_, light) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
            theme::set(theme_);
            for (factor, name) in [(1.0, "1x"), (4.0 / 3.0, "4-3")] {
                for (palette, of) in [("nosbar", theme::Palette::Nosbar), ("midnight", theme::Palette::Midnight)] {
                    theme::scoped_palette(Some(of));
                    let scale = ui::scale::Scale::output(factor);
                    let sheet = ui::scale::viewing(scale, || {
                        let mut app = app(8, 2, &busy);
                        let px = scale.px(ICON).round() as u32;
                        let icons: serde_json::Map<String, Value> = busy
                            .iter()
                            .map(|(_, class)| {
                                let (_, path) = crate::services::wsicons::draw_now(class, class, px, None, &dir);
                                (crate::services::wsicons::key(class, px, None), path.into())
                            })
                            .collect();
                        app.st.topics.insert("wsicons", json!({"names": {}, "icons": icons}));
                        let all = |look: &str, mark: &str, window: &'static str| {
                            with(&[("workspaces.style", look), ("workspaces.current", mark), ("notch.palette", palette)]);
                            tween::forget(window);
                            bar::standing(window, || view(&app.st, WIDE).unwrap()).halign(Align::Start).valign(Align::Start)
                        };
                        let marks = ["ghost", "fill", "line"];
                        let top = marks.map(|m| ui::column(LOOKS.iter().map(|(l, _)| all(l, m, super::super::BAR)).collect()).spacing(8.0));
                        let side = marks.map(|m| ui::row(LOOKS.iter().map(|(l, _)| all(l, m, "bar_left")).collect()).spacing(8.0));
                        let half = |e: [Element<Msg>; 3]| ui::row(e.into()).spacing(24.0);
                        ui::column(vec![half(top), half(side)]).spacing(24.0).with(|s| {
                            s.padding = Edges::all(24.0);
                            s.background = Some(k::pane());
                            s.font = Some(Font::Condensed);
                            s.font_size = Some(k::BODY);
                            s.color = Some(k::text());
                        })
                    });
                    let (w, h) = ui::size_of(&sheet, 4000.0, 4000.0);
                    let file = out.join(format!("hoja-{palette}-{light}-{name}.png"));
                    ui::render_to_png_scaled(sheet, w.ceil() as u32, h.ceil() as u32, scale, None, &file).unwrap();
                }
            }
        }
        theme::scoped_palette(None);
        theme::set(Theme::Dark);
        done();
    }

    #[test]
    #[ignore = "writes review PNGs"]
    fn workspace_pill_shots() {
        with(&[
            ("workspaces.style", std::env::var("ESTILO").as_deref().unwrap_or("circles")),
            ("workspaces.current", std::env::var("ACTUAL").as_deref().unwrap_or("ghost")),
        ]);
        let out = std::path::PathBuf::from(std::env::var("OUT").unwrap());
        let dir = out.join("iconos");
        std::fs::create_dir_all(&dir).unwrap();
        for (theme_, tag) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
            theme::set(theme_);
            for scale in [1.25, 1.6] {
                let scale = ui::scale::Scale::new(scale);
                let mut rows = Vec::new();
                for (active, busy) in [
                    (2, &[(1, "kitty"), (2, "zen"), (5, "org.telegram.desktop")][..]),
                    (4, &[(1, "kitty"), (2, "zen"), (3, "obsidian"), (5, "org.gnome.Nautilus"), (6, "org.gnome.Calculator")][..]),
                    (3, &[(3, "sin-icono"), (7, "code")][..]),
                ] {
                    let mut app = app(10, active, busy);
                    let mut icons = serde_json::Map::new();
                    for (_, class) in busy {
                        let px = scale.px(ICON).round() as u32;
                        let (_, path) = crate::services::wsicons::draw_now(class, class, px, None, &dir);
                        let at = crate::ui::scale::global().px(ICON).round() as u32;
                        icons.insert(crate::services::wsicons::key(class, at, None), path.into());
                    }
                    app.st.topics.insert("wsicons", json!({"names": {}, "icons": icons}));
                    tween::forget(super::super::BAR);
                    rows.push(view(&app.st, WIDE).unwrap().halign(Align::Start));
                }
                let bg = if theme::is_light() { 0xb9c4d6 } else { 0x3c6b57 };
                let el = ui::column(rows).spacing(8.0).with(|s| {
                    s.padding = Edges::all(12.0);
                    s.background = Some(Color::hex(bg));
                    s.font = Some(ui::Font::Condensed);
                    s.font_size = Some(k::BODY);
                    s.color = Some(k::text());
                });
                let px = (scale.px(100.0)).round() as u32;
                ui::render_to_png_scaled(el, 312, 148, scale, None, &out.join(format!("pildora-{tag}-{px}.png"))).unwrap();
            }
        }
        theme::set(Theme::Dark);
    }
}
