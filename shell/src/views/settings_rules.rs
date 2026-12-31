//! Ajustes → Ventanas → Apps: where the windows of each app open, a row for
//! each one (`services/rules.rs`). Its workspace and its size unfold under it;
//! the app is picked from the ones that are open and installed, by its icon
//! and name: the class of a window is never asked for.
//!
//! Everything here is a piece of the menus (`notch/pieces.rs`), so nothing to
//! click is under 45 px.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;

use super::notch::pieces::{self as p, size, Is, Over};
use super::notch::pour::{self, Mouth};
use super::notch::{kit as k, launcher};
use super::settings::{natural_width, row_width, WINDOW};
use super::settings_look as look;
use super::settings_p2 as p2;
use super::{Msg, State};
use crate::services::apps;
use crate::services::rules::{self, Rule, Size, KEY};
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::ui::{self, icons as ic, Align, Edges, Element, Radius};

/// `Msg::Input` field of the apps to pick from.
pub const FIND: &str = "settings_rules_find";
/// Rows of that list drawn at most: the search narrows it.
const MOST: usize = 60;
/// With less than this the controls of a row go under its name.
const ONE_LINE: f32 = 500.0;
const SPACE: f32 = 92.0;
const NOWHERE: &str = "\u{e3de}"; // prohibit

/// What unfolds under a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Space,
    Size,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Unfold that of the rule of this app, or fold it.
    Unfold(String, Part),
    Float(String, bool),
    /// The list of the apps, up or gone.
    Pick(bool),
    /// This app, and what its open windows are called.
    Add(String, Vec<String>),
    Remove(String),
    Undo,
}

#[derive(Default)]
struct Ui {
    open: Option<(String, Part)>,
    picking: bool,
    query: String,
    /// The last one that was taken away, and its place.
    gone: Option<(usize, Rule)>,
    /// Name and icon of the app of each rule, with this index of the apps.
    known: (u64, HashMap<String, Face>),
}

/// What an app is called and its icon.
type Face = (String, Option<String>);

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

thread_local! {
    /// What of this row the page shows, from its top: a rule out of it is an empty box as
    /// tall. There may be dozens, all in one row of the page. None: all of them.
    pub static BAND: std::cell::Cell<Option<(f32, f32)>> = const { std::cell::Cell::new(None) };
}

pub fn reset_ui() {
    UI.with(|u| *u.borrow_mut() = Ui::default());
}

pub fn picking() -> bool {
    UI.with(|u| u.borrow().picking)
}

pub fn set_query(q: String) {
    UI.with(|u| u.borrow_mut().query = q);
}

fn msg(act: Act) -> Msg {
    Msg::Rules(act)
}

fn save(rules: &[Rule]) -> Msg {
    Msg::Setting(KEY, Val::Str(rules::write(rules)))
}

/// The rules with one part of the one of `app` as `f` leaves it.
fn change(rules: &[Rule], app: &str, f: impl FnOnce(&mut Rule)) -> Msg {
    let mut rules = rules.to_vec();
    if let Some(r) = rules.iter_mut().find(|r| r.app() == app) {
        f(r);
    }
    save(&rules)
}

pub fn act(act: Act) -> Vec<Msg> {
    let mut rules = cfg::with(rules::of);
    UI.with(|u| {
        let u = &mut *u.borrow_mut();
        match act {
            Act::Unfold(app, part) => {
                let what = Some((app, part));
                u.open = if u.open == what { None } else { what };
                pour::fades(WINDOW)
            }
            Act::Float(app, on) => {
                // How big is the next thing to say; off, there is nothing to.
                let size = Some((app.clone(), Part::Size));
                if on {
                    u.open = size;
                } else if u.open == size {
                    u.open = None;
                }
                vec![change(&rules, &app, |r| r.float = on.then_some(Size::Own))]
            }
            Act::Pick(on) => {
                (u.picking, u.query) = (on, String::new());
                Vec::new()
            }
            Act::Add(app, seen) => {
                (u.picking, u.query, u.gone) = (false, String::new(), None);
                u.open = Some((app.clone(), Part::Space));
                vec![save(&rules::added(rules, &app, &seen))]
            }
            Act::Remove(app) => {
                let Some(at) = rules.iter().position(|r| r.app() == app) else { return Vec::new() };
                u.gone = Some((at, rules.remove(at)));
                u.open = None;
                vec![save(&rules)]
            }
            Act::Undo => {
                let Some((at, rule)) = u.gone.take() else { return Vec::new() };
                if rules.iter().all(|r| r.app() != rule.app()) {
                    rules.insert(at.min(rules.len()), rule);
                }
                vec![save(&rules)]
            }
        }
    })
}

