//! The screen in the controls' popup: brightness, night light, resolution,
//! refresh rate and scale of a monitor. Where it is and which one is first
//! is Ajustes'.

use serde_json::Value;

use super::super::super::{Msg, State};
use super::super::bar;
use super::super::kit::{self as k, g, ic};
use super::super::pieces::{self as p, size, Is, Over};
use super::{act, boxes, check, gap, listed, loose, options, says, slot, stack, step, Act, Card, Level, Slot, GAP, INSET, INSIDE, LEVEL, POP};
use crate::settings::{tr, Val};
use crate::ui::{self, tween, Align, Element, Fill, FontWeight, Radius, Style};
use crate::views::settings::natural_width;

/// Resolutions on screen before the list scrolls.
const SEEN: usize = 5;
/// One of a few, side by side, and the air at the sides of its text.
const CELL: f32 = size::MAIN;
const AIR: f32 = 5.0;
/// How far the cards of the monitor chosen are from their place: ±1 at the
/// start, from the side it is on.
const TURN: &str = "notch_pop/monitor";
const TURN_BY: f32 = 24.0;
/// They are never gone: the old ones just left.
const TURN_FADE: f32 = 0.6;

fn outputs(st: &State) -> Vec<&Value> {
    k::items(&st.topic("outputs")["outputs"]).iter().filter(|o| k::vbool(o, "enabled")).collect()
}
/// The one chosen here, else the one the popup is on.
fn output(st: &State) -> Option<&Value> {
    let list = outputs(st);
    let named = |name: &str| list.iter().find(|o| o["name"] == name);
    let m = &st.notch.pop_controls;
    let here = m.output.as_deref().and_then(named).or_else(|| named(&st.notch.pop_out));
    here.or_else(|| list.iter().find(|o| k::vbool(o, "primary"))).or(list.first()).copied()
}

fn hertz(r: f64) -> String {
    if (r - r.round()).abs() < 0.05 { format!("{r:.0} Hz") } else { format!("{r:.2} Hz") }
}
fn times(res: &str) -> String {
    res.replace('x', " × ")
}
fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}

/// To the monitor `name`.
pub fn turn(st: &State, name: &str) {
    let place = |name: &str| outputs(st).iter().position(|o| o["name"] == name);
    let (was, is) = (output(st).and_then(|o| place(k::vstr(o, "name"))), place(name));
    if was != is {
        tween::glide(TURN, if is > was { 1.0 } else { -1.0 }, 0.0, k::MS);
    }
}

/// What the row that leads here says.
pub fn summary(st: &State) -> Option<String> {
    match output(st) {
        Some(o) => Some(o["rate"].as_f64().map_or_else(|| times(k::vstr(o, "mode")), hertz)),
        None => Some(k::vstr(st.topic("display"), "current").to_owned()).filter(|c| !c.is_empty()),
    }
}

/// A card and its height.
type Tall = (f32, Element<Msg>);

fn own(name: &'static str, card: Option<Tall>) -> Slot {
    slot(name, card.map(|(h, e)| (h, Card::Own(e.into()))))
}

pub fn slots(st: &State) -> Vec<Slot> {
    let wrong = st.topic("outputs")["error"].as_str().filter(|e| !e.is_empty()).map(|e| {
        let text = k::label(e, size::SMALL, FontWeight::Bold).valign(Align::Center).tooltip(e).with(|s| s.color = Some(k::red()));
        (k::CONTROL, k::card(text, 0.0).with(|s| s.padding = ui::Edges::vh(0.0, size::ENDS)))
    });
    let list = outputs(st);
    let now = output(st);
    let monitors = (list.len() > 1).then(|| {
        let cells = list.iter().map(|o| {
            let name = k::vstr(o, "name");
            (name.into(), now.is_some_and(|n| n["name"] == name), act(Act::Output(name.into())), format!("controls-output-{name}"))
        });
        let (tall, cells) = grid("output", cells.collect());
        (tall, k::card(cells, INSET))
    });
    let mut light = Vec::new();
    if super::percent(st, Level::Brightness).is_some() {
        light.push(super::level_row(st, Level::Brightness, Over::Card));
    }
    if st.topic("nightlight")["available"] != false {
        light.push(night(st));
    }
    let light = (!light.is_empty()).then(|| (super::holds(stack(light.len(), LEVEL)), boxes(light)));
    let far = tween::value(TURN, 0.0, k::MS);
    let modes = now.map_or_else(|| modes(st.topic("display")), monitor).map(|(name, card)| {
        let turned = card.map(|(h, e)| {
            let e = e.with(|s| {
                (s.margin.left, s.margin.right) = (far * TURN_BY, -far * TURN_BY);
                s.opacity = 1.0 - TURN_FADE * far.abs();
            });
            (h, k::card(e, INSET).clipped())
        });
        own(name, turned)
    });
    [own("error", wrong), own("monitors", monitors), own("light", light)].into_iter().chain(modes).collect()
}

