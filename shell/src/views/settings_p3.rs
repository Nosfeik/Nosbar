//! Ajustes: Notificaciones, Teclado y touchpad, Energía.
//!
//! The catalog rows live in `settings::ENTRIES`; this module draws their
//! controls (`control`) and turns the settings into the services' configs
//! (`apply`). Values that belong to a daemon (asusd's profiles and charge
//! limit, power-profiles-daemon's profile, the manual do not disturb switch)
//! are not settings: their controls send backend commands with `Msg::Run`
//! and show the live topic. On GNOME that is every keyboard, touchpad and
//! idle value (`gnome_control`): GNOME keeps them, and its own settings app
//! may change them at any time.

use std::cell::RefCell;

use super::notch::keys::row as example_row;
use super::notch::kit as k;
use super::settings::{select, stepper, switch};
use super::settings_look as look;
use super::{Msg, State};
use crate::services::notify_policy::{self as policy, Rule};
use crate::services::{input, notifications, power};
use crate::settings::{tr, Settings, Val};
use crate::theme as t;
use crate::ui::{self, Align, Edges, Element, Ellipsize, FontWeight, Kind, Radius, Style};
use serde_json::Value;

/// `keyboard.switch`, `keyboard.repeat` and power profile options for `select`.
pub const SWITCH_OPTS: &[(&str, &str, &str)] = &[
    ("super_space", "Super+Espacio", "Super+Space"),
    ("alt_shift", "Alt+Shift", "Alt+Shift"),
    ("ctrl_shift", "Ctrl+Shift", "Ctrl+Shift"),
    ("caps", "Bloq Mayús", "Caps Lock"),
];
pub const REPEAT_OPTS: &[(&str, &str, &str)] = &[
    ("slow", "Lenta", "Slow"),
    ("normal", "Normal", "Normal"),
    ("fast", "Rápida", "Fast"),
    ("very_fast", "Muy rápida", "Very fast"),
];
pub const PROFILE_OPTS: &[(&str, &str, &str)] = &[
    ("power-saver", "Ahorro", "Power saver"),
    ("balanced", "Equilibrado", "Balanced"),
    ("performance", "Rendimiento", "Performance"),
];

fn label(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(s).halign(Align::Start).with(|st| st.font_size = Some(look::size(size)))
}

fn muted(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text_with(s, Ellipsize::End, false, None).halign(Align::Start).with(|st| {
        st.font_size = Some(look::size(size));
        st.color = Some(t::muted());
    })
}

fn glyph(s: &str, size: f32) -> Element<Msg> {
    if look::on() {
        return look::glyph(s, size);
    }
    ui::text(s).with(|st| st.font_size = Some(size))
}

fn raised_button(child: Element<Msg>, msg: Msg, key: String, radius: f32) -> Element<Msg> {
    let (normal, hover, pressed) = t::button(false, radius);
    ui::row(vec![child.expand(true)]).style(normal).hover(hover).pressed(pressed).on_click(msg).key(key)
}

/// `Msg::Input` field of the shortcuts search.
pub const SHORTCUTS_SEARCH: &str = "settings_shortcuts";
/// Rows of the shortcut list drawn at most (the search narrows it).
const SHORTCUTS_SHOWN: usize = 40;

const ICON_CLOSE: &str = "\u{f0156}";
const ICON_UP: &str = "\u{f0143}";
const ICON_PLUS: &str = "\u{f0415}";
const ICON_BACK: &str = "\u{e038}";
const ICON_TRASH: &str = "\u{e4a6}";
const ICON_SEARCH: &str = "\u{f002}";

thread_local! {
    static SHORTCUT_QUERY: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn set_shortcut_query(q: String) {
    SHORTCUT_QUERY.with(|s| *s.borrow_mut() = q);
}

fn shortcut_query() -> String {
    SHORTCUT_QUERY.with(|s| s.borrow().clone())
}

// ---------------------------------------------------------------- settings → services

pub fn notify_config(s: &Settings) -> policy::Config {
    let int = |k: &str, d: i64| s.get(k).as_int().unwrap_or(d);
    let b = |k: &str| s.get(k).as_bool().unwrap_or(false);
    let hour = |k: &str, d: i64| (int(k, d).clamp(0, 23) * 60) as u16;
    policy::Config {
        timeout_ms: int("notifications.timeout", 5).clamp(1, 60) as u64 * 1000,
        schedule: b("notifications.dnd_schedule")
            .then(|| (hour("notifications.dnd_from", 22), hour("notifications.dnd_to", 7))),
        auto_fullscreen: b("notifications.dnd_fullscreen"),
        auto_sharing: b("notifications.dnd_sharing"),
        rules: policy::parse_rules(s.get("notifications.rules").as_str().unwrap_or("")),
        stack: if super::notch::on() { policy::NOTCH_STACK } else { usize::MAX },
    }
}

pub fn input_config(s: &Settings) -> input::Config {
    let item_s = |k: &str| input::Item::new(s.get(k).as_str().unwrap_or("").to_owned(), s.is_user_set(k));
    let item_b = |k: &str| input::Item::new(s.get(k).as_bool().unwrap_or(false), s.is_user_set(k));
    input::Config {
        layouts: item_s("keyboard.layouts"),
        switch: item_s("keyboard.switch"),
        repeat: item_s("keyboard.repeat"),
        tap: item_b("keyboard.tap"),
        natural: item_b("keyboard.natural_scroll"),
        speed: input::Item::new(
            s.get("keyboard.touchpad_speed").as_float().unwrap_or(0.0),
            s.is_user_set("keyboard.touchpad_speed"),
        ),
    }
}

/// `asusd`: the ROG service is up; it does the AC/battery switch itself.
pub fn power_config(s: &Settings, asusd: bool) -> power::Config {
    let str_ = |k: &str, d: &str| s.get(k).as_str().unwrap_or(d).to_owned();
    power::Config {
        auto: !asusd && s.get("power.auto").as_bool().unwrap_or(false),
        profile_ac: str_("power.profile_ac", "balanced"),
        profile_battery: str_("power.profile_battery", "power-saver"),
        low_battery: s.get("power.low_battery").as_int().unwrap_or(0).clamp(0, 50) as u8,
    }
}

pub fn asusd(st: &State) -> bool {
    st.topic("rog")["available"].as_bool().unwrap_or(false)
}

/// Push the settings to the services. Cheap: each service only queues or
/// stores the config and diffs it itself. Call at start, after every
/// settings change and when asusd comes or goes (`rog` topic).
pub fn apply(s: &Settings, st: &State) {
    notifications::configure(notify_config(s));
    input::configure(input_config(s));
    power::configure(power_config(s, asusd(st)));
}

// ---------------------------------------------------------------- pieces

fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).to_owned()).collect())
}

