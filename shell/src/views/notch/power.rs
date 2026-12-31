//! Lock, suspend, hibernate, log out, reboot, power off: a line of icons and
//! one box that slides between them (`strip`). With Ajustes → Energía
//! → «Confirmar al apagar», the last three ask in the same place.

use super::super::{Msg, State};
use super::kit::{self, g, ic};
use super::pieces::size;
use super::strip::{self, CELL, STEP};
use super::{frame, Act as NotchAct, Page};
use crate::settings::{self as cfg, tr};
use crate::ui::transition::lerp;
use crate::ui::{tween, Align, Element, FontWeight, KeyPress, Screen};
use std::time::{Duration, Instant};

/// The box; `ui::tween` keeps it moving while the page is open.
const GLIDE: &str = "notch/power/sel";
/// 0 = the line of all of them, 1 = the question.
const ASK: &str = "notch/power/ask";
/// The box between the two answers.
const ANSWER: &str = "notch/power/answer";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Lock,
    Suspend,
    Hibernate,
    Logout,
    Reboot,
    Poweroff,
}

use What::*;

impl What {
    const ALL: [What; 6] = [Lock, Suspend, Hibernate, Logout, Reboot, Poweroff];

    /// `nosbar power …`.
    fn command(self) -> &'static str {
        match self {
            Lock => "lock",
            Suspend => "suspend",
            Hibernate => "hibernate",
            Logout => "logout",
            Reboot => "reboot",
            Poweroff => "poweroff",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Lock => ic::LOCK,
            Suspend => ic::SUSPEND,
            Hibernate => ic::HIBERNATE,
            Logout => ic::LOG_OUT,
            Reboot => ic::RESTART,
            Poweroff => ic::SHUT_DOWN,
        }
    }
    /// The same in both languages: it is in the tooltip.
    fn letter(self) -> &'static str {
        match self {
            Lock => "l",
            Suspend => "s",
            Hibernate => "h",
            Logout => "e",
            Reboot => "r",
            Poweroff => "p",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Lock => tr("Bloquear", "Lock"),
            Suspend => tr("Suspender", "Suspend"),
            Hibernate => tr("Hibernar", "Hibernate"),
            Logout => tr("Cerrar sesión", "Log out"),
            Reboot => tr("Reiniciar", "Restart"),
            Poweroff => tr("Apagar", "Shut down"),
        }
    }
    fn question(self) -> &'static str {
        match self {
            Logout => tr("¿Cerrar sesión?", "Log out?"),
            Reboot => tr("¿Reiniciar?", "Restart?"),
            _ => tr("¿Apagar?", "Shut down?"),
        }
    }
    /// Unsaved work can go with it.
    fn ends_session(self) -> bool {
        matches!(self, Logout | Reboot | Poweroff)
    }
}

pub struct Model {
    /// The one the box is on, and in the question whether it is on «yes».
    on: What,
    yes: bool,
    asking: Option<What>,
    /// What it asked about last: it goes back to its place.
    asked: Option<What>,
    /// Since when it asks.
    since: Option<Instant>,
}
/// «Yes» comes up where the power off was, under the pointer that has just
/// clicked there: for so long a click on it is still the second one of a double
/// click, and does nothing. «No» and the keyboard answer at once.
const CALM: Duration = Duration::from_millis(700);

impl Default for Model {
    fn default() -> Self {
        Self { on: Lock, yes: false, asking: None, asked: None, since: None }
    }
}
impl Model {
    /// The question about `w`, on «cancel».
    fn about(w: What) -> Self {
        Self { on: w, yes: false, asking: Some(w), asked: Some(w), since: Some(Instant::now()) }
    }
}

#[derive(Clone, Debug)]
pub enum Act {
    Pick(What),
    /// The pointer comes over it, or leaves.
    Over(What, bool),
    /// The answer to the question.
    Answer(bool),
}

/// Hibernating only where logind can (there is swap to write to).
fn all(st: &State) -> Vec<What> {
    let can = |what: &str| st.topic("leave")[what].as_bool();
    What::ALL
        .into_iter()
        .filter(|w| match w {
            Suspend => can("suspend") != Some(false),
            Hibernate => can("hibernate") == Some(true),
            _ => true,
        })
        .collect()
}
/// All of them as they go in the line. Out of an icon at the end of it the
/// other way round: what is next to the pointer has to be the lock, not the
/// power off. (Where the icon is depends on the `size`, so that doesn't ask.)
fn row(st: &State) -> Vec<What> {
    let mut row = all(st);
    if frame::icon_at_end(st, Page::Power) {
        row.reverse();
    }
    row
}
/// Where the box is in the `row`; on the lock if what it was on is not there.
fn sel(st: &State, row: &[What]) -> usize {
    let at = |w: What| row.iter().position(|x| *x == w);
    at(st.notch.power.on).or_else(|| at(Lock)).unwrap_or(0)
}