/// The countdown of a change that may leave no picture.
pub fn keep(st: &State) -> Slot {
    let left = st.topic("outputs")["pending"].as_object().map(|p| p["seconds"].as_f64().unwrap_or(0.0));
    own("keep", left.map(|s| (size::MAIN, answers(s))))
}

fn answers(left: f64) -> Element<Msg> {
    let one = |is: Is, text: &str, word: &str| loose(p::named(Over::Window, is, None, text, run(&["outputs", word])));
    let back = one(Is::Plain, &format!("{} {left:.0}", tr("Revertir", "Revert")), "revert");
    let keep = one(Is::Main, tr("Conservar", "Keep"), "confirm");
    ui::row(vec![back.key("controls-revert"), keep.key("controls-keep")]).spacing(GAP).homogeneous(true)
}

fn night(st: &State) -> Element<Msg> {
    let on = k::vbool(st.topic("nightlight"), "active");
    let msg = Msg::Setting("display.night_light", Val::Str(if on { "off" } else { "on" }.into()));
    switched(ic::NIGHT_LIGHT, tr("Luz nocturna", "Night light"), ("notch_pop/night", on), msg).key("controls-night")
}
/// A row with its glyph and its switch.
fn switched(icon: &str, text: &str, (glide, on): (&str, bool), msg: Msg) -> Element<Msg> {
    p::boxed(Over::Card, Is::Plain, LEVEL, says(icon, text, vec![p::switch(glide, on, true)], false), msg)
}

/// The modes of a monitor, and what this one lets choose.
fn monitor(o: &Value) -> [(&'static str, Option<Tall>); 3] {
    let name = k::vstr(o, "name");
    let mode = k::vstr(o, "mode");
    let list = k::items(&o["resolutions"]);
    let rows: Vec<_> = list
        .iter()
        .map(|r| {
            let res = k::vstr(r, "res");
            (res.to_owned(), res == mode, run(&["outputs", "mode", name, res]))
        })
        .collect();
    let numbers = |v: &Value| k::items(v).iter().filter_map(Value::as_f64).collect::<Vec<_>>();
    let rates = list.iter().find(|r| r["res"] == mode).map(|r| numbers(&r["rates"])).unwrap_or_default();
    let rate = (rates.len() > 1).then(|| {
        let now = k::vnum(o, "rate");
        let cells = rates.iter().map(|r| {
            let msg = run(&["outputs", "rate", name, &format!("{r:.2}")]);
            (hertz(*r), (r - now).abs() < 0.05, msg, format!("controls-rate-{r}"))
        });
        grid(&format!("rate-{name}"), cells.collect())
    });
    let scales = numbers(&o["scales"]);
    let scale = (scales.len() > 1 && !k::vbool(o, "sink")).then(|| {
        let now = o["scale"].as_f64().unwrap_or(1.0);
        let cells = scales.iter().map(|s| {
            let text = format!("{s:.2}");
            let text = format!("{}×", text.trim_end_matches('0').trim_end_matches('.'));
            (text, (s - now).abs() < 0.01, run(&["outputs", "scale", name, &s.to_string()]), format!("controls-scale-{s}"))
        });
        grid(&format!("scale-{name}"), cells.collect())
    });
    [("resolution", resolutions(name, rows)), ("rate", rate), ("scale", scale)]
}

/// Without that service: the modes of `services/display.rs`, and in a
/// virtual machine the size of its window.
fn modes(d: &Value) -> [(&'static str, Option<Tall>); 3] {
    let ready = d["ready"] != false;
    let rows = k::items(&d["modes"]).iter().map(|m| {
        let msg = if ready { run(&["display", "set", k::vstr(d, "output"), k::vstr(m, "name")]) } else { Msg::Many(Vec::new()) };
        (k::vstr(m, "res").replace(" × ", "x"), k::vbool(m, "current"), msg)
    });
    let fit = k::vbool(&d["auto"], "available").then(|| {
        let on = k::vbool(&d["auto"], "enabled");
        let row = switched(g::FRAME_CORNERS, tr("Ajustar a la ventana", "Fit to window"), ("notch_pop/fit", on), run(&["display", "auto-toggle"]));
        (super::holds(ui::whole(LEVEL)), row.key("controls-fit"))
    });
    [("resolution", resolutions("", rows.collect())), ("rate", None), ("fit", fit)]
}

/// `list`: (`WxH`, in use, its message), of the monitor `name`. This and
/// `grid` give what goes on a card, and how tall that card is.
fn resolutions(name: &str, list: Vec<(String, bool, Msg)>) -> Option<Tall> {
    let n = list.len();
    let shown = n.min(SEEN);
    let at = list.iter().position(|r| r.1);
    let face = |i: usize, lit: bool| {
        // The shape of the screen, to scale.
        let res = &list[i].0;
        let (w, h) = res.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))).unwrap_or((16.0, 10.0));
        let tall = (20.0 * h / w.max(1.0)).round().clamp(6.0, 18.0);
        let ink = if lit { k::on_row() } else { p::dim_raised() };
        let shape = if crate::theme::is_glass() {
            // A mark, that has the ink of where it is.
            bar::mark(vec![bar::Blot { at: (0.0, 0.0), size: (20.0, tall), r: 3.0, much: 1.0, line: 2.0 }], (20.0, tall), false, ink).valign(Align::Center)
        } else {
            ui::row(vec![]).valign(Align::Center).with(|s| {
                (s.width, s.height) = (Some(20.0), Some(tall));
                s.radius = Radius::all(3.0);
                s.border_width = 2.0;
                s.border_color = Some(ink);
            })
        };
        let weight = if lit { FontWeight::Bold } else { FontWeight::Medium };
        let text = k::label(times(res), size::NAME, weight).valign(Align::Center).expand(true);
        [shape, text].into_iter().chain((at == Some(i)).then(check)).collect()
    };
    let does = |i: usize| {
        let (res, on, msg) = &list[i];
        (format!("controls-res-{res}"), if *on { Msg::Many(Vec::new()) } else { msg.clone() })
    };
    // The bar of what scrolls takes its part.
    let wide = if n > SEEN { INSIDE - k::PAD } else { INSIDE };
    let rows = listed(options(&format!("{POP}/mark/res-{name}"), (n, at), Over::Card, wide, face, does));
    let tall = shown as f32 * step() - ui::whole(size::ROWS);
    (n > 0).then(|| (super::holds(tall), if n > SEEN { k::scroll("controls-modes", rows).expand(true) } else { rows }))
}

