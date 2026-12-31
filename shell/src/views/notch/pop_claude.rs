//! The sessions of Claude Code (services/claude.rs): their pill beside the
//! notch, only while there are any, and under it what each one is doing. A
//! number on orange is how many wait for the user.

use serde_json::Value;

use super::super::{Msg, State};
use super::kit::{self as k, g, ic, vstr};
use super::pieces::{self as p, size, Is, Over};
use super::{bar, frame, pop, Act as Notch, Pop, POP, ZONE};
use crate::services::claude::{Phase, TOPIC};
use crate::settings::tr;
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, FontWeight, KeyPress, Kind, Radius, Screen, Transition};

pub const NAME: &str = "claude";
const WIDTH: f32 = 322.0;
const ROW: f32 = 58.0;
/// The most rows without a scroll.
const ROWS: usize = 7;
const TICK: &str = "notch/pop_claude/tick";

const AGENT: &str = "\u{e762}"; // robot
const HAND: &str = "\u{e298}";
const QUESTION: &str = "\u{e3e8}";
const DONE: &str = "\u{e184}"; // check-circle
const TURN: &str = "\u{eb44}"; // circle-notch

#[derive(Default)]
pub struct Model {
    /// The rows on screen, to move them when they change.
    shape: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// To the window with this id.
    Go(u64),
}

fn sessions(st: &State) -> &[Value] {
    k::items(&st.topic(TOPIC)["sessions"])
}
fn waits(s: &Value) -> bool {
    [Phase::Permission, Phase::Question, Phase::Done].iter().any(|p| p.word() == vstr(s, "phase"))
}

// ---------------------------------------------------------------- the pill

/// What the longer side of the bar keeps of it: how many there are.
pub const COUNT: &str = "sessions";

/// How many there are, or as much of it as is `there`, and, on orange, how
/// many wait: those never go out of sight.
pub fn pill(st: &State, there: f32) -> Option<Element<Msg>> {
    const BADGE: f32 = 22.0;
    let all = sessions(st);
    if all.is_empty() {
        return None;
    }
    let on = pop(st) == Some(Pop::Claude) && bar::here(&st.notch.pop_out);
    let lit = bar::lit(NAME, on);
    let number = |n: usize, size: f32| k::label(n.to_string(), size, FontWeight::Bold).halign(Align::Center).valign(Align::Center);
    let mut parts = vec![k::glyph(ic::CLAUDE, k::ICON).with(|s| k::inked(s, bar::tint(NAME, on), lit))];
    let (gap, moves) = (if bar::upright() { 4.0 } else { 7.0 }, there > 0.0 && there < 1.0);
    let edge = (bar::PILL - k::ICON) / 2.0;
    let waiting: Vec<&str> = all.iter().filter(|s| waits(s)).map(|s| vstr(s, "name")).collect();
    if moves {
        let free = if waiting.is_empty() { edge } else { gap };
        let count = bar::letters(&all.len().to_string(), |t| k::label(t, k::BODY, FontWeight::Bold).halign(Align::Center).valign(Align::Center));
        parts.push(bar::partly(count, true, gap, there, free));
    } else if there > 0.0 {
        parts.push(number(all.len(), k::BODY));
    }
    if !waiting.is_empty() {
        let badge = ui::row(vec![number(waiting.len(), 13.0).expand(true)]).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(BADGE);
            s.height = Some(BADGE);
            s.radius = Radius::all(BADGE / 2.0);
            s.background = Some(k::on_accent().mix(bar::waits(), lit));
            s.color = Some(k::accent().mix(k::bg(), lit));
            if moves {
                *(if bar::upright() { &mut s.margin.top } else { &mut s.margin.left }) = gap;
            }
        });
        parts.push(badge);
    }
    let last = !waiting.is_empty();
    let alone = parts.len() == 1;
    if alone {
        parts = parts.into_iter().map(|p| p.expand(true)).collect();
    }
    let e = bar::pill(NAME, parts, on, Msg::Notch(Notch::Pop(Pop::Claude))).spacing(if moves { 0.0 } else { gap }).with(|s| {
        if moves && !last {
            bar::ends(s, bar::grown(if bar::upright() { 10.0 } else { 14.0 }, there));
        }
        // The circle is as far from the end as from the sides.
        let end = (bar::PILL - BADGE) / 2.0;
        match (last, bar::upright()) {
            (true, true) => s.padding.bottom = end,
            (true, false) => s.padding.right = end,
            _ => {}
        }
        if alone {
            (s.width, s.height, s.padding) = (Some(bar::PILL), Some(bar::PILL), Edges::ZERO);
        }
    });
    Some(e.tooltip(if last { waiting.join("\n") } else { "Claude".into() }))
}