/// What the box has past a square, for the names.
fn room(row: &[What], upright: bool) -> f32 {
    strip::room(row.iter().map(|w| w.name()), upright)
}

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    let (row, upright) = (all(st), strip::upright(st, Page::Power));
    strip::size(row.len(), upright, room(&row, upright))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.power;
    let (row, upright, reach) = (row(st), strip::upright(st, Page::Power), strip::reach(st, Page::Power));
    let (room, two) = (room(&row, upright), strip::bare(upright));
    let ask = tween::value(ASK, f32::from(u8::from(m.asking.is_some())), kit::MS);
    // One leaves before the other comes.
    let (all, question) = ((1.0 - 2.0 * ask).max(0.0), (2.0 * ask - 1.0).max(0.0));
    // The question takes the ends of the row, or the middle of the column: what
    // it is about, and from `no` the two answers.
    let (long, answers) = (strip::at(row.len() - 1) + CELL + room, STEP + CELL + two);
    let head = if upright { (long - STEP - answers) / 2.0 } else { 0.0 };
    let no = if upright { head + STEP } else { long - answers };
    // The box in the row stays on what the question is about, to come back to it.
    let rest = tween::value(GLIDE, strip::at(sel(st, &row)), kit::MS);
    let answer = tween::value(ANSWER, if m.asking.is_some() && m.yes { STEP } else { 0.0 }, kit::MS);
    // In the question it is only as long as an answer.
    let names = room * (1.0 - ask);
    let act = |a: Act| Msg::Notch(NotchAct::Power(a));
    let ink = kit::text();

    let mut items = Vec::new();
    for (i, &w) in row.iter().enumerate() {
        let its = m.asking.or(m.asked) == Some(w);
        let place = strip::spot(strip::at(i), rest, names);
        let (at, shown) = if its { (lerp(place, head, ask), 1.0) } else { (place, all) };
        if shown <= 0.0 {
            continue;
        }
        let cell = strip::Cell {
            icon: w.icon(),
            name: Some(w.name()),
            inks: (ink, ink),
            at,
            open: strip::open(strip::at(i), rest) * (1.0 - ask),
            room,
            // What it asks about is not a button there.
            boxed: if its { 1.0 - ask } else { 1.0 },
            shown,
            lights: false,
            able: true,
        };
        items.push(cell.item(upright, reach, |e| {
            if m.asking.is_some() {
                return e;
            }
            let mut e = e.on_click(act(Act::Pick(w))).on_hover(move |over| act(Act::Over(w, over))).key(format!("notch_power_{}", w.command()));
            if !asks(w) {
                e = e.on_release();
            }
            if matches!(w, Reboot | Poweroff) {
                e = e.hints();
            }
            // In a row the name is in the box.
            if upright { e.tooltip(format!("{} ({})", w.name(), w.letter().to_uppercase())) } else { e }
        }));
    }
    // How much the box is on «yes», which cannot be undone.
    let danger = if m.asking.is_some() { strip::open(STEP, answer) } else { 0.0 };
    if let Some(w) = m.asking.or(m.asked).filter(|_| question > 0.0) {
        for (code, place, yes, key, name) in
            [(g::X, 0.0, false, "notch_power_cancel", tr("Cancelar", "Cancel")), (g::CHECK, STEP, true, "notch_power_go", w.name())]
        {
            let open = strip::open(place, answer);
            let ink = if yes { kit::bg().mix(ink, danger) } else { ink };
            let cell = strip::Cell {
                icon: code,
                name: None,
                inks: (ink, ink),
                at: no + strip::spot(place, answer, two),
                open,
                room: two,
                boxed: 1.0,
                shown: question,
                lights: m.asking.is_some() && open <= 0.0,
                able: true,
            };
            items.push(cell.item(upright, reach, |e| {
                if m.asking.is_none() {
                    return e;
                }
                e.on_click(act(Act::Answer(yes))).on_release().key(key).tooltip(name)
            }));
        }
    }
    let mark = strip::Mark {
        at: lerp(rest, no + answer, ask),
        long: CELL + lerp(room, two, ask),
        fill: kit::red().mix(kit::common(), danger),
        ghost: kit::bg().mix(kit::accent_ink(), danger),
    };
    let line = strip::line(upright, mark, items);
    let Some(w) = m.asking.or(m.asked).filter(|_| question > 0.0 && !upright) else { return line };
    let text = kit::label(w.question(), kit::TITLE, FontWeight::Bold).valign(Align::Center);
    let text = crate::ui::row(vec![text]).halign(Align::Start).valign(Align::Start).with(|s| {
        s.margin.left = STEP;
        s.width = Some((no - STEP - size::BETWEEN).max(0.0));
        s.height = Some(CELL);
        s.opacity = question;
    });
    crate::ui::overlay(vec![line, text])
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.power = Model::default();
    vec![Msg::Run(vec!["power".into(), "check".into()])]
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