/// One of a few: (its text, in use, its message, its key).
type Cell = (String, bool, Msg, String);

/// The one in use is on the accent, unless its box is not `still` there.
fn cell((text, on, msg, key): Cell, still: bool) -> Element<Msg> {
    let is = if on && still { Is::Chosen(1.0) } else { Is::Plain };
    let e = p::faced(Over::Card, is, face(&text), msg).key(key);
    let e = e.with(|s| (s.width, s.radius) = (None, Radius::all(size::CELL_R)));
    if on && still && light_glass() {
        let fill = |s: &mut Style| s.fill(k::picked());
        let mut same = Style::new();
        fill(&mut same);
        return e.with(fill).hover(same.clone()).pressed(same);
    }
    e
}
fn light_glass() -> bool {
    crate::theme::is_glass() && crate::theme::is_light()
}
fn face(text: &str) -> Element<Msg> {
    k::label(text, size::NAME, FontWeight::Bold).halign(Align::Center).valign(Align::Center)
}
/// The box of the chosen cell of `grid`. A row in use has its check too: a cell has nothing but its
/// box, and in light one shade more of gray is not told from the ones beside it.
fn one_of() -> Fill {
    if light_glass() { k::picked() } else { k::here() }
}

/// Cells in lines, as many in each as their texts leave; `id` names the glide
/// of the box.
fn grid(id: &str, cells: Vec<Cell>) -> Tall {
    let widest = cells.iter().map(|c| natural_width(face(&c.0)).0).fold(0.0, f32::max);
    let fit = ((INSIDE + GAP) / (widest + 2.0 * AIR + GAP)).floor().max(1.0) as usize;
    let columns = if cells.len() > 5 { 4 } else { cells.len() }.min(fit);
    let lines = cells.len().div_ceil(columns);
    let lay = |cells: Vec<Element<Msg>>| {
        let mut cells = cells.into_iter();
        let rows = (0..lines).map(|_| {
            let mut row: Vec<_> = cells.by_ref().take(columns).collect();
            row.resize_with(columns, || ui::row(vec![]));
            ui::row(row).spacing(GAP).homogeneous(true)
        });
        ui::column(rows.collect()).spacing(GAP)
    };
    let on = cells.iter().position(|c| c.1);
    let glide = |axis: &str, i: Option<usize>| k::mark(&format!("{POP}/mark/{id}-{axis}"), i);
    let (x, y) = (glide("x", on.map(|i| i % columns)), glide("y", on.map(|i| i / columns)));
    let still = on.is_none_or(|i| (x, y) == ((i % columns) as f32, (i / columns) as f32));
    let high = ui::whole(CELL);
    let all = (ui::whole(super::WIDTH) - 2.0 * ui::whole(INSET), stack(lines, CELL));
    let wide = (all.0 + gap()) / columns as f32 - gap();
    let moving = (!still).then(|| {
        let lit = cells.iter().map(|c| ui::row(vec![face(&c.0).expand(true)]).with(|s| s.height = Some(CELL)));
        k::passing((x * (wide + gap()), y * (high + gap())), (wide, high), all, size::CELL_R, one_of(), lay(lit.collect()))
    });
    let rows = lay(cells.into_iter().map(|c| cell(c, still)).collect());
    (super::holds(all.1), ui::overlay(std::iter::once(rows).chain(moving).collect()))
}