/// A pill of choices with arbitrary messages: (selected, text, message).
fn choices(key: &str, items: Vec<(bool, String, Msg)>) -> Element<Msg> {
    if look::on() {
        let choices = items.into_iter().enumerate().map(|(i, (on, text, msg))| look::Choice::new(text, on, msg, format!("settings_ch_{key}_{i}")));
        return look::segments(&format!("ch_{key}"), choices.collect(), f32::MAX);
    }
    let buttons = items
        .into_iter()
        .enumerate()
        .map(|(i, (selected, text, msg))| {
            let b = ui::row(vec![ui::text(text).with(|s| s.font_size = Some(13.0)).expand(true)])
                .with(|s| {
                    s.padding = Edges::vh(6.0, 12.0);
                    s.radius = Radius::all(9.0);
                    if selected {
                        s.background = Some(t::accent());
                        s.color = Some(t::accent_fg());
                        s.font_weight = Some(FontWeight::Bold);
                    }
                })
                .key(format!("settings_ch_{key}_{i}"));
            if selected {
                b
            } else {
                b.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(msg)
            }
        })
        .collect();
    ui::row(buttons)
        .spacing(2.0)
        .with(|s| {
            s.padding = Edges::all(3.0);
            s.radius = Radius::all(12.0);
            s.background = Some(t::fg().transparentize(0.94));
        })
        .halign(Align::End)
        .valign(Align::Center)
        .nav(ui::Nav::Pick)
}

/// A switch that sends `msg` instead of a setting.
fn switch_msg(key: &str, on: bool, msg: Msg) -> Element<Msg> {
    let mut sw = switch("general.language", on);
    sw.on_click = Some(msg);
    sw.key(format!("settings_swm_{key}"))
}

fn small_button(icon: &str, msg: Msg, key: String, tip: &'static str) -> Element<Msg> {
    ui::row(vec![glyph(icon, 13.0).expand(true)])
        .with(|s| {
            s.width = Some(22.0);
            s.height = Some(22.0);
            s.radius = Radius::all(7.0);
        })
        .hover(Style { background: Some(t::hover()), ..Style::new() })
        .on_click(msg)
        .key(key)
        .tooltip(tip)
        .valign(Align::Center)
}

fn note(text: &'static str) -> Element<Msg> {
    muted(text, 12.0).halign(Align::End).valign(Align::Center)
}

// ---------------------------------------------------------------- notifications

fn dnd_reason_text(reason: &str) -> &'static str {
    match reason {
        "schedule" => tr("Activo por el horario", "On by schedule"),
        "fullscreen" => tr("Activo: pantalla completa", "On: full screen"),
        "sharing" => tr("Activo: compartiendo pantalla", "On: sharing the screen"),
        _ => "",
    }
}

fn dnd_control(st: &State) -> Element<Msg> {
    let dnd = &st.topic("notifications")["dnd"];
    let on = dnd["enabled"].as_bool().unwrap_or(false);
    let sw = switch_msg("dnd", on, run(&["notify", "dnd", if on { "off" } else { "on" }]));
    match dnd["reason"].as_str().filter(|r| !on && *r != "manual") {
        Some(r) => ui::row(vec![note(dnd_reason_text(r)), sw]).spacing(12.0).halign(Align::End).valign(Align::Center),
        None => sw,
    }
}

fn hours_control(s: &Settings) -> Element<Msg> {
    let h = |k: &str, d: i64| s.get(k).as_int().unwrap_or(d);
    ui::row(vec![
        label(tr("De", "From"), 13.0).valign(Align::Center),
        stepper("notifications.dnd_from", h("notifications.dnd_from", 22), 0, 23),
        label(tr("a", "to"), 13.0).valign(Align::Center),
        stepper("notifications.dnd_to", h("notifications.dnd_to", 7), 0, 23),
        label(tr("h", "h"), 13.0).valign(Align::Center),
    ])
    .spacing(8.0)
    .halign(Align::End)
    .valign(Align::Center)
}

fn rules_control(st: &State, s: &Settings) -> Element<Msg> {
    let raw = s.get("notifications.rules").as_str().unwrap_or("").to_owned();
    let rules = policy::parse_rules(&raw);
    let list = st.topic("notifications")["notifications"].as_array().cloned().unwrap_or_default();
    let apps = policy::known_apps(&list, &rules);
    if apps.is_empty() {
        return muted(
            tr("Ninguna app todavía", "No apps yet"),
            12.0,
        );
    }
    let rows = apps
        .iter()
        .map(|app| {
            let current = policy::rule_for(&rules, app);
            let opt = |rule: Rule, text: &str| {
                (current == rule, text.to_owned(), Msg::Setting("notifications.rules", Val::Str(policy::with_rule(&raw, app, rule))))
            };
            ui::row(vec![
                label(app.clone(), 13.0).valign(Align::Center).expand(true),
                choices(
                    &format!("rule_{}", policy::group_id(app)),
                    vec![
                        opt(Rule::Normal, tr("Normal", "Normal")),
                        opt(Rule::Mute, tr("Silenciar", "Mute")),
                        opt(Rule::High, tr("Prioridad", "Priority")),
                    ],
                ),
            ])
            .spacing(12.0)
        })
        .collect();
    ui::column(rows).spacing(6.0)
}

fn history_control(st: &State) -> Element<Msg> {
    let count = st.topic("notifications")["count"].as_u64().unwrap_or(0);
    if look::on() {
        let text = format!("{} ({count})", tr("Borrar", "Clear"));
        return look::button(None, &text, run(&["notify", "clear"]), "settings_history_clear".into(), false).on_release().halign(Align::End);
    }
    raised_button(
        label(format!("{} ({count})", tr("Borrar", "Clear")), 13.0).with(|s| s.padding = Edges::vh(6.0, 12.0)),
        run(&["notify", "clear"]),
        "settings_history_clear".into(),
        10.0,
    )
    .on_release()
    .halign(Align::End)
    .valign(Align::Center)
}

// ---------------------------------------------------------------- keyboard