// ---------------------------------------------------------------- the popup

fn tall(rows: usize) -> f32 {
    let gap = ui::whole(size::BETWEEN);
    (rows as f32 * (ui::whole(ROW) + gap) - gap).max(0.0)
}
/// The name of all of it, and what is under it.
fn head_tall() -> f32 {
    ui::whole(size::MAIN) + ui::whole(size::BETWEEN)
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    let room = (screen.height as f32 - ZONE - 4.0 * k::PAD - head_tall()).max(ROW);
    // One that is cut shows there are more.
    let most = (tall(ROWS) + ROW / 2.0).min(room);
    (WIDTH, head_tall() + tall(sessions(st).len().max(1)).min(most))
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let all = sessions(st);
    // Only read: they are cards, not buttons.
    let card = |parts: Vec<Element<Msg>>| {
        ui::row(parts).spacing(6.0).with(|s| {
            s.height = Some(size::MAIN);
            s.radius = Radius::all(size::CARD_R);
            s.padding = Edges::vh(0.0, size::ALONE);
            s.fill(k::well());
        })
    };
    let mut head = vec![card(vec![p::row_name("Claude")]).expand(true).with(super::widgets::nets::bare)];
    let agents: u64 = all.iter().filter_map(|s| s["agents"].as_u64()).fold(0, u64::saturating_add);
    if agents > 0 {
        let count = k::label(agents.to_string(), size::NAME, FontWeight::Bold).valign(Align::Center);
        head.push(card(vec![p::dimmed(k::glyph(AGENT, size::ROW_ICON)), count]).tooltip(tr("Agentes", "Agents")));
    }
    let head = ui::row(head).spacing(size::BETWEEN);
    if all.is_empty() {
        let none = p::dimmed(k::label(tr("Sin sesiones", "No sessions"), size::NAME, FontWeight::Normal));
        return ui::column(vec![head, none.halign(Align::Center).valign(Align::Center).expand(true)]).spacing(size::BETWEEN);
    }
    let now = chrono::Utc::now().timestamp_millis();
    let rows = ui::column(all.iter().map(|s| row(st, s, now)).collect()).rows().spacing(size::BETWEEN);
    let list = ui::scroll_bar("notch/claude", rows, Color::TRANSPARENT, p::dots());
    let height = size(st, screen).1 - head_tall();
    ui::column(vec![head, list.with(|s| s.height = Some(height))]).spacing(size::BETWEEN)
}

/// The icon, the word and the color of a phase.
fn face(phase: &str) -> (&'static str, &'static str, Color) {
    match phase {
        "permission" => (HAND, tr("Permiso", "Permission"), k::orange()),
        "question" => (QUESTION, tr("Pregunta", "Question"), k::orange()),
        "done" => (DONE, tr("Terminó", "Finished"), k::orange()),
        "working" => (TURN, tr("Trabajando", "Working"), bar::bare_tint()),
        "background" => (ic::CLAUDE_BACKGROUND, tr("En segundo plano", "In the background"), bar::bare_tint()),
        _ => (g::MOON, tr("Inactiva", "Idle"), p::dim()),
    }
}

/// `4 min`, `2 h 05`.
fn lasts(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    match m / 60 {
        0 if m == 0 => tr("Ahora", "Now").into(),
        0 => format!("{m} min"),
        h => format!("{h} h {:02}", m % 60),
    }
}

