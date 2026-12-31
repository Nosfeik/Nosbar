//! The first setup: a window in the middle of the screen where whoever has just
//! come chooses where the bar goes, the theme, the wallpaper, the accent and the
//! dock. It opens by itself once, when there are no settings yet
//! (`services::welcome::first`), and after that from Ajustes → General or with
//! `nosbar open welcome`.
//!
//! What the pointer or the keyboard is on is put on the desktop itself, for as
//! long as it stays there: `adopt` makes it count without writing it, and `kept`
//! has what there was. Choosing it writes it. So leaving at any moment, however
//! it is done (`welcome_fx` sees that the window is gone), keeps what was chosen
//! and nothing else.
//!
//! It is a window of its own and not a page of the notch: the notch goes with
//! the bar, and here the bar moves.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::notch::pieces::{self as p, size, Is, Over};
use super::notch::{dock as dock_place, kit as k, wallpapers};
use super::{settings_look as look, settings_other, BarPos, Msg, ShellApp, State};
use crate::services::{dock, drawn, welcome as service};
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme::{self, Pair};
use crate::ui::{self, Align, Color, Edges, Effect, Element, Font, FontWeight, KeyPress, Nav, Radius, Side, Transition};

pub const WINDOW: &str = "welcome";
/// Timers: the pointer stayed on a choice, and the bar has just come up.
const REST: &str = "welcome/rest";
const START: &str = "welcome/start";
/// Less than that, it only went by.
const REST_MS: u64 = 140;
const START_MS: u64 = 1200;
/// It has just come up.
const JUST: Duration = Duration::from_millis(600);

/// What each step has to itself.
const STAGE: (f32, f32) = (640.0, 238.0);
const STAGE_KEY: &str = "welcome-stage";
/// The pictures of the wallpapers: in a line, and as many as are shown.
const COLUMNS: usize = 4;
const PICTURES: usize = 200;
const ACCENTS: usize = 4;
/// The light one by day (`bar.theme_light`, `bar.theme_dark`).
const BY_HOUR: &str = "schedule";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Bar,
    Theme,
    Wallpaper,
    Accent,
    Dock,
    /// Not a choice: what isn't on this machine, if anything.
    Missing,
}

impl Step {
    fn title(self) -> &'static str {
        match self {
            Self::Bar => tr("Barra", "Bar"),
            Self::Theme => tr("Tema", "Theme"),
            Self::Wallpaper => tr("Fondo", "Wallpaper"),
            Self::Accent => tr("Acento", "Accent"),
            Self::Dock => "Dock",
            Self::Missing => tr("Falta", "Missing"),
        }
    }
}