/// The list shown and edited: the setting, or what X has right now.
fn layouts(st: &State, s: &Settings) -> Vec<String> {
    let set = input::split_layouts(s.get("keyboard.layouts").as_str().unwrap_or(""));
    if !set.is_empty() {
        return set;
    }
    st.topic("keyboard")["layouts"]
        .as_array()
        .map(|a| a.iter().filter_map(|l| l["code"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn set_layouts(list: Vec<String>) -> Msg {
    Msg::Setting("keyboard.layouts", Val::Str(input::join_layouts(&list)))
}

fn layouts_control(st: &State, s: &Settings) -> Element<Msg> {
    let list = layouts(st, s);
    layout_chips(
        st,
        &list,
        |i| set_layouts(input::layouts_raise(&list, i)),
        |i| set_layouts(input::layouts_remove(&list, i)),
        |code| set_layouts(input::layouts_add(&list, code)),
        None,
    )
}

/// The layouts as chips (up, remove, and `pick` on a click) and the ones
/// that can be added.
fn layout_chips(
    st: &State,
    list: &[String],
    raise: impl Fn(usize) -> Msg,
    remove: impl Fn(usize) -> Msg,
    add: impl Fn(&str) -> Msg,
    pick: Option<&dyn Fn(usize) -> Msg>,
) -> Element<Msg> {
    let active = st.topic("keyboard")["layout"].as_str().unwrap_or("").to_owned();
    let chips = list
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let weight = look::on().then_some(FontWeight::Bold);
            let mut parts = vec![label(input::layout_name(code), 13.0).valign(Align::Center).with(|s| s.font_weight = weight)];
            if i > 0 {
                parts.insert(0, small_button(ICON_UP, raise(i), format!("settings_kb_up_{i}"), tr("Subir", "Move up")));
            }
            if list.len() > 1 {
                parts.push(small_button(ICON_CLOSE, remove(i), format!("settings_kb_rm_{i}"), tr("Quitar", "Remove")).on_release());
            }
            let current = code.split('(').next() == active.split('(').next() && *code == active;
            let chip = ui::row(parts)
                .spacing(6.0)
                .with(|s| {
                    s.padding = Edges::vh(5.0, 10.0);
                    s.radius = Radius::all(10.0);
                    s.background = Some(t::button_bg());
                    if t::is_glass() {
                        // It has buttons of its own and is none, so the engine doesn't make it one.
                        s.fill(if current { k::cell(true) } else { k::clear() });
                    } else if current && look::on() {
                        s.background = Some(t::accent());
                        s.color = Some(t::accent_fg());
                    } else if current {
                        s.shadows.push(t::inset_border_pub(t::accent()));
                    }
                })
                .key(format!("settings_kb_chip_{i}"));
            match pick {
                Some(pick) if !current => chip.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(pick(i)),
                _ => chip,
            }
        })
        .collect::<Vec<_>>();
    // Rows that fit in the card: long names (or English ones) wrap instead
    // of running past its edge.
    let max = super::settings::row_width(st);
    let mut rows = vec![super::settings::flow(chips, max, 6.0, 6.0)];
    if list.len() < input::MAX_LAYOUTS {
        let adds = input::LAYOUT_CHOICES
            .iter()
            .filter(|c| !list.iter().any(|l| l == c.0))
            .map(|c| {
                if look::on() {
                    return look::button(Some(ICON_PLUS), tr(c.1, c.2), add(c.0), format!("settings_kb_add_{}", c.0), false);
                }
                raised_button(
                    ui::row(vec![glyph(ICON_PLUS, 12.0), label(tr(c.1, c.2), 12.0)])
                        .spacing(5.0)
                        .with(|s| s.padding = Edges::vh(4.0, 9.0)),
                    add(c.0),
                    format!("settings_kb_add_{}", c.0),
                    9.0,
                )
            })
            .collect::<Vec<_>>();
        rows.push(super::settings::flow(adds, max, 5.0, 5.0));
    }
    ui::column(rows).spacing(8.0)
}

pub fn repeat_control(st: &State, s: &Settings) -> Element<Msg> {
    let current = if s.is_user_set("keyboard.repeat") {
        s.get("keyboard.repeat").as_str().unwrap_or("normal").to_owned()
    } else {
        st.topic("input")["repeat"]["preset"].as_str().unwrap_or("normal").to_owned()
    };
    select("keyboard.repeat", &current, REPEAT_OPTS)
}

fn touchpad(st: &State) -> &Value {
    &st.topic("input")["touchpad"]
}

/// A touchpad switch: the live value when the touchpad reports it.
fn touchpad_switch(st: &State, s: &Settings, key: &'static str, live: &str) -> Element<Msg> {
    let tp = touchpad(st);
    if tp.is_null() && !st.topic("input").is_null() {
        return note(tr("No hay touchpad", "No touchpad"));
    }
    let on = tp[live].as_bool().unwrap_or_else(|| s.get(key).as_bool().unwrap_or(false));
    switch(key, on)
}

fn speed_control(st: &State, s: &Settings) -> Element<Msg> {
    let tp = touchpad(st);
    if tp.is_null() && !st.topic("input").is_null() {
        return note(tr("No hay touchpad", "No touchpad"));
    }
    let v = tp["speed"].as_f64().unwrap_or_else(|| s.get("keyboard.touchpad_speed").as_float().unwrap_or(0.0));
    speed_slider(v, |v| Msg::Setting("keyboard.touchpad_speed", Val::Float(v)))
}

fn speed_slider(v: f64, to_msg: impl Fn(f64) -> Msg + Send + Sync + 'static) -> Element<Msg> {
    let frac = ((v + 1.0) / 2.0).clamp(0.0, 1.0) as f32;
    let to_msg = move |f: f32| to_msg(((f64::from(f.clamp(0.0, 1.0)) * 2.0 - 1.0) * 10.0).round() / 10.0);
    if look::on() {
        return look::slider("settings_tp_speed".into(), frac, format!("{v:+.1}"), None, to_msg);
    }
    let bar = ui::slider(frac, ui::Direction::Row, super::settings::track_color(), t::accent(), 6.0, to_msg).key("settings_tp_speed");
    ui::row(vec![
        super::settings::grooved(bar, 6.0).with(|s| s.width = Some(200.0)).valign(Align::Center),
        label(format!("{v:+.1}"), 13.0).with(|s| s.min_width = Some(38.0)),
    ])
    .spacing(12.0)
    .halign(Align::End)
    .valign(Align::Center)
}

/// The search box and what it found, at most `SHORTCUTS_SHOWN` rows.
fn shortcut_list(any: bool, found: usize, rows: Vec<Element<Msg>>) -> Element<Msg> {
    let mut search = ui::input(
        SHORTCUTS_SEARCH,
        shortcut_query(),
        "",
        |v| Msg::Input(SHORTCUTS_SEARCH, v),
        None,
    )
    .with(|s| s.padding = Edges::vh(4.0, 0.0))
    .expand(true);
    if let Kind::Input { autofocus, .. } = &mut search.kind {
        *autofocus = false;
    }
    let search = ui::row(vec![glyph(ICON_SEARCH, 13.0).with(|s| s.color = Some(t::fg().transparentize(0.3))), super::settings::placeheld(search)])
        .spacing(10.0)
        .style(super::settings::field_style(super::settings::card_color()))
        .with(|s| s.padding = Edges::vh(5.0, 12.0));
    let mut all = vec![search];
    if any && found == 0 {
        all.push(muted(tr("Ningún atajo coincide", "No shortcut matches"), 12.0));
    }
    all.extend(rows);
    if found > SHORTCUTS_SHOWN {
        all.push(muted(format!("+{}", found - SHORTCUTS_SHOWN), 12.0));
    }
    ui::column(all).spacing(4.0)
}

/// On the line of the title: the notch's page with all of them.
pub fn keys_corner(st: &State) -> Vec<Element<Msg>> {
    use super::notch::{kit::ic, Act, Page};
    if !look::on() || st.topic("shortcuts")["bindings"].as_array().is_none_or(Vec::is_empty) {
        return Vec::new();
    }
    let open = Msg::Notch(Act::Open(Page::Keys));
    let mut corner = vec![look::button(Some(ic::SHORTCUTS), tr("Ver todos", "See all"), open, "settings_sc_page".into(), false)];
    if st.topic("shortcuts")["bindings"].as_array().into_iter().flatten().any(|b| b["changed"] == true) {
        corner.insert(0, look::icon_button(ICON_BACK, reset_keys("all"), "settings_sc_reset_all".into(), tr("Restablecer todos", "Reset all")));
    }
    corner
}

fn reset_keys(id: &str) -> Msg {
    run(&["input", "shortcut", "reset", id])
}

fn keys_text(keys: &str) -> Element<Msg> {
    ui::text(keys)
        .with(|s| {
            s.font_size = Some(12.0);
            s.font = Some(ui::Font::Mono);
            s.font_weight = Some(FontWeight::Bold);
        })
        .halign(Align::Start)
}

fn command_text(text: &str) -> Element<Msg> {
    ui::text_with(text, ui::Ellipsize::End, false, None)
        .halign(Align::Start)
        .valign(Align::Center)
        .with(|s| {
            s.font_size = Some(12.0);
            s.color = Some(t::fg().transparentize(0.25));
        })
        .expand(true)
}

/// What a shortcut does; a click brings its example out under the row.
fn shortcut_does(b: &Value, name: &str, open: bool) -> Element<Msg> {
    let text = command_text(name);
    if !look::on() || !super::notch::keys::data::works(b) {
        return text.with(|s| s.margin.left = NAME_PAD);
    }
    let text = if open {
        text.with(|s| (s.color, s.font_weight) = (Some(t::fg()), Some(FontWeight::Bold)))
    } else {
        text
    };
    ui::row(vec![text])
        .with(|s| {
            s.padding = Edges::vh(4.0, NAME_PAD);
            s.radius = Radius::all(8.0);
        })
        .hover(Style { background: Some(t::hover()), ..Style::new() })
        .on_click(example_row::click(b, open))
        .key(example_row::control(b))
        .expand(true)
}
/// Around the name, where the pointer lights it up.
const NAME_PAD: f32 = 8.0;

/// A row of the list, with its example if it is the one that has it.
fn with_example(st: &State, row: Element<Msg>, b: &Value, open: bool) -> Element<Msg> {
    if !open {
        return row;
    }
    ui::column(vec![row, example_row::view(st, b, super::settings::row_width(st))]).nav(ui::Nav::Row)
}

/// The row of the list that has its example, and which one it is.
pub fn example(st: &State) -> Option<(usize, Value)> {
    use super::settings::{has_row, page, Page, WINDOW};
    let there = || match page(st) {
        Page::Section(i) => has_row(st, i, "k_shortcuts"),
        Page::Search(found) => found.contains(&"k_shortcuts"),
    };
    if !super::notch::on() || !st.open.contains(WINDOW) || !there() {
        return None;
    }
    let shown: Vec<&Value> = if gnome_keeps("k_shortcuts") { gnome_found(st).into_iter().map(|f| f.2).collect() } else { found(st) };
    let shown = &shown[..shown.len().min(SHORTCUTS_SHOWN)];
    let i = example_row::which(st, shown.iter().copied())?;
    Some((i, shown[i].clone()))
}

fn found(st: &State) -> Vec<&Value> {
    let q = shortcut_query();
    let all = st.topic("shortcuts")["bindings"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut found: Vec<&Value> = all.iter().filter(|b| input::matches(b, &q)).collect();
    // The everyday ones first; modes (resize, passthrough...) after, in config order.
    found.sort_by_key(|b| b["mode"].as_str().is_some_and(|m| m != "default"));
    found
}

fn shortcuts_control(st: &State) -> Element<Msg> {
    let any = st.topic("shortcuts")["bindings"].as_array().is_some_and(|a| !a.is_empty());
    let found = found(st);
    let open = example_row::which(st, found.iter().copied().take(SHORTCUTS_SHOWN)).filter(|_| look::on());
    let rows = found
        .iter()
        .take(SHORTCUTS_SHOWN)
        .enumerate()
        .map(|(i, b)| {
            let mode = b["mode"].as_str().unwrap_or("default");
            let mut keys = vec![keys_text(b["keys"].as_str().unwrap_or(""))];
            if mode != "default" {
                keys.push(muted(format!("({mode})"), 11.0).halign(Align::Start));
            }
            let row = ui::row(vec![
                ui::column(keys).spacing(1.0).valign(Align::Center).with(|s| s.width = Some(230.0)),
                shortcut_does(b, b["command"].as_str().unwrap_or(""), open == Some(i)),
            ])
            .spacing(2.0)
            .with(|s| s.padding = Edges::vh(1.0, 4.0))
            .key(format!("settings_sc_{i}"));
            with_example(st, row, b, open == Some(i))
        })
        .collect();
    shortcut_list(any, found.len(), rows)
}

// ---------------------------------------------------------------- GNOME

/// GNOME keeps this row's value (services/input_gnome.rs, idle/gnome.rs), and
/// Hyprland its shortcuts (services/hypr/atajos.rs).
pub fn gnome_keeps(id: &str) -> bool {
    (crate::session::is_gnome() || id == "k_shortcuts" && crate::services::gnome::serves("atajos.lista"))
        && matches!(id, "disp_screen_off" | "disp_lock" | "k_layouts" | "k_switch" | "k_repeat" | "k_tap" | "k_natural" | "k_speed" | "k_shortcuts")
}

/// The control of such a row: GNOME's own value, and a command to change it.
pub fn gnome_control(id: &str, st: &State) -> Option<Element<Msg>> {
    gnome_keeps(id).then(|| live_control(id, st)).flatten()
}

fn live_control(id: &str, st: &State) -> Option<Element<Msg>> {
    let minutes = |field: &'static str, command: &'static str| {
        let now = st.topic("idle")[field].as_i64().unwrap_or(0);
        let to_msg = |m: i64| run(&["idle", command, &m.to_string()]);
        super::settings_p2::steps_to(command, now, super::settings_p2::MINUTE_STEPS, super::settings_p2::minutes_text, to_msg)
    };
    let input = st.topic("input");
    let options = |command: &str, now: &str, opts: &[(&'static str, &'static str, &'static str)]| {
        choices(command, opts.iter().map(|o| (o.0 == now, tr(o.1, o.2).to_owned(), run(&["input", command, o.0]))).collect())
    };
    let touchpad = &input["touchpad"];
    if touchpad.is_null() && matches!(id, "k_tap" | "k_natural" | "k_speed") {
        return Some(note(tr("No hay touchpad", "No touchpad")));
    }
    let toggle = |field: &str| {
        let on = touchpad[field] == true;
        switch_msg(field, on, run(&["input", field, if on { "off" } else { "on" }]))
    };
    Some(match id {
        "disp_screen_off" => minutes("screen_off", "screen-off"),
        "disp_lock" => minutes("lock", "lock"),
        "k_switch" => options("switch", input["switch"].as_str().unwrap_or("super_space"), SWITCH_OPTS),
        "k_repeat" => options("repeat", input["repeat"]["preset"].as_str().unwrap_or("normal"), REPEAT_OPTS),
        "k_tap" => toggle("tap"),
        "k_natural" => toggle("natural"),
        "k_speed" => {
            let now = touchpad["speed"].as_f64().unwrap_or(0.0);
            // A drag says the same step many times.
            speed_slider(now, move |v| if (v - now).abs() < 0.05 { Msg::Many(Vec::new()) } else { run(&["input", "speed", &v.to_string()]) })
        }
        "k_layouts" => {
            // In the order of the topic, each with GNOME's own index.
            let live = st.topic("keyboard")["layouts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let list: Vec<String> = live.iter().filter_map(|l| l["code"].as_str().map(str::to_owned)).collect();
            let keyboard = |what: &str, i: usize| run(&["keyboard", what, &live[i]["index"].to_string()]);
            layout_chips(st, &list, |i| keyboard("raise", i), |i| keyboard("remove", i), |code| run(&["keyboard", "add", code]), Some(&|i| keyboard("set", i)))
        }
        "k_shortcuts" => gnome_shortcuts(st),
        _ => return None,
    })
}

/// Ours by the name of what they open, in the order of the list; the
/// extension's schema has no other. The ones only Hyprland has come with
/// their name (`hypr/atajos/table.rs`), after these.
const OUR_SHORTCUTS: &[(&str, &str, &str)] = &[
    ("lanzador", "Lanzador", "Launcher"),
    ("portapapeles", "Portapapeles", "Clipboard"),
    ("captura", "Captura de pantalla", "Screenshot"),
    ("tablero", "Tablero", "Dashboard"),
    ("avisos", "Notificaciones", "Notifications"),
    ("ajustes", "Ajustes", "Settings"),
    ("apagado", "Menú de apagado", "Power menu"),
    ("emoji", "Emoji", "Emoji"),
    ("fondos", "Fondos", "Wallpapers"),
    ("notas", "Notas", "Notes"),
    ("herramientas", "Herramientas", "Tools"),
    ("marca", "Marcar un zoom al grabar", "Mark a zoom while recording"),
    ("pausa", "Pausar la grabación", "Pause the recording"),
    ("descarta", "Descartar la grabación", "Discard the recording"),
    ("camara", "Ver u ocultar la cámara al grabar", "Toggle camera while recording"),
    ("teclas", "Atajos", "Shortcuts"),
    ("barra", "Barra arriba o al lado", "Bar on top or side"),
    ("espacios", "Workspaces", "Workspaces"),
    ("mosaico", "Mosaico", "Tiling"),
    ("mosaico-foco-izquierda", "Foco a la izquierda", "Focus left"),
    ("mosaico-foco-derecha", "Foco a la derecha", "Focus right"),
    ("mosaico-foco-arriba", "Foco arriba", "Focus up"),
    ("mosaico-foco-abajo", "Foco abajo", "Focus down"),
    ("mosaico-mover-izquierda", "Mover a la izquierda", "Move left"),
    ("mosaico-mover-derecha", "Mover a la derecha", "Move right"),
    ("mosaico-mover-arriba", "Mover arriba", "Move up"),
    ("mosaico-mover-abajo", "Mover abajo", "Move down"),
    ("mosaico-ancho-menos", "Ventana más angosta", "Narrower window"),
    ("mosaico-ancho-mas", "Ventana más ancha", "Wider window"),
    ("mosaico-alto-menos", "Ventana más baja", "Shorter window"),
    ("mosaico-alto-mas", "Ventana más alta", "Taller window"),
    ("mosaico-soltar", "Soltar del mosaico", "Float window"),
];

/// What a shortcut does, and which of the three groups it is in.
pub(super) fn shortcut_name(b: &Value) -> (usize, String) {
    let id = b["id"].as_str().unwrap_or("");
    let own = || {
        let es = b["es"].as_str().filter(|_| !crate::settings::with(Settings::english));
        es.or(b["command"].as_str()).unwrap_or("").to_owned()
    };
    match id.split_once('/') {
        Some(("nuestros", key)) => (0, OUR_SHORTCUTS.iter().find(|o| o.0 == key).map_or_else(own, |o| tr(o.1, o.2).to_owned())),
        Some(("personal", _)) => (1, own()),
        // Its schema only says how it is parsed.
        Some(("ibus", _)) => (2, tr("Emoji de IBus", "IBus emoji").to_owned()),
        _ => (2, own()),
    }
}

/// GNOME's: first the ones with keys, then the families ("workspace 3")
/// and the keyboard's own media keys, then the ones without any.
fn shortcut_rank(b: &Value) -> u8 {
    let family = b["id"].as_str().is_some_and(|id| id.ends_with(|c: char| c.is_ascii_digit()) || id.contains("brightness") || id.contains("volume"));
    match b["keys"].as_str().unwrap_or("") {
        "" => 2,
        _ if family => 1,
        _ => 0,
    }
}

/// The page asked for the list: GNOME has about 250 of them, read when
/// somebody looks.
pub(super) fn ask_shortcuts(st: &State) {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static AGAIN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if !crate::services::gnome::serves("atajos.lista") {
        return;
    }
    let ask = match &st.topic("shortcuts") {
        t if t.is_null() => !ASKED.swap(true, std::sync::atomic::Ordering::Relaxed),
        // Hyprland's own binds, which have no names (services/hyprland.rs
        // says them when it connects): ours go over them.
        t if t["bindings"][0]["command"].is_string() && t["bindings"][0]["id"].is_null() => {
            let mut again = AGAIN.lock().unwrap_or_else(|e| e.into_inner());
            let due = again.is_none_or(|t| t.elapsed().as_millis() > 1000);
            if due {
                *again = Some(std::time::Instant::now());
            }
            due
        }
        _ => false,
    };
    if ask {
        crate::services::gnome::send("atajos.lista", Value::Null);
    }
}

/// Group, name and row of the ones the search finds, in the order of the list.
fn gnome_found(st: &State) -> Vec<(usize, String, &Value)> {
    let q = shortcut_query();
    let all = st.topic("shortcuts")["bindings"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut found: Vec<(usize, String, &Value)> = all
        .iter()
        .map(|b| {
            let (group, name) = shortcut_name(b);
            (group, name, b)
        })
        .filter(|(_, name, b)| q.is_empty() || input::matches(&serde_json::json!({"keys": b["keys"], "command": name}), &q))
        .collect();
    let ours = |b: &Value| OUR_SHORTCUTS.iter().position(|o| b["id"].as_str().and_then(|id| id.strip_prefix("nuestros/")) == Some(o.0));
    found.sort_by_key(|(group, _, b)| match group {
        0 => (0, ours(b).unwrap_or(usize::MAX)),
        2 => (2, usize::from(shortcut_rank(b))),
        g => (*g, 0),
    });
    found
}

fn gnome_shortcuts(st: &State) -> Element<Msg> {
    ask_shortcuts(st);
    let topic = st.topic("shortcuts");
    let all = topic["bindings"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let found = gnome_found(st);
    let open = example_row::which(st, found.iter().map(|f| f.2).take(SHORTCUTS_SHOWN)).filter(|_| look::on());
    let mut rows = Vec::new();
    let mut last = None;
    for (i, (group, name, b)) in found.iter().take(SHORTCUTS_SHOWN).enumerate() {
        if last.replace(*group) != Some(*group) {
            let desktop = if crate::session::is_hyprland() { "Hyprland" } else { "GNOME" };
            let title = [tr("Barra", "Bar"), tr("Personalizados", "Custom"), desktop][*group];
            rows.push(muted(title, 12.0).with(|s| {
                s.margin = Edges::trbl(8.0, 0.0, 2.0, 4.0);
                s.font_weight = Some(FontWeight::Bold);
            }));
        }
        let taken = if *group == 0 { taken_by(b, all) } else { None };
        let row = shortcut_row(b, name, taken, &topic["capture"], &topic["clash"], open == Some(i));
        rows.push(with_example(st, row, b, open == Some(i)));
    }
    let new = if found.is_empty() { new_shortcut(shortcut_query().trim()) } else { None };
    let any = !all.is_empty() && new.is_none();
    rows.extend(new);
    shortcut_list(any, found.len(), rows)
}

/// What was looked for is no shortcut: a command to give a key to. GNOME has
/// its own page for those.
fn new_shortcut(command: &str) -> Option<Element<Msg>> {
    if command.is_empty() || !crate::session::is_hyprland() {
        return None;
    }
    let (normal, hover, pressed) = t::button(false, 8.0);
    let button = ui::row(vec![glyph(ICON_PLUS, 12.0).valign(Align::Center)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .with(|s| {
            s.padding = Edges::vh(4.0, 9.0);
            s.min_width = Some(34.0);
        })
        .halign(Align::Start)
        .valign(Align::Center)
        .on_click(Msg::Many(vec![run(&["input", "shortcut", "new", command])]))
        .key("settings_sc_new")
        .tooltip(tr("Asignar", "Assign"));
    let button = ui::column(vec![button]).valign(Align::Center).with(|s| s.width = Some(230.0));
    Some(ui::row(vec![button, command_text(command).with(|s| s.margin.left = NAME_PAD)]).spacing(2.0).with(|s| s.padding = Edges::vh(1.0, 4.0)).key("settings_sc_row_new"))
}

fn keys(b: &Value) -> impl Iterator<Item = &str> {
    b["keys"].as_str().unwrap_or("").split(", ").filter(|k| !k.is_empty())
}

/// Who else has the keys of one of ours: GNOME gives them to the first.
fn taken_by(b: &Value, all: &[Value]) -> Option<String> {
    let mine: Vec<&str> = keys(b).collect();
    all.iter().find(|o| keys(o).any(|k| mine.contains(&k)) && o["id"] != b["id"]).map(|o| shortcut_name(o).1)
}

/// Its keys are a button: a click and the next combination is the new one.
/// One somebody else has asks first, in the row.
fn shortcut_row(b: &Value, name: &str, taken: Option<String>, capture: &Value, clash: &Value, open: bool) -> Element<Msg> {
    let id = b["id"].as_str().unwrap_or("");
    let keys = b["keys"].as_str().unwrap_or("");
    let waiting = capture == id;
    let clashes = clash["id"] == id;
    let face = if waiting {
        keys_text("…")
    } else if clashes {
        keys_text(clash["keys"].as_str().unwrap_or(""))
    } else if keys.is_empty() {
        glyph(ICON_PLUS, 12.0)
    } else {
        keys_text(keys)
    };
    let face = if taken.is_some() && !waiting { face.with(|s| s.color = Some(t::red())) } else { face };
    let (mut normal, mut hover, pressed) = t::button(false, 8.0);
    if waiting {
        for s in [&mut normal, &mut hover] {
            s.shadows.push(t::inset_border_pub(t::accent()));
        }
    }
    let button = ui::row(vec![face.valign(Align::Center)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .with(|s| {
            s.padding = Edges::vh(4.0, 9.0);
            s.min_width = Some(34.0);
        })
        .halign(Align::Start)
        .valign(Align::Center)
        .on_click(run(&if waiting { vec!["input", "shortcut", "cancel"] } else { vec!["input", "shortcut", "capture", id] }))
        .key(format!("settings_sc_{id}"));
    let button = match taken {
        Some(other) if !waiting => button.tooltip(other),
        _ if keys.is_empty() && !waiting => button.tooltip(tr("Asignar", "Assign")),
        _ => button,
    };
    let button = ui::column(vec![button]).valign(Align::Center).with(|s| s.width = Some(230.0));
    let mut parts = vec![button, shortcut_does(b, name, open)];
    if b["changed"] == true && !clashes && !waiting {
        parts.push(look::icon_button(ICON_BACK, reset_keys(id), format!("settings_sc_reset_{id}"), tr("Restablecer", "Reset")));
    }
    if id.starts_with("personal/") && crate::session::is_hyprland() && !clashes && !waiting {
        parts.push(look::icon_button(ICON_TRASH, run(&["input", "shortcut", "remove", id]), format!("settings_sc_remove_{id}"), tr("Quitar", "Remove")));
    }
    if clashes {
        let with: Vec<String> = clash["with"].as_array().into_iter().flatten().map(|c| shortcut_name(c).1).collect();
        let with = muted(with.join(", "), 12.0).with(|s| s.color = Some(t::red()));
        parts[1] = ui::column(vec![command_text(name), with]).spacing(1.0).valign(Align::Center).expand(true).with(|s| s.margin.left = NAME_PAD);
        for (text, what) in [(tr("Cancelar", "Cancel"), "cancel"), (tr("Reemplazar", "Replace"), "replace")] {
            parts.push(
                raised_button(
                    label(text, 12.0).with(|s| s.padding = Edges::vh(4.0, 9.0)),
                    run(&["input", "shortcut", what]),
                    format!("settings_sc_{what}"),
                    8.0,
                )
                .on_release()
                .valign(Align::Center),
            );
        }
    }
    ui::row(parts).spacing(2.0).with(|s| s.padding = Edges::vh(1.0, 4.0)).key(format!("settings_sc_row_{id}"))
}

// ---------------------------------------------------------------- power

fn ppd_control(st: &State) -> Element<Msg> {
    let p = st.topic("power");
    if !p["available"].as_bool().unwrap_or(false) {
        return note(tr("power-profiles-daemon no está disponible", "power-profiles-daemon isn't available"));
    }
    let current = p["profile"].as_str().unwrap_or("");
    let items = p["profiles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| power::PROFILES.contains(id))
        .map(|id| (id == current, power::profile_label(id).to_owned(), run(&["power", "profile", id])))
        .collect();
    choices("ppd", items)
}

/// asusd profiles: (id, name) from the rog topic.
/// asusd's profiles in the window's language (the service names them in
/// Spanish).
fn rog_profile_name(id: u64, name: &str) -> String {
    match id {
        0 => tr("Equilibrado", "Balanced").into(),
        1 => tr("Rendimiento", "Performance").into(),
        2 => tr("Silencioso", "Quiet").into(),
        3 => tr("Bajo consumo", "Low power").into(),
        4 => tr("Personalizado", "Custom").into(),
        _ => name.into(),
    }
}

fn rog_profiles(st: &State) -> Vec<(u64, String)> {
    st.topic("rog")["profiles"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let id = p["id"].as_u64()?;
                    Some((id, rog_profile_name(id, p["name"].as_str()?)))
                })
                // "Personalizado" needs the ROG panel's own curves.
                .filter(|(id, _)| *id != 4)
                .collect()
        })
        .unwrap_or_default()
}

fn rog_choice(st: &State, key: &str, field: &str, command: &str) -> Element<Msg> {
    let current = st.topic("rog")[field].as_u64();
    let items = rog_profiles(st)
        .into_iter()
        .map(|(id, name)| (Some(id) == current, name, run(&["rog", command, &id.to_string()])))
        .collect();
    choices(key, items)
}

fn asus_control(st: &State) -> Element<Msg> {
    if !asusd(st) {
        return note(tr("asusd no está disponible", "asusd isn't available"));
    }
    rog_choice(st, "asus", "profile", "profile")
}

fn auto_control(st: &State, s: &Settings) -> Element<Msg> {
    if asusd(st) {
        let r = st.topic("rog");
        let on = r["auto_ac"].as_bool().unwrap_or(false) && r["auto_battery"].as_bool().unwrap_or(false);
        return switch_msg("auto_rog", on, run(&["rog", "auto", if on { "false" } else { "true" }]));
    }
    if !st.topic("power")["available"].as_bool().unwrap_or(false) {
        return note(tr("Sin perfiles de energía", "No power profiles"));
    }
    switch("power.auto", s.get("power.auto").as_bool().unwrap_or(false))
}

fn auto_profile(st: &State, s: &Settings, ac: bool) -> Element<Msg> {
    if asusd(st) {
        let (field, cmd) = if ac { ("on_ac", "on-ac") } else { ("on_battery", "on-battery") };
        return rog_choice(st, if ac { "asus_ac" } else { "asus_bat" }, field, cmd);
    }
    let key = if ac { "power.profile_ac" } else { "power.profile_battery" };
    select(key, s.get(key).as_str().unwrap_or(""), PROFILE_OPTS)
}

pub const LOW_BATTERY_STEPS: &[i64] = &[0, 10, 15, 20, 25, 30];

fn low_battery_control(s: &Settings) -> Element<Msg> {
    let current = s.get("power.low_battery").as_int().unwrap_or(0);
    let items = LOW_BATTERY_STEPS
        .iter()
        .map(|n| {
            let text = if *n == 0 { tr("No", "Off").to_owned() } else { format!("{n}%") };
            (*n == current, text, Msg::Setting("power.low_battery", Val::Int(*n)))
        })
        .collect();
    choices("low_battery", items)
}

fn charge_control(st: &State) -> Element<Msg> {
    let r = st.topic("rog");
    let Some(current) = r["charge_limit"].as_i64().filter(|_| asusd(st)) else {
        return note(tr("Necesita asusd", "Needs asusd"));
    };
    let items = crate::services::rog::CHARGE_LIMITS
        .iter()
        .map(|n| (*n == current, format!("{n}%"), run(&["rog", "charge-limit", &n.to_string()])))
        .collect();
    choices("charge", items)
}

// ---------------------------------------------------------------- entry controls (Ctl::Custom)

pub fn c_dnd(st: &State, _: &Settings) -> Element<Msg> {
    dnd_control(st)
}
pub fn c_hours(_: &State, s: &Settings) -> Element<Msg> {
    hours_control(s)
}
pub fn c_rules(st: &State, s: &Settings) -> Element<Msg> {
    rules_control(st, s)
}
pub fn c_history(st: &State, _: &Settings) -> Element<Msg> {
    history_control(st)
}
pub fn c_layouts(st: &State, s: &Settings) -> Element<Msg> {
    layouts_control(st, s)
}
pub fn c_tap(st: &State, s: &Settings) -> Element<Msg> {
    touchpad_switch(st, s, "keyboard.tap", "tap")
}
pub fn c_natural(st: &State, s: &Settings) -> Element<Msg> {
    touchpad_switch(st, s, "keyboard.natural_scroll", "natural")
}
pub fn c_speed(st: &State, s: &Settings) -> Element<Msg> {
    speed_control(st, s)
}
pub fn c_shortcuts(st: &State, _: &Settings) -> Element<Msg> {
    shortcuts_control(st)
}
pub fn c_ppd(st: &State, _: &Settings) -> Element<Msg> {
    ppd_control(st)
}
pub fn c_asus(st: &State, _: &Settings) -> Element<Msg> {
    asus_control(st)
}
pub fn c_auto(st: &State, s: &Settings) -> Element<Msg> {
    auto_control(st, s)
}
pub fn c_auto_ac(st: &State, s: &Settings) -> Element<Msg> {
    auto_profile(st, s, true)
}
pub fn c_auto_battery(st: &State, s: &Settings) -> Element<Msg> {
    auto_profile(st, s, false)
}
pub fn c_low_battery(_: &State, s: &Settings) -> Element<Msg> {
    low_battery_control(s)
}
pub fn c_charge(st: &State, _: &Settings) -> Element<Msg> {
    charge_control(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings as cfg;
    use serde_json::json;

    /// The page has a name for each of ours, in the schema or not at all, and
    /// no two of them are the same keys: some are only there while it records.
    #[test]
    fn our_shortcuts_have_a_name_and_keys_of_their_own() {
        let schema = include_str!("../../../gnome/nosbar@nosfeik/schemas/org.gnome.shell.extensions.nosbar.gschema.xml");
        let keys = schema.lines().filter_map(|l| l.trim().strip_prefix("<key name=\"")?.split_once("\" type=\"as\"><default>["));
        let (mut names, mut taken) = (Vec::new(), Vec::new());
        for (name, rest) in keys {
            let all = rest.split(']').next().unwrap();
            // Without keys it is not listed.
            if !all.is_empty() {
                names.push(name);
                taken.extend(all.split(", "));
            }
        }
        names.sort_unstable();
        let mut listed: Vec<_> = OUR_SHORTCUTS.iter().map(|o| o.0).collect();
        listed.sort_unstable();
        assert_eq!(names, listed);
        let n = taken.len();
        taken.sort_unstable();
        taken.dedup();
        assert_eq!((taken.len(), n > 30), (n, true), "{taken:?}");
    }

    #[test]
    fn a_shortcut_of_ours_knows_who_has_its_keys() {
        let all = [
            json!({"id": "nuestros/portapapeles", "keys": "Super+V", "command": ""}),
            json!({"id": "nuestros/lanzador", "keys": "", "command": ""}),
            json!({"id": "shell/toggle-message-tray", "keys": "Super+M, Super+V", "command": "Show the notification list"}),
            json!({"id": "shell/x", "keys": "", "command": "Nothing"}),
        ];
        assert_eq!(taken_by(&all[0], &all).as_deref(), Some("Show the notification list"));
        assert_eq!(taken_by(&all[1], &all), None);
    }

    /// The two lists, GNOME's and the one of the others, from a wide window to
    /// one of a turned monitor.
    #[test]
    fn the_example_fits_under_its_row() {
        use super::super::settings::{row_width, WINDOW};
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s);
        let mut app = super::super::ShellApp::new();
        app.st.topics.insert("shortcuts", super::super::notch::keys::sample::shortcuts());
        app.st.open.insert(WINDOW);
        crate::theme::in_notch_look(true, || {
            for width in [2560, 1920, 1024, 800, 700, 615, 560] {
                app.st.screen = ui::Screen { width, height: 1024 };
                let room = row_width(&app.st);
                for list in [gnome_shortcuts(&app.st), shortcuts_control(&app.st)] {
                    let (x, _, w, h) = ui::locate(&list, room, 4000.0, example_row::KEY).unwrap();
                    assert!(x + w <= room + 0.5 && h >= 100.0, "{width}: {x}+{w}x{h} in {room}");
                    // Neither does it ask for more than there is.
                    let (wide, _) = super::super::settings::natural_width(example_row::view(&app.st, &app.st.topic("shortcuts")["bindings"][0], room));
                    assert!(wide <= room + 0.5, "{width}: {wide} in {room}");
                }
            }
            // The launcher first, as in the table of ours.
            assert_eq!(gnome_found(&app.st)[0].2["id"], "nuestros/lanzador");
            assert_eq!(keys_corner(&app.st).len(), 1);
        });
        // Its pictures are of the notch.
        let mut old = Vec::new();
        crate::theme::in_notch_look(false, || old.push(ui::locate(&gnome_shortcuts(&app.st), 800.0, 4000.0, example_row::KEY)));
        assert_eq!(old, [None]);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn settings_become_service_configs() {
        let mut s = Settings::builtin();
        let n = notify_config(&s);
        assert_eq!(n, policy::Config::default());
        s.set("notifications.dnd_schedule", Val::Bool(true)).unwrap();
        s.set("notifications.timeout", Val::Int(8)).unwrap();
        s.set("notifications.rules", Val::Str("Discord=mute".into())).unwrap();
        let n = notify_config(&s);
        assert_eq!(n.schedule, Some((22 * 60, 7 * 60)));
        assert_eq!(n.timeout_ms, 8000);
        assert_eq!(policy::rule_for(&n.rules, "discord"), Rule::Mute);

        let i = input_config(&Settings::builtin());
        assert!(input::Plan::user(&i).is_empty());
        s.set("keyboard.tap", Val::Bool(false)).unwrap();
        let i = input_config(&s);
        assert!(i.tap.user && !i.tap.value);

        s.set("power.auto", Val::Bool(true)).unwrap();
        assert!(power_config(&s, false).auto);
        // asusd switches profiles itself.
        assert!(!power_config(&s, true).auto);
        assert_eq!(power_config(&s, false).low_battery, 0);
        // Built-in: nothing new without settings.toml.
        let b = Settings::builtin();
        for k in ["notifications.dnd_fullscreen", "notifications.dnd_sharing", "notifications.group", "power.confirm", "power.auto"] {
            assert_eq!(b.get(k).as_bool(), Some(false), "{k}");
        }
        assert_eq!(b.get("power.low_battery").as_int(), Some(0));
        assert_eq!(b.get("notifications.timeout").as_int(), Some(5));
    }

    #[test]
    fn option_lists_match_the_model() {
        for (key, opts) in [("keyboard.switch", SWITCH_OPTS), ("keyboard.repeat", REPEAT_OPTS), ("power.profile_ac", PROFILE_OPTS)] {
            let cfg::Kind::Choice(list) = cfg::def(key).unwrap().kind else { panic!("{key}") };
            assert_eq!(list, opts.iter().map(|o| o.0).collect::<Vec<_>>().as_slice(), "{key}");
        }
        assert_eq!(SWITCH_OPTS.iter().map(|o| o.0).collect::<Vec<_>>(), input::SWITCHES.iter().map(|o| o.0).collect::<Vec<_>>());
        assert_eq!(REPEAT_OPTS.iter().map(|o| o.0).collect::<Vec<_>>(), input::REPEATS.iter().map(|o| o.0).collect::<Vec<_>>());
    }

    /// `scripts/dev/cargo-prueba test --release --lib render_notifications_keyboard_power_pngs -- --ignored` →
    /// target/settings-shots/p3-*.png
    #[test]
    #[ignore]
    fn render_notifications_keyboard_power_pngs() {
        use crate::ui::Screen;
        use super::super::settings as page;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-shots");
        let mut app = super::super::ShellApp::new();
        app.st.screen = Screen { width: 1200, height: 760 };
        let note = |id: u32, app: &str, summary: &str| json!({"id": id, "app_name": app, "app_icon": "", "summary": summary,
            "body": "Texto de prueba", "actions": [], "time": {"hour": "4", "minute": "10"}, "timestamp": 0});
        let list: Vec<Value> = (1..=5).map(|i| note(i, "Discord", &format!("Mensaje {i}"))).chain([note(9, "Firefox", "Descarga lista")]).collect();
        app.st.topics.insert("notifications", json!({"dnd": {"enabled": false, "active": true, "reason": "fullscreen"}, "count": 6, "notifications": list, "popups": []}));
        app.st.topics.insert("keyboard", json!({"layout": "us", "layouts": [{"index": 0, "code": "us"}, {"index": 1, "code": "latam"}]}));
        app.st.topics.insert("input", json!({"touchpad": {"name": "ACME0001:00 0000:0001 Touchpad", "tap": true, "natural": true, "speed": 0.0}, "repeat": {"delay": 400, "rate": 30, "preset": "normal"}}));
        let b = |k: &str, c: &str, m: &str| json!({"keys": k, "command": c, "mode": m});
        app.st.topics.insert("shortcuts", json!({"bindings": [b("Super+Enter", "kitty", "default"), b("Super+Space", "nosbar keyboard next", "default"), b("Super+Shift+Q", "kill", "default"), b("L", "i3lock", "System")]}));
        app.st.topics.insert("power", json!({"available": true, "profile": "performance", "profiles": ["power-saver", "balanced", "performance"]}));
        app.st.topics.insert("rog", json!({"available": true, "profile": 1, "profiles": [{"id": 2, "name": "Silencioso"}, {"id": 0, "name": "Equilibrado"}, {"id": 1, "name": "Rendimiento"}],
            "on_ac": 0, "on_battery": 2, "auto_ac": true, "auto_battery": true, "charge_limit": 80}));
        app.st.topics.insert("sys", json!({"battery": {"percent": 64, "status": "Discharging"}}));
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for id in ["notifications", "keyboard", "power"] {
                let i = page::SECTIONS.iter().position(|s| s.id == id).unwrap();
                app.st.ui.insert(page::SECTION_KEY, i as i64);
                ui::render_to_png(&page::view(&app.st), 1200, 760, &out.join(format!("p3-{}-{id}.png", theme.as_str()))).unwrap();
            }
            ui::render_to_png(&super::super::popups::quicksettings(&app.st), 1200, 900, &out.join(format!("p3-{}-center.png", theme.as_str()))).unwrap();
            app.st.ui.insert("quicksettings_group", policy::group_id("Discord"));
            ui::render_to_png(&super::super::popups::quicksettings(&app.st), 1200, 1200, &out.join(format!("p3-{}-center-open.png", theme.as_str()))).unwrap();
            app.st.ui.remove("quicksettings_group");
            app.st.ui.insert("powermenu_confirm", 5);
            ui::render_to_png(&super::super::popups::powermenu(&app.st), 1200, 760, &out.join(format!("p3-{}-powermenu-confirm.png", theme.as_str()))).unwrap();
            app.st.ui.remove("powermenu_confirm");
        }
        crate::theme::set(crate::theme::Theme::Dark);
        cfg::install(Settings::builtin());
    }

    /// GNOME has its page for the commands of the user; on Hyprland it is this
    /// one, and what is not as it came says so.
    #[test]
    fn hyprland_adds_removes_and_puts_back() {
        let mut app = super::super::ShellApp::new();
        let rows = json!([{"id": "nuestros/lanzador", "command": "Launcher", "keys": "Super+R", "mode": "default", "changed": true},
            {"id": "personal/own0", "command": "Browser", "keys": "", "mode": "default"}]);
        app.st.topics.insert("shortcuts", json!({"bindings": rows, "capture": null, "clash": null}));
        let has = |st: &State, key: &str| ui::locate(&gnome_shortcuts(st), 800.0, 4000.0, key).is_some();
        let _s = crate::session::pretend(crate::session::Wm::Hyprland);
        assert!(has(&app.st, "settings_sc_reset_nuestros/lanzador") && has(&app.st, "settings_sc_remove_personal/own0"));
        assert!(!has(&app.st, "settings_sc_remove_nuestros/lanzador") && !has(&app.st, "settings_sc_new"));
        set_shortcut_query("mpv --shuffle ~/Music".into());
        assert!(has(&app.st, "settings_sc_new"));
        drop(_s);
        assert!(!has(&app.st, "settings_sc_new") && !has(&app.st, "settings_sc_remove_personal/own0"));
        set_shortcut_query(String::new());
    }

    /// asusd names its profiles in Spanish; Ajustes shows them in
    /// the window's language.
    #[test]
    fn asus_profiles_follow_the_language() {
        let mut app = crate::views::ShellApp::new();
        app.st.topics.insert(
            "rog",
            json!({"available": true, "profile": 1, "profiles": [{"id": 2, "name": "Silencioso"}, {"id": 0, "name": "Equilibrado"}, {"id": 1, "name": "Rendimiento"}, {"id": 4, "name": "Personalizado"}]}),
        );
        let names = |st: &State| rog_profiles(st).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        let mut s = Settings::builtin();
        s.set_cli("general.language", "en").unwrap();
        cfg::install(s);
        assert_eq!(names(&app.st), ["Quiet", "Balanced", "Performance"]);
        crate::i18n::install(false);
        assert_eq!(names(&app.st), ["Silencioso", "Equilibrado", "Rendimiento"]);
    }
}