fn row(st: &State, s: &Value, now: i64) -> Element<Msg> {
    let phase = vstr(s, "phase");
    let (icon, word, color) = face(phase);
    let since = s["since"].as_i64().unwrap_or(now);
    let line = |e: Element<Msg>| e.valign(Align::Center);
    // What says less has the ink of the row, which changes with the pointer.
    let less = |t: &str, weight| k::label(t, size::SMALL, weight);
    let mut folder = less(vstr(s, "folder"), FontWeight::Normal);
    if let Kind::Text { ellipsize, .. } = &mut folder.kind {
        // What sets one apart is at the end.
        *ellipsize = Ellipsize::Middle;
    }
    let mut under = vec![line(folder)];
    if let Some(n) = s["agents"].as_u64().filter(|n| *n > 0) {
        under.push(line(ui::row(vec![k::glyph(AGENT, 15.0), line(less(&n.to_string(), FontWeight::Bold))]).spacing(4.0)));
    }
    let name = k::label(vstr(s, "name"), size::NAME, FontWeight::Bold).with(|s| s.color = Some(k::text()));
    let left = ui::column(vec![name, ui::row(under).spacing(8.0)]).spacing(2.0);
    let tinted = |e: Element<Msg>| if color == p::dim() { e } else { e.with(|s| s.color = Some(color)) };
    // (On glass the color of the glyph, in letters so small, asked for a shade around them, or a glow.)
    let said = if crate::theme::is_glass() && color != p::dim() {
        less(word, FontWeight::Bold).with(|s| s.color = Some(k::text()))
    } else {
        tinted(less(word, FontWeight::Bold))
    };
    let right = vec![
        said.halign(Align::End),
        less(&lasts(now.saturating_sub(since)), FontWeight::Normal).halign(Align::End),
    ];
    let parts = vec![tinted(k::glyph(icon, size::TILE_ICON)), line(left).expand(true), line(ui::column(right).spacing(2.0))];
    let window = window(st, vstr(s, "name"));
    let msg = window.map_or(Msg::Many(Vec::new()), |id| Msg::Notch(Notch::PopClaude(Act::Go(id))));
    let mut e = p::boxed(Over::Window, Is::Plain, ROW, parts, msg).spacing(12.0).key(format!("claude-{}", vstr(s, "id"))).with(|s| {
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::vh(0.0, size::ALONE);
        // (On glass a bit more: over the veil of the row it had a glow around it, in light over the dark.)
        let ink = if crate::theme::is_glass() { p::dim_raised().mix(k::text(), 0.6) } else { p::dim() };
        (s.color, s.raw_color) = (Some(ink), true);
    });
    if let Some(over) = &mut e.hover {
        (over.color, over.raw_color) = (Some(p::dim_raised()), true);
    }
    if window.is_none() {
        // Nobody knows where it is: only read.
        (e.on_click, e.hover, e.pressed) = (None, None, None);
    }
    e
}

/// The window that shows the session called `name`: Claude Code writes its
/// name in the title, and the extension leaves out the sign before it. Only
/// when there is no doubt: a terminal with several inside has another title.
fn window(st: &State, name: &str) -> Option<u64> {
    if name.is_empty() || sessions(st).iter().filter(|s| vstr(s, "name") == name).count() != 1 {
        return None;
    }
    let spaces = k::items(&st.topic("wm")["workspaces"]).iter();
    let mut found = spaces.flat_map(|w| k::items(&w["apps"])).filter(|a| vstr(a, "title") == name).map(|a| a["window"].as_u64());
    found.next().flatten().filter(|_| found.next().is_none())
}

// ---------------------------------------------------------------- what happens

fn shape(st: &State) -> String {
    sessions(st).iter().map(|s| format!("{} {}\n", vstr(s, "id"), vstr(s, "phase"))).collect()
}

/// When the first of the times on screen changes.
fn tick(st: &State) -> Vec<Msg> {
    const MINUTE: i64 = 60_000;
    let now = chrono::Utc::now().timestamp_millis();
    let left = |s: &Value| s["since"].as_i64().map(|t| MINUTE - now.saturating_sub(t).rem_euclid(MINUTE));
    sessions(st).iter().filter_map(left).min().map(|ms| Msg::Arm(TICK, ms as u64 + 20)).into_iter().collect()
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_claude.shape = Some(shape(st));
    tick(st)
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    st.notch.pop_claude = Model::default();
    vec![Msg::Disarm(TICK)]
}

pub fn timer(st: &mut State, _id: &'static str) -> Vec<Msg> {
    if pop(st) == Some(Pop::Claude) { tick(st) } else { Vec::new() }
}