// ---------------------------------------------------------------- the rows

/// Beside the title of the card.
pub fn corner(_: &State) -> Vec<Element<Msg>> {
    let add = p::named(Over::Card, Is::Main, Some(k::g::PLUS), tr("Agregar app", "Add app"), msg(Act::Pick(true)));
    vec![add.key("settings_rules_add").valign(Align::Center)]
}

/// The app of a rule, as the launcher has it; without an entry, the class.
fn face(rule: &Rule) -> Face {
    let index = apps::index();
    let now = index.as_ref().map_or(0, |i| i.generation);
    UI.with(|u| {
        let (at, known) = &mut u.borrow_mut().known;
        if *at != now {
            known.clear();
            *at = now;
        }
        let find = || {
            let app = index.as_ref().and_then(|i| apps::known_as(i, &rule.who));
            app.map_or_else(|| (rule.classes().first().map_or("", |c| c).to_owned(), None), |a| (a.entry.name.clone(), a.icon.clone()))
        };
        known.entry(rule.app().to_owned()).or_insert_with(find).clone()
    })
}

pub fn control(st: &State, s: &Settings) -> Element<Msg> {
    let rules = rules::of(s);
    let (open, gone) = UI.with(|u| (u.borrow().open.clone(), u.borrow().gone.clone()));
    let room = row_width(st);
    // Closed, all are as tall. The title is over the first one, and what is unfolded moves the
    // ones after it: that much more is built.
    let tall = if room >= ONE_LINE { size::MAIN } else { 2.0 * size::MAIN + size::BETWEEN };
    let (over, step) = (if open.is_some() { 480.0 } else { 120.0 }, tall + size::BETWEEN);
    let band = BAND.get();
    let seen = |i: usize| band.is_none_or(|(top, bottom)| i as f32 * step + tall + over > top && (i as f32) * step < bottom);
    let one = |(i, r): (usize, &Rule)| {
        if seen(i) || open.as_ref().is_some_and(|(app, _)| app == r.app()) {
            row(s, &rules, r, open.as_ref(), room)
        } else {
            ui::row(vec![]).with(|s| s.height = Some(tall))
        }
    };
    let mut rows: Vec<_> = rules.iter().enumerate().map(one).collect();
    if let Some((at, rule)) = gone.filter(|(_, g)| rules.iter().all(|r| r.app() != g.app())) {
        rows.insert(at.min(rows.len()), removed(&rule));
    }
    if rows.is_empty() {
        return p2::empty(tr("Ninguna app todavía", "No apps yet"));
    }
    ui::column(rows).spacing(size::BETWEEN)
}

/// The icon and the name, which takes the room there is.
fn who(rule: &Rule) -> Element<Msg> {
    let (name, icon) = face(rule);
    ui::row(vec![launcher::icon(icon.as_deref(), 1.0), p::row_name(&name)]).spacing(size::AIR).expand(true).with(|s| s.height = Some(size::MAIN))
}

/// Where a rule that was just taken away was.
fn removed(rule: &Rule) -> Element<Msg> {
    let undo = p::named(Over::Card, Is::Main, Some(k::g::UNDO), tr("Deshacer", "Undo"), msg(Act::Undo)).key("settings_rules_undo");
    ui::row(vec![who(rule).with(|s| s.opacity = 0.5), undo]).spacing(size::BETWEEN).key("settings_rules_gone")
}

/// A value with what unfolds the others.
fn value(parts: Vec<Element<Msg>>, t: f32, msg: Msg) -> Element<Msg> {
    let caret = p::dimmed(k::caret(t)).valign(Align::Center);
    let face = ui::row(parts.into_iter().chain([caret]).collect()).spacing(6.0);
    p::faced(Over::Card, Is::Plain, face, msg).with(|s| (s.width, s.padding) = (None, Edges::vh(0.0, size::SIDES)))
}