/// `nosbar notch ask logout`: the page with that question, whatever the
/// setting says. A shortcut that ends the session asks first, as GNOME's.
pub fn ask(st: &mut State, what: &str) -> Result<Vec<Msg>, String> {
    let w = What::ALL.into_iter().find(|w| w.ends_session() && w.command() == what);
    let w = w.ok_or("notch: ask logout|reboot|poweroff")?;
    let out = super::Place::Page(super::Page::Power).open(st);
    // Not under the lock screen, where it doesn't open.
    if super::page(st) == Some(super::Page::Power) || !out.is_empty() {
        st.notch.power = Model::about(w);
    }
    Ok(out)
}

fn go(w: What) -> Vec<Msg> {
    vec![Msg::Close(super::NOTCH), Msg::Run(vec!["power".into(), w.command().into()])]
}

/// Whether it asks first.
fn asks(w: What) -> bool {
    w.ends_session() && cfg::with(|s| s.get("power.confirm").as_bool().unwrap_or(false))
}

fn pick(st: &mut State, w: What) -> Vec<Msg> {
    if !asks(w) {
        return go(w);
    }
    // On «cancel»: an Enter held down doesn't answer yes.
    st.notch.power = Model::about(w);
    Vec::new()
}

fn answer(st: &mut State, w: What, yes: bool) -> Vec<Msg> {
    if yes {
        return go(w);
    }
    st.notch.power = Model { asking: None, ..Model::about(w) };
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match (act, st.notch.power.asking) {
        (Act::Pick(w), None) => pick(st, w),
        // Never in the question: the pointer may be there already.
        (Act::Over(w, true), None) => {
            st.notch.power.on = w;
            Vec::new()
        }
        (Act::Answer(true), Some(_)) if st.notch.power.since.is_some_and(|t| t.elapsed() < CALM) => Vec::new(),
        (Act::Answer(yes), Some(w)) => answer(st, w, yes),
        _ => Vec::new(),
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let row = row(st);
    let (at, n) = (sel(st, &row), row.len());
    let m = &mut st.notch.power;
    match (key, m.asking) {
        // Of two answers, the other one.
        (KeyPress::Left | KeyPress::BackTab | KeyPress::Up | KeyPress::Right | KeyPress::Tab | KeyPress::Down, Some(_)) => {
            m.yes = !m.yes;
            Some(Vec::new())
        }
        (KeyPress::Left | KeyPress::BackTab | KeyPress::Up, None) => {
            m.on = row[(at + n - 1) % n];
            Some(Vec::new())
        }
        (KeyPress::Right | KeyPress::Tab | KeyPress::Down, None) => {
            m.on = row[(at + 1) % n];
            Some(Vec::new())
        }
        (KeyPress::Enter, None) => Some(pick(st, row[at])),
        (KeyPress::Enter, Some(w)) => {
            let yes = m.yes;
            Some(answer(st, w, yes))
        }
        (KeyPress::Escape, Some(w)) => Some(answer(st, w, false)),
        (KeyPress::Char(c), None) => {
            let w = *row.iter().find(|w| c.eq_ignore_ascii_case(w.letter()))?;
            Some(pick(st, w))
        }
        // Not the same letter again: a held one repeats.
        (KeyPress::Char(_), Some(_)) => Some(Vec::new()),
        _ => None,
    }
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(_st: &mut State, _name: &str) -> Vec<Msg> {
    Vec::new()
}

pub fn timer(_st: &mut State, _id: &'static str) -> Vec<Msg> {
    Vec::new()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ui;
    use crate::settings::{Settings, Val};
    use serde_json::json;

    fn state(confirm: bool, hibernate: bool) -> State {
        let mut s = Settings::builtin();
        s.set("power.confirm", Val::Bool(confirm)).unwrap();
        cfg::install(s);
        let mut st = super::super::super::ShellApp::new().st;
        st.topics.insert("leave", json!({"suspend": true, "hibernate": hibernate}));
        opened(&mut st);
        st
    }
    fn ran(msgs: &Option<Vec<Msg>>) -> Option<String> {
        msgs.as_ref()?.iter().find_map(|m| match m {
            Msg::Run(w) if w[0] == "power" => Some(w[1].clone()),
            _ => None,
        })
    }
    fn letter(c: &str) -> KeyPress {
        KeyPress::Char(c.into())
    }

    #[test]
    fn a_shortcut_asks_whatever_the_setting_says() {
        let mut st = state(false, false);
        let out = ask(&mut st, "logout").unwrap();
        assert!(!out.is_empty() && st.notch.power.asking == Some(Logout));
        // On «cancel», and yes is the other one.
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)), None);
        ask(&mut st, "logout").unwrap();
        key(&mut st, &KeyPress::Right);
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)).as_deref(), Some("logout"));
        assert!(ask(&mut st, "lock").is_err() && ask(&mut st, "x").is_err());
    }

    #[test]
    fn hibernate_only_where_it_can() {
        assert_eq!(row(&state(false, false)).len(), 5);
        let st = state(false, true);
        assert_eq!(row(&st)[2], Hibernate);
        let names = room(&row(&st), false);
        assert!(names > CELL, "{names}");
        assert_eq!(size(&st, st.screen), (6.0 * CELL + 5.0 * size::BETWEEN + names, CELL));
        assert_eq!(key(&mut state(false, false), &letter("h")).map(|_| ()), None);
    }

    #[test]
    fn arrows_go_around_and_enter_runs() {
        let mut st = state(false, false);
        key(&mut st, &KeyPress::Left);
        assert_eq!(st.notch.power.on, Poweroff);
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)).as_deref(), Some("poweroff"));
        key(&mut st, &KeyPress::Tab);
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)).as_deref(), Some("lock"));
        assert_eq!(ran(&key(&mut st, &letter("S"))).as_deref(), Some("suspend"));
    }

    /// Out of its icon it opens on the lock, which is the end of the row next to
    /// the pointer, and the arrows go where they point. With the keyboard the
    /// lock is the first one, as ever.
    #[test]
    fn the_lock_is_next_to_its_icon() {
        use crate::views::BarPos;
        let screen = Screen { width: 1600, height: 1000 };
        crate::theme::scoped(Some((crate::theme::Theme::Dark, crate::theme::ColorStyle::Nosbar)));
        for (pos, turned) in [("left", false), ("right", true), ("top", true)] {
            let mut st = state(true, true);
            let mut s = Settings::builtin();
            for (k, v) in [("notch.enabled", "on"), ("bar.position", pos)] {
                s.set(k, Val::Str(v.into())).unwrap();
            }
            cfg::install(s);
            (st.pos, st.screen) = (BarPos::parse(pos).unwrap(), screen);
            for icon in [false, true] {
                st.open.clear();
                let open = if icon { NotchAct::Icon(Page::Power) } else { NotchAct::Toggle(Page::Power) };
                super::super::update(&mut st, open);
                st.open.insert(super::super::NOTCH);
                let (now, turned) = (row(&st), icon && turned);
                assert_eq!((now.len(), st.notch.power.on), (6, Lock), "{pos}");
                assert_eq!((now[0], now[5]), if turned { (Poweroff, Lock) } else { (Lock, Poweroff) }, "{pos} {icon}");
                assert_eq!(strip::upright(&st, Page::Power), !icon && pos != "top", "{pos} {icon}");
                key(&mut st, if turned { &KeyPress::Left } else { &KeyPress::Right });
                assert_eq!(st.notch.power.on, Suspend, "{pos} {icon}");
                // The last one has nothing past it: it goes around.
                st.notch.power.on = now[5];
                key(&mut st, &KeyPress::Right);
                assert_eq!(st.notch.power.on, now[0], "{pos} {icon}");
            }
        }
        crate::theme::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// What asks opens the question as the button goes down; what does not,
    /// and the answer, can be slid off.
    #[test]
    fn what_does_not_ask_waits_for_the_release() {
        use ui::Acts::{Press, Release};
        let acts = |st: &State, w: What| ui::acts_on(&view(st, st.screen), &format!("notch_power_{}", w.command()), 1);
        for confirm in [true, false] {
            let st = state(confirm, true);
            for w in row(&st) {
                let want = if confirm && w.ends_session() { Press } else { Release };
                assert_eq!(acts(&st, w), want, "{confirm} {}", w.command());
            }
        }
        cfg::install(Settings::builtin());
    }

    /// The three that end the session ask; a held Enter stays on «cancel».
    #[test]
    fn asks_before_ending_the_session() {
        let mut st = state(true, false);
        assert_eq!(ran(&key(&mut st, &letter("l"))).as_deref(), Some("lock"));
        for (c, what) in [("e", Logout), ("r", Reboot), ("p", Poweroff)] {
            assert_eq!(ran(&key(&mut st, &letter(c))), None);
            assert_eq!(st.notch.power.asking, Some(what));
            assert_eq!(ran(&key(&mut st, &KeyPress::Enter)), None);
            // Back in the row, on the same icon.
            assert_eq!((st.notch.power.asking, st.notch.power.on), (None, what));
        }
        key(&mut st, &KeyPress::Enter);
        key(&mut st, &KeyPress::Right);
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)).as_deref(), Some("poweroff"));
        // Escape answers no; the next one closes the notch.
        assert!(key(&mut st, &KeyPress::Escape).is_some());
        assert!(key(&mut st, &KeyPress::Escape).is_none());
        // Nor does a held letter.
        key(&mut st, &letter("r"));
        assert_eq!(ran(&key(&mut st, &letter("r"))), None);
        assert_eq!(st.notch.power.asking, Some(Reboot));
        cfg::install(Settings::builtin());
    }

    /// A double click on the power off doesn't shut down, wherever the answers
    /// come up; one a moment later does, and «cancel» at once.
    #[test]
    fn a_double_click_answers_nothing() {
        let mut st = state(true, false);
        let click = |st: &mut State, a: Act| ran(&Some(update(st, a)));
        for w in [Logout, Reboot, Poweroff] {
            assert_eq!(click(&mut st, Act::Pick(w)), None);
            assert_eq!(click(&mut st, Act::Answer(true)), None);
            assert_eq!(st.notch.power.asking, Some(w), "it still asks");
            st.notch.power.since = Instant::now().checked_sub(CALM);
            assert_eq!(click(&mut st, Act::Answer(true)).as_deref(), Some(w.command()));
            st.notch.power = Model::default();
            click(&mut st, Act::Pick(w));
            click(&mut st, Act::Answer(false));
            assert_eq!(st.notch.power.asking, None);
        }
        // With the keyboard nobody clicks twice by accident.
        key(&mut st, &letter("p"));
        key(&mut st, &KeyPress::Right);
        assert_eq!(ran(&key(&mut st, &KeyPress::Enter)).as_deref(), Some("poweroff"));
        cfg::install(Settings::builtin());
    }

    /// `scripts/dev/cargo-prueba test --lib render_power_pngs -- --ignored` →
    /// target/notch-shots/power-*.png
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_power_pngs() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/notch-shots");
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for (name, hibernate, keys) in [("row", false, vec![]), ("six", true, vec![KeyPress::Right]), ("ask", false, vec![letter("p")]), ("yes", false, vec![letter("e"), KeyPress::Tab])] {
                let mut st = state(true, hibernate);
                for k in &keys {
                    key(&mut st, k);
                }
                let (w, h) = size(&st, st.screen);
                ui::tween::forget(super::super::NOTCH);
                let page = ui::column(vec![view(&st, st.screen)]).with(|s| {
                    s.padding = ui::Edges::all(kit::RADIUS);
                    s.background = Some(kit::bg());
                    s.color = Some(kit::text());
                });
                let px = |v: f32| (v + 2.0 * kit::RADIUS) as u32;
                let file = out.join(format!("power-{}-{name}.png", theme.as_str()));
                ui::render_to_png_scaled(page, px(w), px(h), ui::scale::Scale::new(2.0), None, &file).unwrap();
            }
        }
        crate::theme::set(crate::theme::Theme::Dark);
        cfg::install(Settings::builtin());
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, super::super::super::ShellApp)> {
        let of = |ask: bool| {
            let mut app = super::super::super::ShellApp::new();
            app.st.topics.insert("leave", json!({"suspend": true, "hibernate": true}));
            app.st.open.insert(super::super::NOTCH);
            app.st.notch.page = Some(super::super::Page::Power);
            opened(&mut app.st);
            if ask {
                app.st.notch.power = Model::about(Poweroff);
            }
            app
        };
        vec![("power".into(), of(false)), ("power-asking".into(), of(true))]
    }
}