pub fn update(_st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Go(id) => vec![Msg::Close(POP), Msg::Run(vec!["gnome".into(), "ventana".into(), format!("{{\"id\":{id}}}")])],
    }
}

/// None = not handled (Escape then closes).
pub fn key(_st: &mut State, _key: &KeyPress) -> Option<Vec<Msg>> {
    None
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

/// Sessions come, change and go; without any, neither is its pill.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != TOPIC || pop(st) != Some(Pop::Claude) {
        return Vec::new();
    }
    if sessions(st).is_empty() {
        return vec![Msg::Close(POP)];
    }
    let now = shape(st);
    let same = st.notch.pop_claude.shape.replace(now.clone()) == Some(now);
    let mut out = tick(st);
    if !same {
        out.push(Msg::Motion(POP, Transition::fade().resize(frame::POP_CARD)));
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::theme::{self, Palette, Theme};
    use crate::ui::App;
    use crate::views::{left_dock, BarPos, ShellApp};
    use serde_json::json;

    pub fn sample() -> Value {
        let now = chrono::Utc::now().timestamp_millis();
        let one = |id: &str, name: &str, folder: &str, phase: &str, min: i64, agents: u64| {
            json!({"id": id, "name": name, "folder": folder, "phase": phase, "since": now - min * 60_000 - 5_000, "agents": agents})
        };
        json!({"waiting": 2, "sessions": [
            one("a", "Login page", "~/src/web", "permission", 3, 2),
            one("b", "Notes about the release", "~/Documents/notes", "done", 14, 0),
            one("c", "Port the parser", "~/src/parser", "working", 72, 5),
            one("d", "Dotfiles", "~", "idle", 185, 0)]})
    }

    fn app(pos: &str, palette: &str) -> ShellApp {
        let mut s = Settings::builtin();
        for (k, v) in [("general.language", "en"), ("notch.enabled", "on"), ("bar.position", pos), ("notch.palette", palette)] {
            s.set(k, Val::Str(v.into())).unwrap();
        }
        cfg::install(s);
        let mut a = ShellApp::new();
        a.st.pos = BarPos::parse(pos).unwrap();
        a.st.screen = Screen { width: 1400, height: 1000 };
        a.st.topics.insert("sys", json!({"clock": {"hour": "10", "minutes": "47"}, "battery": {"percent": 80}}));
        a
    }
    fn phases(phases: &[&str]) -> Value {
        json!({"sessions": phases.iter().enumerate().map(|(i, p)| json!({"id": i.to_string(), "name": format!("s{i}"), "phase": p})).collect::<Vec<_>>()})
    }

    #[test]
    fn the_pill_is_there_with_a_session_and_its_badge_when_one_waits() {
        let mut st = app("top", "nosbar").st;
        let parts = |st: &State| pill(st, 1.0).map(|e| (ui::width_of(&e, 8192.0, ZONE), e.tooltip.map(|t| t.to_string())));
        assert!(parts(&st).is_none());
        st.topics.insert(TOPIC, Value::Null);
        assert!(parts(&st).is_none());
        st.topics.insert(TOPIC, phases(&["working", "idle", "background"]));
        let (rest, tip) = parts(&st).unwrap();
        assert_eq!(tip.as_deref(), Some("Claude"));
        for word in ["permission", "question", "done"] {
            st.topics.insert(TOPIC, phases(&["working", word, "idle"]));
            let (wide, tip) = parts(&st).unwrap();
            assert!(wide > rest + 15.0 && tip.as_deref() == Some("s1"), "{word}: {wide} {rest}");
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_row_goes_to_its_window_only_without_a_doubt() {
        let mut st = app("left", "nosbar").st;
        st.topics.insert(TOPIC, sample());
        let wm = |titles: &[&str]| json!({"workspaces": [{"id": 1, "apps": []}, {"id": 2, "apps":
            titles.iter().enumerate().map(|(i, t)| json!({"class": "kitty", "title": t, "window": 70 + i})).collect::<Vec<_>>()}]});
        st.topics.insert("wm", wm(&["laptop: work", "Login page"]));
        assert_eq!((window(&st, "Login page"), window(&st, "Dotfiles"), window(&st, "")), (Some(71), None, None));
        st.topics.insert("wm", wm(&["Login page", "Login page"]));
        assert_eq!(window(&st, "Login page"), None, "a browser with that page open");
        st.topics.insert("wm", wm(&["s"]));
        st.topics.insert(TOPIC, json!({"sessions": [{"id": "a", "name": "s"}, {"id": "b", "name": "s"}]}));
        assert_eq!(window(&st, "s"), None, "two with the same name");
        assert!(matches!(&update(&mut st, Act::Go(71))[..], [Msg::Close(POP), Msg::Run(w)] if w[2] == "{\"id\":71}"));
        cfg::install(Settings::builtin());
    }

    #[test]
    fn it_closes_with_the_last_session_and_wakes_up_once_a_minute() {
        let mut a = app("left", "nosbar");
        a.on_topic(TOPIC, &sample());
        a.command(&["notch".into(), "claude".into()]).0.unwrap();
        assert_eq!(pop(&a.st), Some(Pop::Claude));
        let armed = tick(&a.st);
        assert!(matches!(armed[..], [Msg::Arm(TICK, ms)] if (50_000..=55_100).contains(&ms)), "{armed:?}");
        let msgs = topic(&mut a.st, TOPIC);
        assert!(!msgs.iter().any(|m| matches!(m, Msg::Motion(..))), "the same rows");
        a.on_topic(TOPIC, &Value::Null);
        assert_eq!(pop(&a.st), None);
        assert!(timer(&mut a.st, TICK).is_empty());
        assert_eq!([0, 59_999, 60_000, 3_599_999, 7_500_000, -5].map(lasts), ["Now", "Now", "1 min", "59 min", "2 h 05", "Now"]);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_long_list_scrolls_and_stays_on_the_screen() {
        let mut a = app("left", "nosbar");
        for n in [0, 1, 4, 40] {
            a.st.topics.insert(TOPIC, phases(&vec!["working"; n]));
            for height in [600, 900, 1600] {
                let screen = Screen { width: 1400, height };
                let (w, h) = size(&a.st, screen);
                assert!(h <= height as f32 - ZONE && h <= head_tall() + tall(ROWS) + ROW, "{n} at {height}: {h}");
                let (_, natural) = ui::size_of(&view(&a.st, screen), w, h);
                assert!(natural <= h + 0.5, "{n} at {height}: {natural} in {h}");
            }
        }
        cfg::install(Settings::builtin());
    }

    /// `scripts/dev/cargo-prueba test --profile prueba --lib claude_shots -- --ignored --test-threads 1`
    /// writes `target/visual/claude/`.
    #[test]
    #[ignore = "changes the global theme; writes target/visual/claude"]
    fn claude_shots() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/claude");
        std::fs::create_dir_all(&out).unwrap();
        for (palette, colors) in Palette::NAMES.iter().zip(Palette::ALL) {
            theme::scoped_palette(Some(*colors));
            for (t, light) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
                for pos in ["left", "top"] {
                    theme::set(t);
                    let mut a = app(pos, palette);
                    a.st.topics.insert(TOPIC, sample());
                    let screen = a.st.screen;
                    let wall = Color::hex(if t == Theme::Light { 0x9fc3b1 } else { 0x4a7a66 });
                    let mut shot = |open: bool, name: &str| {
                        ui::tween::forget("notch_pop");
                        ui::tween::forget(bar::window());
                        let strip = Screen { width: left_dock() as u32, ..screen };
                        let bar = if pos == "top" { bar::view(&a.st, screen) } else { super::super::side::view(&a.st, "bar_left", strip).with(|s| s.width = Some(left_dock())).halign(Align::Start) };
                        let mut layers = vec![ui::spacer().with(|s| s.background = Some(wall)), bar];
                        if open {
                            layers.push(frame::popup(&a.st, screen));
                        }
                        let pm = ui::render_pixmap_scaled(ui::overlay(layers), screen.width, screen.height, ui::scale::Scale::new(2.0)).unwrap();
                        pm.save_png(out.join(format!("{pos}-{palette}-{light}-{name}.png"))).unwrap();
                        a.st.open.insert(POP);
                        a.st.notch.pop = Some(Pop::Claude);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    };
                    shot(false, "closed");
                    shot(true, "going");
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    shot(true, "open");
                }
            }
        }
        theme::scoped_palette(None);
        theme::set(Theme::Dark);
        cfg::install(Settings::builtin());
    }
}