fn row(s: &Settings, rules: &[Rule], rule: &Rule, open: Option<&(String, Part)>, room: f32) -> Element<Msg> {
    let app = rule.app();
    let how = |part: Part| pour::open(&format!("{WINDOW}/rules/{app}/{part:?}"), open.is_some_and(|(a, p)| a == app && *p == part));
    let (spaces, sizes) = (how(Part::Space), how(Part::Size));
    let bold = |t: &str| k::label(t, size::NAME, ui::FontWeight::Bold).valign(Align::Center);
    let unfold = |part| msg(Act::Unfold(app.to_owned(), part));

    let on = rule.float.is_some();
    let float = p::switched(Over::Card, size::MAIN, &format!("{WINDOW}/rules/{app}/float"), tr("Flotar", "Float"), on, true, msg(Act::Float(app.to_owned(), !on)));
    let float = float.key(format!("settings_rules_float_{app}")).expand(false);
    let glyph = |c: &str| k::glyph(c, size::NAMED_ICON).valign(Align::Center);
    let space = match rule.space {
        0 => vec![p::dimmed(glyph(ic::WORKSPACES)).expand(true)],
        n => vec![glyph(ic::WORKSPACES), bold(&n.to_string()).expand(true)],
    };
    let space = value(space, spaces, unfold(Part::Space)).with(|s| s.width = Some(SPACE)).key(format!("settings_rules_space_{app}")).tooltip("Workspace");
    let remove = p::lesser(Over::Card, k::g::TRASH, msg(Act::Remove(app.to_owned()))).key(format!("settings_rules_remove_{app}")).tooltip(tr("Quitar", "Remove"));

    let size_of = rule.float.map(|now| value(vec![bold(name(now))], sizes, unfold(Part::Size)).key(format!("settings_rules_size_{app}")));
    // Where the two of them are from the end of the line, for what comes out of them.
    let wide = room >= ONE_LINE;
    let end = if wide { size::MAIN + size::BETWEEN } else { 0.0 };
    let space_at = Mouth::before(end, SPACE, room);
    let (mut float, mut size_of, mut size_at) = (float, size_of, Mouth::WHOLE);
    if let Some(e) = size_of.take_if(|_| sizes > 0.0 && sizes < 1.0) {
        let (own, e) = natural_width(e);
        let (beside, f) = natural_width(float);
        size_at = Mouth::before(end + SPACE + beside + 2.0 * size::BETWEEN, own, room);
        (size_of, float) = (Some(e), f);
    }
    let line = |parts: Vec<Element<Msg>>| ui::row(parts).spacing(size::BETWEEN);
    let mut lines = if wide {
        vec![line([Some(who(rule)), size_of, Some(float), Some(space), Some(remove)].into_iter().flatten().collect())]
    } else {
        let under = [Some(ui::spacer()), size_of, Some(float), Some(space)];
        vec![line(vec![who(rule), remove]), line(under.into_iter().flatten().collect())]
    };
    if spaces > 0.0 {
        lines.push(pour::pour(spaces, size::MAIN + size::BETWEEN, size::BETWEEN, space_at, where_to(s, rules, rule, room)));
    }
    if sizes > 0.0 {
        let (tall, all) = how_big(rules, rule, room);
        lines.push(pour::pour(sizes, tall + size::BETWEEN, size::BETWEEN, size_at, vec![all]));
    }
    ui::column(lines).key(format!("settings_rules_{app}"))
}

/// A line that has a gap over it, inside of what it unfolds with.
fn below(e: Element<Msg>, tall: f32) -> Element<Msg> {
    ui::column(vec![e.with(|s| (s.height, s.margin.top) = (Some(tall), size::BETWEEN))])
}