#[derive(Default)]
pub struct Model {
    /// It opens by itself once the bar is up.
    pub(super) due: bool,
    /// It is open, or the dialog it asked for is.
    on: bool,
    away: bool,
    steps: Vec<Step>,
    at: usize,
    /// When it came up.
    since: Option<Instant>,
    /// It is on its way in.
    comes: bool,
    /// The choice under the pointer; the one the desktop is to show, and the one
    /// it shows.
    over: Option<usize>,
    want: Option<usize>,
    shown: Option<usize>,
    /// What there was before `shown`.
    kept: Vec<(&'static str, Val)>,
    behind: Option<service::Behind>,
    /// And the wallpaper that was chosen: the list says the one that is up.
    active: Option<String>,
    folders: Vec<std::path::PathBuf>,
    /// There is no accent to take from the wallpaper.
    mute: bool,
    missing: service::Missing,
    copied: Option<usize>,
}

impl Model {
    fn step(&self) -> Step {
        self.steps.get(self.at).copied().unwrap_or_default()
    }
    /// The setting as it was chosen, whatever is being looked at.
    fn chosen(&self, key: &str) -> Val {
        self.kept.iter().find(|(k, _)| *k == key).map_or_else(|| cfg::with(|s| s.get(key)), |(_, v)| v.clone())
    }
}

#[derive(Clone, Debug)]
pub enum Act {
    Over(usize, bool),
    Pick(usize),
    /// So many steps on, or back.
    Go(i32),
    Close,
    Folder(usize),
    /// Another folder, in the desktop's own dialog.
    Browse,
    /// That line of what to type.
    Copy(usize),
}

fn act(a: Act) -> Msg {
    Msg::Welcome(a)
}

// ---------------------------------------------------------------- the choices

/// One of a step's: its id, its name and what it writes.
struct Choice {
    id: String,
    name: String,
    sets: Vec<(&'static str, Val)>,
}

fn choice(id: &str, name: &str, sets: &[(&'static str, &str)]) -> Choice {
    let val = |k: &str, v: &str| cfg::def(k).and_then(|d| d.parse_cli(v)).unwrap_or(Val::Str(v.into()));
    Choice { id: id.into(), name: name.into(), sets: sets.iter().map(|(k, v)| (*k, val(k, v))).collect() }
}

/// The ones of a step that are settings.
fn choices(m: &Model, st: &State) -> Vec<Choice> {
    match m.step() {
        Step::Bar => vec![
            choice("top", tr("Arriba", "Top"), &[("bar.position", "top")]),
            choice("left", tr("Izquierda", "Left"), &[("bar.position", "left")]),
            choice("right", tr("Derecha", "Right"), &[("bar.position", "right")]),
        ],
        Step::Theme => vec![
            choice("dark", tr("Oscuro", "Dark"), &[("bar.theme_auto", "off"), ("bar.theme", "dark")]),
            choice("light", tr("Claro", "Light"), &[("bar.theme_auto", "off"), ("bar.theme", "light")]),
            choice("auto", tr("Automático", "Automatic"), &[("bar.theme_auto", BY_HOUR)]),
        ],
        Step::Accent => {
            let (key, now, all) = cfg::with(|s| wallpapers::accents_of(s, st));
            // The desktop's is one of these: that one is marked.
            let there = |n: &str| n != "system" && (n != "wallpaper" || !m.mute || now == n);
            let name = |n: &str| if n == "wallpaper" { tr("Del fondo", "Wallpaper") } else { wallpapers::accent_label(n) };
            all.into_iter().filter(|(n, _)| there(n)).map(|(n, _)| choice(n, name(n), &[(key, n)])).collect()
        }
        Step::Dock => vec![
            choice("shown", tr("Siempre a la vista", "Always visible"), &[("dock.enabled", "on"), ("dock.hide", "never")]),
            choice("hides", tr("Se esconde", "Auto-hide"), &[("dock.enabled", "on"), ("dock.hide", "always")]),
            choice("none", tr("Sin dock", "No dock"), &[("dock.enabled", "off")]),
        ],
        Step::Wallpaper | Step::Missing => Vec::new(),
    }
}

/// All that a step may change, what follows by itself too.
fn touches(all: &[Choice]) -> Vec<&'static str> {
    let mut keys: Vec<_> = all.iter().flat_map(|c| c.sets.iter().map(|(k, _)| *k)).collect();
    if keys.contains(&"bar.position") {
        keys.push("bar.side");
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The folder's, as many as are shown.
fn pictures(st: &State) -> Vec<&Value> {
    let rows = st.topic("wallpapers")["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter().filter_map(Value::as_array).flatten().filter(|i| i["broken"] != true).take(PICTURES).collect()
}

/// The one that is chosen now.
fn chosen(m: &Model, st: &State) -> Option<usize> {
    match m.step() {
        Step::Wallpaper if m.shown.is_some() => pictures(st).iter().position(|w| w["path"].as_str() == m.active.as_deref()),
        Step::Wallpaper => pictures(st).iter().position(|w| w["active"] == true),
        Step::Accent => {
            let (key, _, all) = cfg::with(|s| wallpapers::accents_of(s, st));
            let now = m.chosen(key);
            let of = |name: &str| all.iter().find(|(n, _)| *n == name).map(|(_, c)| *c);
            let list = choices(m, st);
            let named = |name: &str| list.iter().position(|c| c.id == name);
            named(now.as_str()?).or_else(|| list.iter().position(|c| c.id != "wallpaper" && of(&c.id) == of(now.as_str().unwrap_or(""))))
        }
        // Another way of hiding is still that it hides.
        Step::Dock if m.chosen("dock.enabled") == Val::Bool(false) => Some(2),
        Step::Dock => Some(usize::from(m.chosen("dock.hide").as_str() != Some("never"))),
        Step::Theme if m.chosen("bar.theme_auto").as_str() != Some("off") => Some(2),
        _ => choices(m, st).iter().position(|c| c.sets.iter().all(|(k, v)| m.chosen(k) == *v)),
    }
}

fn key_of(i: usize) -> String {
    format!("welcome-choice-{i}")
}
fn choice_at(id: &str) -> Option<usize> {
    id.strip_prefix("welcome-choice-")?.parse().ok()
}

// ---------------------------------------------------------------- what it does

/// Escape, Enter with nothing marked (that is what goes on), and a click out of
/// it, which does nothing: it is not a menu.
pub fn key(key: Option<KeyPress>) -> Vec<Msg> {
    match key {
        Some(KeyPress::Escape) => vec![act(Act::Close)],
        Some(KeyPress::Enter) => vec![act(Act::Go(1))],
        _ => Vec::new(),
    }
}

impl ShellApp {
    pub(super) fn welcome(&mut self, a: Act) -> Vec<Effect> {
        match a {
            Act::Over(i, on) => {
                let m = &mut self.welcome;
                if on && m.since.is_some_and(|t| t.elapsed() < JUST) {
                    // It came up under a pointer that nobody is moving: the bar
                    // would go before they have read a word.
                } else if on {
                    m.over = Some(i);
                    // The mouse takes over.
                    self.focus.clear();
                } else if m.over == Some(i) {
                    m.over = None;
                }
                Vec::new()
            }
            Act::Pick(i) => self.welcome_pick(i),
            Act::Go(by) => self.welcome_go(by),
            Act::Close => self.set_open(WINDOW, false),
            Act::Folder(i) => match self.welcome.folders.get(i).cloned() {
                Some(dir) => self.welcome_folder(&dir),
                None => Vec::new(),
            },
            Act::Browse => {
                let mut fx = self.welcome_show(None);
                self.welcome.away = true;
                fx.extend(self.set_open(WINDOW, false));
                service::browse(crate::services::wallpaper::wallpapers_dir());
                fx
            }
            Act::Copy(i) => {
                if let Some(line) = self.welcome.missing.typed.get(i) {
                    Self::run(["clipboard", "copy-text", line].map(String::from).to_vec());
                    self.welcome.copied = Some(i);
                }
                Vec::new()
            }
        }
    }

    /// Before its window is up (`before_open`).
    pub(super) fn welcome_opened(&mut self) {
        Self::run(vec!["wallpaper".into(), "list".into()]);
        self.focus.clear();
        (self.welcome.since, self.welcome.comes) = (Some(Instant::now()), true);
        if std::mem::take(&mut self.welcome.away) {
            // Back from the dialog, where it was.
            if let Some(dir) = service::picked() {
                let fx = self.welcome_folder(&dir);
                self.pending.extend(fx);
            }
            return;
        }
        service::check();
        let mut steps = vec![Step::Bar, Step::Theme, Step::Wallpaper, Step::Accent];
        steps.extend(dock::known().then_some(Step::Dock));
        self.welcome = Model { on: true, steps, since: Some(Instant::now()), comes: true, ..Model::default() };
    }

    /// After anything that happens: what the pointer or the keyboard went to, and
    /// whether the window is still there.
    pub(super) fn welcome_fx(&mut self) -> Vec<Effect> {
        if self.welcome.due && self.bar_open {
            self.welcome.due = false;
            return vec![Effect::Timer { id: START, ms: START_MS }];
        }
        if !self.welcome.on || self.welcome.away {
            return Vec::new();
        }
        if !self.st.open.contains(WINDOW) {
            return self.welcome_left();
        }
        let mut fx = Vec::new();
        if std::mem::take(&mut self.welcome.comes) {
            fx.extend(fades(Transition::fade()));
        }
        let want = self.focus.on().and_then(choice_at).or(self.welcome.over);
        if std::mem::replace(&mut self.welcome.want, want) != want {
            fx.push(Effect::Timer { id: REST, ms: REST_MS });
        }
        fx
    }

    pub(super) fn welcome_timer(&mut self, id: &str) -> Vec<Effect> {
        match id {
            START if cfg::live() => {
                std::thread::spawn(|| {
                    drawn::ready();
                    if service::wait() {
                        if let Err(e) = crate::ipc::dispatch(&["open", WINDOW].map(String::from)) {
                            eprintln!("nosbar: welcome: {e}");
                        }
                    }
                });
                Vec::new()
            }
            REST if self.welcome.on && !self.welcome.away => self.welcome_show(self.welcome.want),
            _ => Vec::new(),
        }
    }

    /// The desktop as it is with that choice, or as it was chosen.
    fn welcome_show(&mut self, want: Option<usize>) -> Vec<Effect> {
        let step = self.welcome.step();
        if want == self.welcome.shown {
            return Vec::new();
        }
        let now = chosen(&self.welcome, &self.st);
        let want = want.filter(|_| step != Step::Missing && want != now);
        if want == self.welcome.shown {
            return Vec::new();
        }
        if step == Step::Wallpaper {
            if self.welcome.shown.is_none() {
                let path = now.and_then(|i| pictures(&self.st)[i]["path"].as_str().map(str::to_owned));
                self.welcome.active = path;
            }
            self.welcome.shown = want;
            let path = want.and_then(|i| Some(pictures(&self.st).get(i)?["path"].as_str()?.to_owned()));
            match path {
                Some(path) => {
                    let was = self.welcome.behind.take().or_else(service::behind);
                    self.welcome.behind = was;
                    service::look_at(Path::new(&path));
                }
                None => {
                    if let Some(was) = self.welcome.behind.take() {
                        service::put_back(was);
                    }
                }
            }
            return Vec::new();
        }
        self.welcome.shown = want;
        let mut to = self.as_chosen();
        self.welcome.kept.clear();
        if let Some(i) = want {
            let all = choices(&self.welcome, &self.st);
            self.welcome.kept = touches(&all).into_iter().map(|k| (k, to.get(k))).collect();
            put(&mut to, &all[i.min(all.len() - 1)].sets);
        }
        // What is only looked at is not written, but what comes after it may be:
        // then it is written again as it was.
        let written = want.is_none() && service::written();
        self.adopt(to, written)
    }

    /// The settings without what is only being looked at.
    fn as_chosen(&self) -> Settings {
        let mut s = cfg::current();
        put(&mut s, &self.welcome.kept);
        s
    }

    fn welcome_pick(&mut self, i: usize) -> Vec<Effect> {
        let step = self.welcome.step();
        // With the keyboard, what is chosen already is a yes.
        if self.focus.is_on() && chosen(&self.welcome, &self.st) == Some(i) {
            return self.welcome_go(1);
        }
        if step == Step::Wallpaper {
            let Some(path) = pictures(&self.st).get(i).and_then(|w| w["path"].as_str()).map(str::to_owned) else { return Vec::new() };
            (self.welcome.behind, self.welcome.shown) = (None, None);
            Self::run(vec!["wallpaper".into(), "file".into(), path.clone()]);
            mark_active(&mut self.st, &path);
            return Vec::new();
        }
        let all = choices(&self.welcome, &self.st);
        let Some(c) = all.get(i) else { return Vec::new() };
        let mut to = self.as_chosen();
        put(&mut to, &c.sets);
        self.welcome.kept.clear();
        self.welcome.shown = None;
        self.adopt(to, true)
    }

    fn welcome_go(&mut self, by: i32) -> Vec<Effect> {
        let mut fx = self.welcome_show(None);
        let m = &mut self.welcome;
        let to = m.at.saturating_add_signed(by as isize);
        if m.missing.needs.is_empty() {
            m.missing = service::missing();
        }
        if to >= m.steps.len() && m.step() != Step::Missing && !m.missing.needs.is_empty() {
            m.steps.push(Step::Missing);
        }
        if to >= m.steps.len() {
            fx.extend(self.set_open(WINDOW, false));
            return fx;
        }
        if to == m.at {
            return fx;
        }
        let from = if to > m.at { Side::Right } else { Side::Left };
        (m.at, m.over, m.want) = (to, None, None);
        if self.welcome.step() == Step::Wallpaper {
            self.welcome.folders = service::folders();
            let none = self.st.topic("wallpapers")["count"].as_u64() == Some(0);
            // The bar's own folder has nothing: the first one that does.
            if let Some(dir) = self.welcome.folders.first().cloned().filter(|_| none) {
                fx.extend(self.welcome_folder(&dir));
            }
        }
        if self.welcome.step() == Step::Accent {
            self.welcome.mute = !service::tells();
        }
        if self.focus.is_on() {
            // It goes on with the keyboard, from what is chosen, whatever the
            // pointer has under it now.
            self.welcome.since = Some(Instant::now());
            let i = chosen(&self.welcome, &self.st).unwrap_or(0);
            self.focus.put(if self.welcome.step() == Step::Missing { "welcome-next".into() } else { key_of(i) });
        }
        fx.push(Effect::Transition { window: WINDOW.into(), transition: Transition::nudge(from, 28.0).on(STAGE_KEY) });
        fx
    }

    /// The wallpapers come from there.
    fn welcome_folder(&mut self, dir: &Path) -> Vec<Effect> {
        let mut fx = self.welcome_show(None);
        if !self.welcome.folders.iter().any(|f| f == dir) {
            self.welcome.folders.insert(0, dir.to_owned());
            self.welcome.folders.truncate(3);
        }
        let to = Val::Str(service::folder_setting(dir));
        fx.extend(self.update_settings(|s| s.set("wallpaper.folder", to)).unwrap_or_default());
        fx
    }

    /// Its window is gone: what was chosen stays, and it does not ask again.
    fn welcome_left(&mut self) -> Vec<Effect> {
        let mut fx = self.welcome_show(None);
        fx.extend(fades(Transition::fade().ms(140)));
        self.welcome = Model::default();
        fx.extend(self.update_settings(|s| s.set(service::DONE, Val::Bool(true))).unwrap_or_default());
        fx
    }
}

/// On glass it comes and goes as Ajustes does: up at once, what is behind it was not there yet
/// and it was a flat color for some frames.
fn fades(transition: Transition) -> Option<Effect> {
    theme::is_glass().then(|| Effect::Transition { window: WINDOW.into(), transition })
}

/// `bar.side` goes last: the position writes it.
fn put(s: &mut Settings, all: &[(&'static str, Val)]) {
    let (side, rest): (Vec<_>, Vec<_>) = all.iter().partition(|(k, _)| *k == "bar.side");
    for (key, v) in rest.into_iter().chain(side) {
        let _ = s.set(key, v.clone());
    }
}

/// The list says so once the picture is up; here it is already chosen.
fn mark_active(st: &mut State, path: &str) {
    let rows = st.topics.get_mut("wallpapers").and_then(|t| t["rows"].as_array_mut());
    for w in rows.into_iter().flatten().filter_map(Value::as_array_mut).flatten() {
        w["active"] = (w["path"] == path).into();
    }
}

// ---------------------------------------------------------------- the view

pub fn view(m: &Model, st: &State) -> Element<Msg> {
    let step = m.step();
    let close = p::lesser(Over::Window, k::g::X, act(Act::Close)).key("welcome-close").tooltip(tr("Cerrar", "Close"));
    let stage = match step {
        Step::Bar | Step::Theme | Step::Dock => tiles(m, st, step),
        Step::Wallpaper => gallery(m, st),
        Step::Accent => accents(m, st),
        Step::Missing => missing(m),
    };
    let stage = ui::column(vec![stage.expand(true)]).with(|s| (s.width, s.height) = (Some(STAGE.0), Some(STAGE.1))).transition(STAGE_KEY).key(STAGE_KEY);
    let window = p::window(None, vec![p::heading(step.title(), None, vec![close]), stage, footer(m)]).with(|s| s.fill(look::ground()));
    ui::overlay(vec![window.halign(Align::Center).valign(Align::Center)])
}

/// Back, how far it is, and on.
fn footer(m: &Model) -> Element<Msg> {
    const WIDE: f32 = 132.0;
    let last = m.at + 1 >= m.steps.len().max(1) && (m.step() == Step::Missing || m.missing.needs.is_empty());
    let wide = |e: Element<Msg>| e.with(|s| s.width = Some(WIDE));
    let back = if m.at == 0 {
        ui::row(vec![])
    } else {
        p::named(Over::Window, Is::Plain, None, tr("Atrás", "Back"), act(Act::Go(-1))).key("welcome-back")
    };
    // Beside a white one a gray one looks like it can't be pressed: on glass it is the accent.
    let main = if theme::is_glass() { Is::On(1.0) } else { Is::Main };
    let next = p::named(Over::Window, main, None, if last { tr("Listo", "Done") } else { tr("Siguiente", "Next") }, act(Act::Go(1)));
    let steps = if m.step() == Step::Missing { 0 } else { m.steps.iter().filter(|s| **s != Step::Missing).count() };
    let dots = (0..steps).map(|i| {
        let here = i == m.at;
        ui::row(vec![]).valign(Align::Center).with(|s| {
            (s.width, s.height) = (Some(if here { 20.0 } else { 8.0 }), Some(8.0));
            s.radius = Radius::all(4.0);
            s.background = Some(if here { k::accent_ink() } else { p::dots() });
        })
    });
    let dots = ui::row(dots.collect()).spacing(6.0).halign(Align::Center).valign(Align::Center);
    ui::row(vec![wide(back), dots.expand(true), wide(next.key("welcome-next"))]).with(|s| s.height = Some(size::MAIN))
}

/// `e` is choice `i`: its click, its place for the keyboard, and what the desktop
/// does while something is on it.
fn picks(e: Element<Msg>, i: usize) -> Element<Msg> {
    e.key(key_of(i)).on_hover(move |on| act(Act::Over(i, on)))
}
fn grid(m: &Model, st: &State) -> Nav {
    Nav::Grid(key_of(chosen(m, st).unwrap_or(0)).into())
}

/// The screen of each choice, and its name.
fn tiles(m: &Model, st: &State, step: Step) -> Element<Msg> {
    let now = chosen(m, st);
    let list = choices(m, st);
    let wide = ((STAGE.0 - (list.len() - 1) as f32 * size::GAP) / list.len() as f32 - 32.0).floor();
    let cells = list.into_iter().enumerate().map(|(i, c)| {
        let on = now == Some(i);
        let ink = if on { k::text() } else { k::text2() };
        let picture = match step {
            Step::Bar => look::hanging(BarPos::parse(&c.id).unwrap_or(BarPos::Top), ink, wide),
            Step::Theme => papers(&c.id, wide),
            _ => docked(st, &c.id, ink, wide),
        };
        let name = k::label(c.name, size::SAYS, FontWeight::Bold).halign(Align::Center);
        let face = ui::column(vec![picture, name]).spacing(14.0);
        let is = Is::chosen(&format!("{WINDOW}/{}", c.id), on);
        let tile = p::faced(Over::Window, is, face, act(Act::Pick(i))).with(|s| {
            (s.width, s.height) = (None, Some(STAGE.1));
            s.radius = Radius::all(size::CARD_R);
        });
        picks(tile, i)
    });
    ui::row(cells.collect()).spacing(size::GAP).homogeneous(true).nav(grid(m, st))
}

/// The corners of a screen, as `look::hanging` has them.
const CORNER: f32 = 8.0;

/// A screen in the dark, in the light, or half and half.
fn papers(which: &str, wide: f32) -> Element<Msg> {
    let tall = (wide * 0.625).round();
    let paper = |light: bool, wide: f32, [l, r]: [f32; 2]| {
        let t = theme::palette().tones();
        let of = |c: Pair| Color::hex(if light { c.1 } else { c.0 });
        // On glass, its card and what is behind: the hue of the accent, as light as a body is.
        let (back, front) = if theme::is_glass() {
            let a = k::accent();
            let hue = theme::Lch::of(u32::from_be_bytes([0, a.r, a.g, a.b]));
            let hue = theme::Lch { l: if light { 0.87 } else { 0.38 }, c: hue.c.clamp(0.04, 0.09), ..hue };
            (Color::hex(hue.rgb()), if light { Color::hex(0xffffff).alpha(0.5) } else { Color::hex(0).alpha(0.3) })
        } else {
            (of(t.bg), of(t.pane))
        };
        let line = |long: f32, c: Pair| {
            ui::row(vec![]).halign(Align::Start).with(|s| {
                (s.width, s.height, s.radius) = (Some((wide * long).round()), Some(6.0), Radius::all(3.0));
                s.background = Some(of(c));
            })
        };
        let card = ui::column(vec![line(0.5, t.text), line(0.32, t.dim), ui::spacer(), line(0.4, t.common)]).spacing(8.0).expand(true).with(|s| {
            s.padding = Edges::all(12.0);
            s.radius = Radius::all(6.0);
            s.background = Some(front);
        });
        ui::column(vec![card]).with(|s| {
            (s.width, s.height) = (Some(wide), Some(tall));
            s.padding = Edges::all(10.0);
            s.radius = Radius { tl: l, bl: l, tr: r, br: r };
            s.background = Some(back);
            // One like the window it is in would be lost there.
            s.border_width = 1.0;
            s.border_color = Some(of(t.line));
        })
    };
    let half = (wide / 2.0).floor();
    let e = match which {
        "dark" => paper(false, wide, [CORNER; 2]),
        "light" => paper(true, wide, [CORNER; 2]),
        _ => ui::row(vec![paper(true, half, [CORNER, 0.0]), paper(false, half, [0.0, CORNER])]),
    };
    e.halign(Align::Center)
}

/// The screen with its bar and its dock: out, half in, or none.
fn docked(st: &State, how: &str, ink: Color, wide: f32) -> Element<Msg> {
    let screen = look::hanging(st.pos, k::common_hover(), wide);
    let edge = dock_place::side(st.pos, &cfg::with(|s| s.s("dock.position")));
    if how == "none" {
        return ui::row(vec![screen]).halign(Align::Center);
    }
    let deep: f32 = if how == "hides" { 5.0 } else { 14.0 };
    let flat = matches!(edge, Side::Top | Side::Bottom);
    let long = (wide * if flat { 0.46 } else { 0.32 }).round();
    let r = deep.min(5.0);
    let shape = ui::row(vec![]).with(|s| {
        (s.width, s.height) = if flat { (Some(long), Some(deep)) } else { (Some(deep), Some(long)) };
        s.radius = match edge {
            Side::Left => Radius { tl: 0.0, tr: r, br: r, bl: 0.0 },
            Side::Right => Radius { tl: r, tr: 0.0, br: 0.0, bl: r },
            _ => Radius { tl: r, tr: r, br: 0.0, bl: 0.0 },
        };
        s.background = Some(ink);
    });
    let (x, y) = match edge {
        Side::Left => (Align::Start, Align::Center),
        Side::Right => (Align::End, Align::Center),
        _ => (Align::Center, Align::End),
    };
    ui::row(vec![ui::overlay(vec![screen, shape.halign(x).valign(y)])]).halign(Align::Center)
}

/// A color and its name. The chosen one has a ring, as in the menus: the full
/// accent is what all of them are showing.
fn accents(m: &Model, st: &State) -> Element<Msg> {
    let now = chosen(m, st);
    let (.., colors) = cfg::with(|s| wallpapers::accents_of(s, st));
    let list = choices(m, st);
    let rows = list.len().div_ceil(ACCENTS).max(3) as f32;
    let high = ((STAGE.1 - (rows - 1.0) * size::GAP) / rows).floor().max(size::MAIN);
    let mut cells: Vec<Element<Msg>> = list
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let (dark, light) = colors.iter().find(|(n, _)| *n == c.id).map(|(_, c)| *c).unwrap_or_default();
            let on = now == Some(i);
            let disc = disc(Color::hex(if theme::is_light() { light } else { dark }), on, c.id == "wallpaper");
            let name = k::label(c.name, size::NAME, FontWeight::Bold).valign(Align::Center).expand(true);
            // (In a theme of ink the accent would be under its own disc.)
            let is = match theme::is_glass() {
                true => Is::chosen(&format!("{WINDOW}/accent/{}", c.id), on),
                false if on => Is::Main,
                false => Is::Plain,
            };
            let e = p::faced(Over::Window, is, ui::row(vec![disc, name]).spacing(9.0), act(Act::Pick(i))).with(|s| {
                (s.width, s.height) = (None, Some(high));
                s.padding = Edges::vh(0.0, 10.0);
            });
            let mut e = picks(e, i);
            // From the start of its box, or the discs would not be in a line.
            if let ui::Kind::Box { children, .. } = &mut e.kind {
                children.iter_mut().for_each(|c| c.halign = Align::Fill);
            }
            e
        })
        .collect();
    while cells.len() % ACCENTS != 0 {
        cells.push(ui::spacer());
    }
    lines(cells, ACCENTS).nav(grid(m, st))
}

fn disc(color: Color, on: bool, of_wallpaper: bool) -> Element<Msg> {
    const DISC: f32 = 26.0;
    let glyph = of_wallpaper.then(|| k::glyph(k::g::IMAGE, 15.0).with(|s| (s.color, s.raw_color) = (Some(super::notch::pieces::on_swatch(color)), true)).expand(true));
    let disc = ui::row(glyph.into_iter().collect()).with(|s| {
        (s.width, s.height) = (Some(DISC), Some(DISC));
        (s.radius, s.background) = (Radius::all(DISC / 2.0), Some(color));
    });
    ui::row(vec![disc]).valign(Align::Center).with(|s| {
        s.padding = Edges::all(3.0);
        s.border_width = 2.5;
        s.border_color = Some(if on { k::text() } else { Color::TRANSPARENT });
        s.radius = Radius::all(DISC / 2.0 + 5.5);
    })
}

fn lines(cells: Vec<Element<Msg>>, columns: usize) -> Element<Msg> {
    let mut rows = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        rows.push(ui::row(cells.by_ref().take(columns).collect()).spacing(size::GAP).homogeneous(true));
    }
    ui::column(rows).spacing(size::GAP)
}

/// The pictures of the folder, and under them which folder.
fn gallery(m: &Model, st: &State) -> Element<Msg> {
    let (now, all) = (chosen(m, st), pictures(st));
    // Two lines, or one of bigger ones when there are only a few.
    let (columns, rows) = if all.len() < COLUMNS { (COLUMNS - 1, 1.0) } else { (COLUMNS, 2.0) };
    let wide = ((STAGE.0 - k::PAD - (columns - 1) as f32 * size::GAP) / columns as f32).floor();
    let high = ((STAGE.1 - size::MAIN - rows * size::GAP) / rows).floor().min((wide * 0.625).round());
    let cells: Vec<Element<Msg>> = all
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let thumb = w["thumb"].as_str().unwrap_or("");
            let picture = if thumb.is_empty() { ui::row(vec![]) } else { ui::image(thumb, true) };
            let picture = picture.with(|s| {
                (s.width, s.height) = (Some(wide - 10.0), Some(high - 10.0));
                s.radius = Radius::all(size::BOX_R - 5.0);
                s.background = Some(k::common());
            });
            let e = ui::row(vec![picture]).on_click(act(Act::Pick(i))).nav(Nav::Picture).with(|s| {
                (s.border_width, s.padding) = (3.0, Edges::all(2.0));
                s.radius = Radius::all(size::BOX_R);
                s.border_color = Some(if now == Some(i) { k::accent_ink() } else { Color::TRANSPARENT });
            });
            let over = ui::Style { border_color: Some(if now == Some(i) { k::accent_ink() } else { k::text3() }), ..ui::Style::new() };
            picks(e.hover(over), i)
        })
        .collect();
    let some = !cells.is_empty();
    let grid = if some {
        let mut rows = lines(cells, columns).nav(grid(m, st));
        if let ui::Kind::Box { children, .. } = &mut rows.kind {
            // As wide as they are, also in a line that isn't whole.
            children.iter_mut().for_each(|r| r.halign = Align::Start);
        }
        k::scroll("welcome-pictures", rows)
    } else if st.topic("wallpapers").is_null() {
        ui::spacer()
    } else {
        k::empty(k::g::IMAGE, tr("Sin imágenes", "No pictures"))
    };
    let dir = crate::services::wallpaper::wallpapers_dir();
    let folders = m.folders.iter().enumerate().map(|(i, f)| {
        let on = *f == dir;
        let name = if *f == drawn::dir() { tr("Colores", "Colors").into() } else { f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
        let e = p::named(Over::Window, Is::chosen(&format!("{WINDOW}/folder/{name}"), on), None, &name, act(Act::Folder(i)));
        e.key(format!("welcome-folder-{i}")).tooltip(f.display().to_string())
    });
    let other = p::named(Over::Window, Is::Plain, Some(FOLDER), tr("Otra carpeta", "Another folder"), act(Act::Browse)).key("welcome-browse");
    let folders = ui::row(folders.chain([other]).collect()).spacing(size::BETWEEN);
    ui::column(vec![grid.expand(true), folders]).spacing(size::GAP)
}
const FOLDER: &str = "\u{e24a}";

/// What isn't here, and what to type to have it: a click copies it.
fn missing(m: &Model) -> Element<Msg> {
    const ROW: f32 = 34.0;
    let rows = m.missing.needs.iter().map(|n| {
        let what = p::dimmed(k::label(n.what(), size::NAME, FontWeight::Normal)).valign(Align::Center);
        ui::row(vec![k::label(n.label(), size::NAME, FontWeight::Bold).valign(Align::Center).expand(true), what]).with(|s| {
            s.height = Some(ROW);
            s.padding = Edges::vh(0.0, size::ENDS);
        })
    });
    let list = k::scroll("welcome-missing", ui::column(rows.collect()));
    let typed = m.missing.typed.iter().enumerate().map(|(i, line)| {
        let text = k::label(line, size::SMALL, FontWeight::Normal).valign(Align::Center).with(|s| s.font = Some(Font::Mono)).expand(true);
        let glyph = p::row_icon(if m.copied == Some(i) { k::g::CHECK } else { k::g::COPY });
        p::boxed(Over::Window, Is::Plain, size::MAIN, vec![text, glyph], act(Act::Copy(i))).key(format!("welcome-copy-{i}")).tooltip(tr("Copiar", "Copy"))
    });
    ui::column(vec![list.expand(true)].into_iter().chain(typed).collect()).spacing(size::BETWEEN)
}

/// Ajustes → General.
pub fn again(_: &State, _: &Settings) -> Element<Msg> {
    const TURNS: &str = "\u{f0450}";
    settings_other::text_button(TURNS, tr("Abrir", "Open"), Msg::Show(WINDOW), "settings_welcome")
}

#[cfg(test)]
#[path = "welcome_tests.rs"]
mod tests;