/// The workspaces the bar shows, and whether it takes the user there. The
/// first cell is none of them.
fn where_to(s: &Settings, rules: &[Rule], rule: &Rule, room: f32) -> Vec<Element<Msg>> {
    let app = rule.app();
    let shown = (s.workspace_count().clamp(1, i64::from(rules::SPACES)) as u8).max(rule.space);
    let cell = |n: u8| p::Cell {
        key: format!("settings_rules_{app}_{n}"),
        icon: (n == 0).then_some(NOWHERE),
        name: if n == 0 { tr("Donde esté", "Wherever I am").to_owned() } else { n.to_string() },
        msg: change(rules, app, |r| r.space = n),
    };
    // Narrow, in two lines: none of them under its size.
    let all: Vec<u8> = (0..=shown).collect();
    let fits = ((room + size::BETWEEN) / (size::LEAST + size::BETWEEN)).floor().max(1.0) as usize;
    let per = if all.len() <= fits { all.len() } else { all.len().div_ceil(2) };
    let line = |(i, some): (usize, &[u8])| {
        let sel = some.iter().position(|n| *n == rule.space);
        below(cells(&format!("{WINDOW}/rules/{app}/cells{i}"), sel, some.iter().map(|n| cell(*n)).collect()), size::MAIN)
    };
    let mut lines: Vec<_> = all.chunks(per).enumerate().map(line).collect();
    if rule.space > 0 {
        let go = change(rules, app, |r| r.stay = !r.stay);
        let go = p::switched(Over::Card, size::MAIN, &format!("{WINDOW}/rules/{app}/follow"), tr("Llevarme ahí al abrirla", "Go there when it opens"), !rule.stay, true, go);
        lines.push(below(go.key(format!("settings_rules_follow_{app}")), size::MAIN));
    }
    lines
}

/// The first one says it with its picture, the others with their number.
fn cells(glide: &str, sel: Option<usize>, all: Vec<p::Cell>) -> Element<Msg> {
    p::cells(Over::Card, glide, sel, false, all)
}

pub fn name(size: Size) -> &'static str {
    match size {
        Size::Own => tr("Su tamaño", "Its own size"),
        Size::Small => tr("Chica", "Small"),
        Size::Medium => tr("Mediana", "Medium"),
        Size::Large => tr("Grande", "Large"),
    }
}

/// Each size drawn on a screen, and how tall they are.
fn how_big(rules: &[Rule], rule: &Rule, room: f32) -> (f32, Element<Msg>) {
    let wide = look::picture_width(Size::ALL.len(), room);
    let (_, icon) = face(rule);
    let one = |&size: &Size| {
        let on = rule.float == Some(size);
        (size.word(), name(size), on, change(rules, rule.app(), |r| r.float = Some(size)), screen(size, on, wide, icon.as_deref()))
    };
    let all = || look::pictures(&format!("{KEY}.{}", rule.app()), Size::ALL.iter().map(one).collect());
    let tall = ui::whole(ui::measure(all(), room).1);
    (tall, below(all(), tall))
}

/// A screen with its windows, and the one that floats over them. In the size it
/// asks for, there is only the app.
fn screen(size: Size, on: bool, wide: f32, icon: Option<&str>) -> Element<Msg> {
    let tall = (wide * 0.625).round();
    let tile = || {
        ui::row(vec![]).expand(true).with(|s| {
            s.radius = Radius::all(4.0);
            s.background = Some(k::common());
        })
    };
    let behind = ui::row(vec![tile(), tile()]).spacing(4.0).expand(true).with(|s| s.padding = Edges::all(4.0));
    let over = match size.part() {
        None => launcher::icon(icon, 1.0),
        Some((w, h)) => ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some((wide * w as f32).round()), Some((tall * h as f32).round()));
            s.radius = Radius::all(5.0);
            s.background = Some(if on { k::accent() } else { k::text2() });
        }),
    };
    ui::overlay(vec![behind, over.halign(Align::Center).valign(Align::Center)]).halign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(wide), Some(tall));
        s.radius = Radius::all(8.0);
        s.background = Some(k::bg());
    })
}

// ---------------------------------------------------------------- the app

/// One of the apps to pick from.
struct Found {
    app: String,
    /// The classes of its windows, if it is open.
    seen: Vec<String>,
    face: Face,
}

/// The apps with windows, in the order of the workspaces.
fn running(st: &State, index: Option<&apps::Index>) -> Vec<Found> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut all: Vec<Found> = Vec::new();
    let spaces = st.topic("wm")["workspaces"].as_array().into_iter().flatten();
    for w in spaces.flat_map(|s| s["apps"].as_array().into_iter().flatten()) {
        // The desktop id without its end, or the class if it has no entry.
        let (id, class) = (text(&w["class"]), text(&w["instance"]));
        if id.is_empty() || id.starts_with("nosbar") {
            continue;
        }
        let entry = index.and_then(|i| i.apps.iter().find(|a| a.entry.id.strip_suffix(".desktop") == Some(&id)));
        let app = entry.map_or_else(|| id.clone(), |a| a.entry.id.clone());
        if let Some(f) = all.iter_mut().find(|f| f.app == app) {
            if !f.seen.contains(&class) {
                f.seen.push(class);
            }
            continue;
        }
        let face = entry.map_or((id, None), |a| (a.entry.name.clone(), a.icon.clone()));
        all.push(Found { app, seen: vec![class], face });
    }
    all
}

/// The open ones, and all that are installed, as many as match.
fn choices(st: &State, query: &str) -> (Vec<Found>, Vec<Found>) {
    let index = apps::index();
    let mut open = running(st, index.as_deref());
    let hits = index.as_ref().map(|i| apps::search(i, query)).unwrap_or_default();
    let Some(index) = index else { return (open, Vec::new()) };
    let found: Vec<Found> = hits
        .iter()
        .map(|(_, i)| &index.apps[*i].entry.id)
        .zip(hits.iter().map(|(_, i)| &index.apps[*i]))
        .filter(|(id, _)| open.iter().all(|o| o.app != **id))
        .take(MOST)
        .map(|(id, a)| Found { app: id.clone(), seen: Vec::new(), face: (a.entry.name.clone(), a.icon.clone()) })
        .collect();
    if !query.trim().is_empty() {
        let word = apps::fold(query);
        let named = |f: &Found| apps::fold(&f.face.0).windows(word.len().max(1)).any(|w| w == word);
        open.retain(|f| named(f) || hits.iter().any(|(_, i)| index.apps[*i].entry.id == f.app));
    }
    (open, found)
}

/// Enter in the search: the first one.
pub fn pick_first(st: &State) -> Option<Msg> {
    let query = UI.with(|u| u.borrow().query.clone());
    let (open, rest) = choices(st, &query);
    open.into_iter().chain(rest).next().map(|f| msg(Act::Add(f.app, f.seen)))
}

/// The list of the apps, over the window.
pub fn picker(st: &State) -> Option<Element<Msg>> {
    if !picking() {
        return None;
    }
    let query = UI.with(|u| u.borrow().query.clone());
    let (open, rest) = choices(st, &query);
    let one = |f: Found| {
        let key = format!("settings_rules_pick_{}", f.app);
        let parts = vec![launcher::icon(f.face.1.as_deref(), 1.0), p::row_name(&f.face.0)];
        p::row(Over::Window, Is::Plain, size::MAIN, parts, msg(Act::Add(f.app, f.seen))).key(key)
    };
    let mut rows = Vec::new();
    let both = !open.is_empty() && !rest.is_empty();
    for (title, some) in [(tr("Abiertas", "Open"), open), (tr("Instaladas", "Installed"), rest)] {
        if both {
            rows.push(p::section(title));
        }
        rows.extend(some.into_iter().map(one));
    }
    let list = if rows.is_empty() {
        k::empty(k::g::MAGNIFIER, tr("Sin resultados", "No results"))
    } else {
        k::scroll("settings_rules_list", ui::column(rows).spacing(size::ROWS).with(|s| s.padding.right = size::AIR))
    };
    let find = k::search(FIND, &query, k::g::MAGNIFIER, "").expand(true);
    let close = p::lesser(Over::Window, k::g::X, msg(Act::Pick(false))).key("settings_rules_close").tooltip(tr("Cerrar", "Close"));
    let tall = (super::settings::panel_height(st) - 2.0 * 48.0).min(560.0);
    Some(p2::asked(
        vec![ui::row(vec![find, close]).spacing(size::BETWEEN), list.expand(true)],
        msg(Act::Pick(false)),
        |s| {
            (s.width, s.height) = (Some(440.0), Some(tall));
            s.padding = Edges::all(size::AIR);
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::super::focus::clicks::small;
    use super::super::{settings as page, ShellApp};
    use super::*;
    use crate::services::hypr;
    use crate::ui::{tween, App, Screen};
    use serde_json::json;

    const RULES: &str = "spotify.desktop|Spotify=5 stay, org.gnome.Calculator.desktop=float, kitty.desktop=1, org.gnome.Nautilus.desktop|nautilus|thunar=float medium, just.added.desktop=";

    fn app(rules: &str) -> ShellApp {
        hypr::pretend(&["aspecto", "reglas.poner"]);
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), (KEY, rules)] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        reset_ui();
        let mut app = ShellApp::new();
        app.st.screen = Screen { width: 1920, height: 1200 };
        app.st.open.insert(WINDOW);
        app.st.ui.insert(page::SECTION_KEY, page::SECTIONS.iter().position(|s| s.id == "windows").unwrap() as i64);
        app.st.topics.insert("wm", json!({"workspaces": [
            // Apps that nobody has: another test may have read the ones of this machine.
            {"id": 1, "apps": [{"class": "zz-term", "instance": "zz-term", "title": "~"}, {"class": "nosbar-editor", "instance": "", "title": ""}]},
            {"id": 2, "apps": [{"class": "burp-StartBurp", "instance": "burp-StartBurp", "title": ""}, {"class": "zz-term", "instance": "zz-float", "title": ""}]},
        ]}));
        app
    }
    fn end() {
        hypr::pretend(&[]);
        reset_ui();
        cfg::install(Settings::builtin());
    }
    fn now() -> Vec<Rule> {
        cfg::with(rules::of)
    }
    fn rule(app: &str) -> Rule {
        now().into_iter().find(|r| r.app() == app).unwrap()
    }
    fn view(app: &ShellApp) -> Element<Msg> {
        tween::at_rest(|| App::view(app, WINDOW, app.st.screen))
    }
    /// Press what has this key.
    fn press(app: &mut ShellApp, key: &str) {
        fn find(e: &Element<Msg>, key: &str) -> Option<Msg> {
            if e.key.as_deref() == Some(key) {
                return e.on_click.clone();
            }
            let all: Vec<&Element<Msg>> = match &e.kind {
                ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().collect(),
                ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).collect(),
                ui::Kind::Scroll { child, .. } => vec![child],
                _ => Vec::new(),
            };
            all.into_iter().find_map(|c| find(c, key))
        }
        let msg = find(&view(app), key).unwrap_or_else(|| panic!("nothing to press in {key}"));
        app.update(msg);
    }

    /// Spotify on workspace 5 and the calculator floating, with nothing typed
    /// but a search.
    #[test]
    fn an_app_is_given_its_place() {
        let mut a = app("");
        press(&mut a, "settings_rules_add");
        assert!(picking());
        // What is open is on top, each app once, and never the bar's windows.
        let open: Vec<_> = running(&a.st, None).into_iter().map(|f| (f.app, f.seen)).collect();
        assert_eq!(open, [("zz-term".to_owned(), vec!["zz-term".to_owned(), "zz-float".into()]), ("burp-StartBurp".into(), vec!["burp-StartBurp".into()])]);
        press(&mut a, "settings_rules_pick_burp-StartBurp");
        assert!(!picking() && now()[0].app() == "burp-StartBurp", "an app without an entry can be picked while it is open");
        // Its workspaces are already unfolded.
        press(&mut a, "settings_rules_burp-StartBurp_5");
        assert_eq!((rule("burp-StartBurp").space, rule("burp-StartBurp").stay), (5, false));
        press(&mut a, "settings_rules_follow_burp-StartBurp");
        assert!(rule("burp-StartBurp").stay);
        press(&mut a, "settings_rules_burp-StartBurp_0");
        assert_eq!(rule("burp-StartBurp").space, 0);

        press(&mut a, "settings_rules_add");
        a.update(Msg::Input(FIND, "zz-t".into()));
        a.update(Msg::Submit(FIND));
        assert_eq!((now()[0].app(), now().len()), ("zz-term", 2), "Enter takes the first one, and it goes on top");
        assert!(rule("zz-term").is_for("zz-float"), "with what its windows are called");
        press(&mut a, "settings_rules_float_zz-term");
        assert_eq!(rule("zz-term").float, Some(Size::Own));
        press(&mut a, &format!("settings_seg_{KEY}.zz-term_large"));
        assert_eq!(rule("zz-term").float, Some(Size::Large));
        press(&mut a, "settings_rules_float_zz-term");
        assert_eq!(rule("zz-term").float, None);
        // Again the same one: there is nothing to add.
        a.update(msg(Act::Add("zz-term".into(), Vec::new())));
        assert_eq!(now().len(), 2);
        end();
    }

    #[test]
    fn one_that_was_taken_away_comes_back_to_its_place() {
        let mut a = app(RULES);
        let was = now();
        press(&mut a, "settings_rules_remove_kitty.desktop");
        assert_eq!(now().len(), was.len() - 1);
        press(&mut a, "settings_rules_undo");
        assert_eq!(now(), was);
        // Only the last one, and not once the page was closed.
        press(&mut a, "settings_rules_remove_kitty.desktop");
        press(&mut a, "settings_rules_remove_spotify.desktop");
        press(&mut a, "settings_rules_undo");
        assert_eq!(now().len(), was.len() - 1);
        press(&mut a, "settings_rules_remove_spotify.desktop");
        reset_ui();
        assert!(act(Act::Undo).is_empty());
        end();
    }

    /// "Restablecer" is about the look of the windows.
    #[test]
    fn the_reset_of_the_page_leaves_them() {
        let mut a = app(RULES);
        let was = now();
        a.update(Msg::Setting("windows.radius", Val::Float(3.0)));
        a.update(Msg::SettingsReset("windows"));
        assert_eq!((now(), cfg::with(|s| s.window_radius())), (was, 12));
        end();
    }

    #[test]
    fn escape_closes_the_apps_first() {
        let mut a = app(RULES);
        a.update(msg(Act::Pick(true)));
        a.on_escape(WINDOW);
        assert!(!picking() && a.st.open.contains(WINDOW));
        end();
    }

    /// Everything to click is as big as in the menus, folded and unfolded, on
    /// a wide screen and on one that stands.
    #[test]
    fn nothing_here_is_small() {
        let mut a = app(RULES);
        a.update(Msg::Setting("workspaces.count", Val::Int(10)));
        let mut seen = 0;
        for (w, h) in [(1920, 1200), (1280, 800), (720, 1280)] {
            a.st.screen = Screen { width: w, height: h };
            for part in [None, Some(Part::Space), Some(Part::Size)] {
                for picker in [false, true] {
                    UI.with(|u| {
                        let u = &mut *u.borrow_mut();
                        u.open = part.map(|p| ("org.gnome.Nautilus.desktop".to_owned(), p));
                        u.gone = Some((1, Rule { who: vec!["gone.desktop".into()], ..Rule::default() }));
                        u.picking = picker;
                    });
                    for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6] {
                        let ours = |k: &str| k.contains("settings_rules") || k.contains(KEY);
                        assert!(page::rows(&a.st, a.st.ui(page::SECTION_KEY) as usize).contains(&"win_rules"));
                        let bad: Vec<_> = small(|| view(&a), (w as f32, h as f32), scale).into_iter().filter(|(k, ..)| ours(k)).collect();
                        assert!(bad.is_empty(), "{w}x{h} at {scale}, {part:?}, {picker}: {bad:?}");
                        seen += 1;
                    }
                }
            }
        }
        assert_eq!(seen, 90);
        end();
    }

    /// The page has them only where somebody applies them.
    #[test]
    fn they_are_shown_where_they_count() {
        let a = app(RULES);
        let windows = page::SECTIONS.iter().position(|s| s.id == "windows").unwrap();
        assert!(page::rows(&a.st, windows).contains(&"win_rules"));
        for q in ["workspace app", "flotante", "reglas"] {
            assert!(page::search(q).iter().any(|e| e.id == "win_rules"), "{q}");
        }
        hypr::pretend(&["aspecto"]);
        assert!(!page::rows(&a.st, windows).contains(&"win_rules"));
        end();
    }
}
