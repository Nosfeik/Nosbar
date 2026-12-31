//! Pildora quick settings panel (12a): user and session buttons, brightness
//! and volume, power profile, the six toggles, a footer with the date, the
//! weather and the battery, and the notifications under it when there are
//! some. The Wi-Fi list takes the place of the controls (`wifi_menu`).

use serde_json::Value;

use super::super::bar::{json_bool, json_f64, json_str};
use super::super::{Msg, State};
use super::tokens as t;
use super::widgets::{self as w, card, circle_button, icon, label, round_image, segmented_glide, slider, toggle};
use crate::settings::{tr, Val};
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius, Screen};


fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).into()).collect())
}

/// Between a number and its unit: a thin space (Lexend has no narrow
/// no-break one; the labels never wrap).
const THIN: char = '\u{2009}';

/// `sys.uptime` ("1d 6:12", "6:12", "12 min") as the 12a writes it, the
/// same in the panel and the calendar: "1 d 6 h".
pub(super) fn uptime(raw: &str) -> String {
    let (days, rest) = match raw.split_once('d') {
        Some((d, r)) => (d.trim().parse::<u64>().ok(), r.trim()),
        None => (None, raw.trim()),
    };
    let hm = rest.split_once(':').and_then(|(h, m)| Some((h.parse::<u64>().ok()?, m.parse::<u64>().ok()?)));
    match (days, hm) {
        (Some(d), Some((h, _))) => format!("{d}{THIN}d {h}{THIN}h"),
        (None, Some((h, m))) => format!("{h}{THIN}h {m}{THIN}min"),
        _ => match raw.trim().split_once(' ') {
            Some((n, unit)) if n.parse::<u64>().is_ok() && !unit.contains(' ') => format!("{n}{THIN}{unit}"),
            _ => raw.to_owned(),
        },
    }
}

fn host() -> String {
    let h = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let h = h.trim();
    let mut c = h.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// "mié 16 dic" (or "Wed, Dec 16").
pub fn short_date(now: chrono::DateTime<chrono::Local>) -> String {
    crate::settings::format_clock(crate::i18n::tr("%a %-d %b", "%a, %b %-d"), &now).unwrap_or_default()
}

fn header(st: &State) -> Element<Msg> {
    let user = std::env::var("USER").unwrap_or_default();
    let up = uptime(json_str(st.topic("sys"), "uptime"));
    let avatar = super::super::bar::avatar_path();
    let face = if avatar.is_file() {
        round_image(avatar, 48.0)
    } else {
        icon(w::USER, 32.0).with(|s| {
            s.width = Some(48.0);
            s.height = Some(48.0);
        })
    };
    // What is left between the avatar and the session capsule (3 buttons
    // of 36 px, 4 apart, 4 of padding): the capsule keeps the panel's
    // padding. A long host or uptime first drops the clock (the uptime
    // reads as in the calendar), then the host ends in "…".
    const AFTER_HOST: f32 = 8.0;
    let room = t::PANEL_WIDTH - 2.0 * t::PANEL_PAD - 48.0 - 2.0 * 16.0 - (3.0 * 36.0 + 2.0 * 4.0 + 2.0 * 4.0);
    let host = host();
    let width = |s: &str| super::super::steady::widest(&[s], t::BODY, FontWeight::Normal, ui::Font::Sans);
    let full = t::ICON_SMALL + 4.0 + width(&up);
    let (since, since_w) = if width(&host) + AFTER_HOST + full <= room {
        (ui::row(vec![icon(w::CLOCK, t::ICON_SMALL), label(up, t::BODY, FontWeight::Normal)]).spacing(4.0), full)
    } else {
        let w = width(&up);
        (label(up, t::BODY, FontWeight::Normal), w)
    };
    let host = w::line(host, t::BODY, FontWeight::Normal).with(|s| s.max_width = Some((room - AFTER_HOST - since_w).max(0.0)));
    let who = ui::column(vec![
        w::line(user, t::TITLE, FontWeight::Bold).with(|s| s.height = Some(20.0)),
        ui::row(vec![host, since])
            .spacing(AFTER_HOST)
            .halign(Align::Start)
            .with(|s| {
                s.margin.top = 4.0;
                s.height = Some(16.0);
                s.color = Some(t::text2());
            }),
    ])
    .with(|s| s.width = Some(room))
    .valign(Align::Center);
    let session = ui::row(vec![
        // The same gear as the bar's (Ajustes, Super+Coma).
        circle_button("pl_qs_settings", crate::ui::icons::SETTINGS, 36.0, t::ICON, None, Msg::Toggle(super::super::settings::WINDOW))
            .tooltip(tr("Ajustes", "Settings")),
        // The power menu's lock, on any session.
        circle_button("pl_qs_lock", w::LOCK, 36.0, t::ICON, None, super::powermenu::lock("quicksettings"))
        .tooltip(tr("Bloquear", "Lock")),
        circle_button("pl_qs_power", w::POWER, 36.0, t::ICON, None, Msg::Toggle("powermenu"))
            .tooltip(tr("Apagar", "Power off")),
    ])
    .spacing(4.0)
    .valign(Align::Center)
    .with(|s| {
        s.padding = Edges::all(4.0);
        s.radius = Radius::all(22.0);
        s.background = Some(t::surface());
    });
    ui::row(vec![face.valign(Align::Center), who, session]).spacing(16.0).with(|s| s.height = Some(48.0))
}

fn slider_row(topic: &'static str, level: f64, glyph: &str) -> Element<Msg> {
    let level = level.clamp(0.0, 100.0);
    ui::row(vec![
        icon(glyph, t::ICON).with(|s| s.color = Some(t::text2())).valign(Align::Center),
        slider(format!("quicksettings/{topic}"), (level / 100.0) as f32, 32.0, move |v| {
            run(&[topic, "set", &format!("{:.0}", v.clamp(0.0, 1.0) * 100.0)])
        })
        .expand(true),
        // Right-aligned in its 44 px column: the "%" signs line up.
        ui::row(vec![ui::spacer().expand(true), label(crate::i18n::percent(level), t::BODY, FontWeight::Normal)])
            .with(|s| s.width = Some(44.0))
            .valign(Align::Center),
    ])
    .spacing(16.0)
    .with(|s| s.height = Some(32.0))
}

fn sliders(st: &State) -> Element<Msg> {
    let volume = st.topic("volume");
    let mut rows = Vec::with_capacity(2);
    if let Some(level) = st.topic("brightness")["level"].as_f64() {
        rows.push(slider_row("brightness", level, w::SUN));
    }
    let level = json_f64(volume, "level");
    let glyph = if json_bool(volume, "muted") {
        w::SPEAKER_X
    } else if level < 50.0 {
        w::SPEAKER_LOW
    } else {
        w::SPEAKER
    };
    rows.push(slider_row("volume", level, glyph));
    ui::column(rows).spacing(8.0)
}

/// Glide of the profile's accent pill (`ui::tween`): it slides to a new
/// profile, from a click or from elsewhere.
const PROFILE_GLIDE: &str = "quicksettings/profile";

/// Power profile (power-profiles-daemon), when it is there.
fn profiles(st: &State) -> Option<Element<Msg>> {
    let power = st.topic("power");
    if power["available"] != true {
        return None;
    }
    let active = json_str(power, "profile");
    let list: Vec<&str> = power["profiles"].as_array()?.iter().filter_map(Value::as_str).collect();
    if list.is_empty() {
        return None;
    }
    let share = |p: &str| match p {
        "power-saver" => 1.0,
        "balanced" => 1.1,
        _ => 1.3,
    };
    Some(segmented_glide(
        t::PANEL_WIDTH - 2.0 * t::PANEL_PAD,
        list.iter()
            .map(|p| {
                (
                    crate::services::power::profile_label(p).to_owned(),
                    *p == active,
                    run(&["power", "profile", p]),
                    share(p),
                )
            })
            .collect(),
        Some(PROFILE_GLIDE),
    ))
}

fn toggles(st: &State) -> Element<Msg> {
    let notes = st.topic("notifications");
    let volume = st.topic("volume");
    let net = &st.topic("sys")["network"];
    let net_type = json_str(net, "type");
    let radio_off = super::super::wifi_menu::radio_off(st);
    let wifi_on = !radio_off && net_type == "wifi";
    let (wifi_glyph, wifi_name, wifi_state) = match net_type {
        "wired" => (w::ETHERNET, "Ethernet", None),
        _ if radio_off => (w::WIFI_SLASH, "Wi-Fi", None),
        "wifi" => (w::WIFI, "Wi-Fi", Some(json_str(net, "ssid")).filter(|s| !s.is_empty()).or(Some(json_str(net, "label")))),
        _ => (w::WIFI_X, "Wi-Fi", None),
    };
    let bt = st.topic("bluetooth");
    let bt_on = json_bool(bt, "powered");
    let dark = !crate::theme::is_light();
    let night = json_bool(st.topic("nightlight"), "active");
    // No gamma (the compositor said `failed`): dimmed and inert.
    let night_ok = st.topic("nightlight")["available"] != false;
    let dnd = notes["dnd"]["enabled"].as_bool().unwrap_or(notes["dnd"]["state"] == "on");
    let mic = volume["mute"]["state"] != "on";
    // Every toggle fills a third of the row and centers its pill and
    // names in it, so turning one on (a wider pill) or a longer state
    // moves none of the others.
    let cell = |e: Element<Msg>| e.halign(Align::Fill).expand(true);
    let row1 = ui::row(vec![
        cell(
            toggle("qs_network", wifi_glyph, wifi_name, wifi_state, wifi_on || net_type == "wired", Msg::WifiMenu(true))
                .on_right_click(run(&["wifi", "toggle"])),
        ),
        cell(toggle(
            "qs_bluetooth",
            if bt_on { w::BLUETOOTH } else { w::BLUETOOTH_SLASH },
            "Bluetooth",
            None,
            bt_on,
            run(&["bluetooth", if bt_on { "off" } else { "on" }]),
        )),
        cell(toggle("qs_theme", w::MOON, tr("Oscuro", "Dark"), None, dark, Msg::ThemeToggle)),
    ])
    .homogeneous(true);
    let row2 = ui::row(vec![
        cell(
            toggle(
                "qs_night",
                crate::ui::icons::NIGHT_LIGHT,
                tr("Luz nocturna", "Night light"),
                None,
                night,
                match night_ok {
                    true => Msg::Setting("display.night_light", Val::Str(if night { "off" } else { "on" }.into())),
                    false => Msg::Many(Vec::new()),
                },
            )
            .with(|s| s.opacity = if night_ok { 1.0 } else { 0.4 }),
        ),
        cell(toggle(
            "qs_dnd",
            w::BELL_SLASH,
            tr("Silencio", "Silence"),
            None,
            dnd,
            run(&["notify", "dnd"]),
        )),
        cell(toggle(
            "qs_mic",
            if mic { w::MIC } else { w::MIC_SLASH },
            tr("Micrófono", "Microphone"),
            None,
            mic,
            run(&["volume", "mic-toggle"]),
        )),
    ])
    .homogeneous(true);
    // The first row keeps the room of the Wi-Fi's second line (its
    // network) when there is none: turning Wi-Fi off moves nothing below.
    let row1 = row1.with(|s| s.min_height = Some(TOGGLE_H + TOGGLE_STATE_H));
    ui::column(vec![row1.valign(Align::Start), row2.valign(Align::Start)]).spacing(16.0)
}

/// A toggle: its pill, the gap and its name (`widgets::toggle`), and the
/// state line under the name.
const TOGGLE_H: f32 = 48.0 + 8.0 + 16.0;
const TOGGLE_STATE_H: f32 = 16.0;

fn footer(st: &State) -> Element<Msg> {
    let mut left = vec![label(short_date(chrono::Local::now()), t::BODY, FontWeight::Medium)];
    let weather = st.topic("weather");
    if let Some(temp) = weather["temp"].as_f64() {
        let glyph = w::weather_glyph(weather["code"].as_i64().unwrap_or(3), weather["is_day"] != false);
        left.push(
            ui::row(vec![icon(glyph, t::ICON_SMALL), label(format!("{temp:.0}°"), t::BODY, FontWeight::Normal)])
                .spacing(4.0)
                .with(|s| s.color = Some(t::text2()))
                .tooltip(super::super::weather::description(weather)),
        );
    }
    let mut parts = vec![ui::row(left).spacing(12.0).valign(Align::Center), ui::spacer()];
    let sys = st.topic("sys");
    if let Some(b) = super::super::battery::Battery::from_sys(sys) {
        let plugged = b.charging() || sys["battery"]["on_ac"] == true;
        let mut text = vec![label(crate::i18n::percent(b.percent), t::BODY, FontWeight::Normal)];
        if plugged {
            text.push(icon(w::LIGHTNING, 12.0).with(|s| s.color = Some(t::accent())));
        }
        let bat = vec![
            super::bar::battery_glyph(b.percent as f32, false, b.low()),
            ui::row(text).spacing(4.0).valign(Align::Center),
        ];
        parts.push(ui::row(bat).spacing(8.0).valign(Align::Center).tooltip(b.tooltip()));
    }
    ui::row(parts)
        .with(|s| {
            s.height = Some(44.0);
            s.radius = Radius::all(22.0);
            s.padding = Edges::vh(0.0, 16.0);
            s.background = Some(t::surface());
        })
        .on_click(Msg::Toggle("calendar"))
        .key("pl_qs_footer")
}

/// The notifications, newest first, under the footer.
/// Tallest the list of notifications gets.
const NOTES_MAX: f32 = 360.0;
/// A first card taller than the room left is still shown (cut, to scroll)
/// down to this height; below it the list goes and the count stays.
const NOTES_MIN: f32 = 96.0;
/// The history's scroll indicator (3 px) and its gap to the cards.
const NOTES_BAR: f32 = 9.0;

fn notifications(st: &State, budget: f32) -> Option<Element<Msg>> {
    let list = st.topic("notifications")["notifications"].as_array()?;
    if list.is_empty() {
        return None;
    }
    let hovered = st.ui("quicksettings_hover");
    // The list shows whole cards (up to `budget` px): it ends at the bottom
    // of the last one that fits instead of cutting the next in half, and
    // the count says there are more to scroll to.
    let inner = t::PANEL_WIDTH - 2.0 * t::PANEL_PAD;
    let mut fits = 0.0;
    let mut cut = None;
    for (i, n) in list.iter().rev().enumerate() {
        let card = super::notification::card(n, false, n["id"].as_i64() == Some(hovered)).key("pl_note_probe");
        let probe = ui::column(vec![card]).with(|s| s.width = Some(inner));
        let h = ui::locate(&probe, inner, 4000.0, "pl_note_probe").map_or(0.0, |r| r.3);
        let next = if i == 0 { h } else { fits + 8.0 + h };
        if next > budget {
            cut = Some(if i > 0 { fits } else if budget >= NOTES_MIN { budget } else { 0.0 });
            break;
        }
        fits = next;
    }
    let cards: Vec<Element<Msg>> = list
        .iter()
        .rev()
        .map(|n| {
            super::notification::card(n, false, n["id"].as_i64() == Some(hovered))
                .transition(format!("qs-note-{}", n["id"]))
        })
        .collect();
    let ids: Vec<String> = list.iter().filter_map(|n| n["id"].as_u64()).map(|i| i.to_string()).collect();
    let mut title = vec![label(tr("Notificaciones", "Notifications"), t::BODY, FontWeight::Medium).valign(Align::Center)];
    if cut.is_some() {
        title.push(w::badge(list.len().to_string(), t::SMALL, 20.0, 7.0).valign(Align::Center));
    }
    let head = ui::row(vec![
        ui::row(title).spacing(8.0),
        ui::spacer(),
        circle_button(
            "pl_qs_clear",
            w::TRASH,
            32.0,
            t::ICON_SMALL,
            Some(t::surface()),
            Msg::Many(ids.iter().map(|id| run(&["notify", "close", id])).collect()),
        )
        .on_release()
        .with(|s| s.color = Some(t::text2()))
        .tooltip(tr("Borrar", "Clear")),
    ])
    .valign(Align::Center);
    if cut == Some(0.0) {
        return Some(head);
    }
    let cards = ui::column(cards).spacing(8.0);
    let scroll = match cut {
        // More than fits: a 3 px indicator out in the panel's padding, 6 px
        // from the cards (they keep their width).
        Some(cut) => ui::scroll_bar("pl_qs_notes", cards, t::surface2(), t::track_line()).with(|s| {
            s.max_height = Some(cut);
            s.padding.right = NOTES_BAR;
            s.margin.right = -NOTES_BAR;
        }),
        None => ui::scroll("pl_qs_notes", cards).with(|s| s.max_height = Some(budget)),
    }
    .key("pl_qs_notes_list");
    Some(ui::column(vec![head, scroll]).spacing(12.0))
}

fn controls(st: &State, notes: f32) -> Vec<Element<Msg>> {
    let mut out = vec![header(st), sliders(st).with(|s| s.margin.top = 24.0)];
    if let Some(p) = profiles(st) {
        out.push(p.with(|s| s.margin.top = 16.0));
    }
    out.push(toggles(st).with(|s| s.margin.top = 24.0));
    out.push(footer(st).with(|s| s.margin.top = 24.0));
    if let Some(n) = notifications(st, notes) {
        out.push(n.with(|s| s.margin.top = 24.0));
    }
    out
}

/// The panel card, beside the bar at its start.
pub fn panel(st: &State) -> Element<Msg> {
    panel_with(st, NOTES_MAX)
}

/// The panel with `notes` px at most for the list of notifications.
fn panel_with(st: &State, notes: f32) -> Element<Msg> {
    let page = if super::super::wifi_menu::is_open(st) {
        ui::column(super::wifi_menu::view(st)).spacing(14.0)
    } else {
        ui::column(controls(st, notes))
    };
    // The page slides inside the card (its corners and shadow stay put),
    // like the other styles' panel.
    card(ui::column(vec![page.expand(true).transition("qs-page")]), Edges::all(t::PANEL_PAD), 0.0)
        .with(|s| s.width = Some(t::PANEL_WIDTH))
        .halign(Align::Start)
        .valign(Align::Start)
}

/// Room for the list of notifications on this screen: on a short one the
/// list gives up whole cards so the panel stays inside it.
fn notes_budget(st: &State, screen: Screen) -> f32 {
    let g = w::popup_gap();
    let height = screen.height as f32;
    let room = if st.pos.horizontal() { height - super::super::popup_spacer_top() - g } else { height - 2.0 * g };
    let probe = ui::row(vec![panel(st).key("pl_qs_fit").halign(Align::Start).valign(Align::Start)]);
    let Some(h) = ui::locate(&probe, 4000.0, 4000.0, "pl_qs_fit").map(|r| r.3) else {
        return NOTES_MAX;
    };
    if h <= room {
        return NOTES_MAX;
    }
    let list = ui::locate(&probe, 4000.0, 4000.0, "pl_qs_notes_list").map_or(0.0, |r| r.3);
    (list - (h - room)).max(0.0)
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    // At the start of the bar like the 12a, by the avatar, whatever opened
    // it (the shortcut, the avatar or an indicator): it never moves.
    w::place(st, Align::Start, 0.0, panel_with(st, notes_budget(st, screen)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn uptime_as_the_12a_writes_it() {
        assert_eq!(super::uptime("1d 6:12"), "1\u{2009}d 6\u{2009}h");
        assert_eq!(super::uptime("6:05"), "6\u{2009}h 5\u{2009}min");
        assert_eq!(super::uptime("12 min"), "12\u{2009}min");
        assert_eq!(super::uptime("up a while"), "up a while");
    }

    #[test]
    fn on_a_short_screen_the_list_ends_on_a_whole_card_inside_it() {
        use crate::theme::{self, ColorStyle, Theme};
        use crate::ui::{probe::Probe, Screen};
        use serde_json::json;
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let (w, h) = (1366u32, 768u32);
        for pos in [super::super::super::BarPos::Left, super::super::super::BarPos::Top] {
            let mut st = super::super::popup_shots::sample(pos, w, h);
            let notes: Vec<_> = (1..=8)
                .map(|id| json!({"id": id, "app_name": "kitty", "summary": format!("Aviso {id}"),
                    "body": "Una línea de texto del aviso", "timestamp": chrono::Local::now().timestamp(), "actions": []}))
                .collect();
            st.topics.get_mut("notifications").unwrap()["notifications"] = json!(notes);
            let el = super::view(&st, Screen { width: w, height: h });
            let mut probe = Probe::new();
            let list = probe.rect_of(&el, w as f32, h as f32, "pl_qs_notes_list").expect("the list");
            let g = super::w::popup_gap();
            assert!(list.1 + list.3 + super::t::PANEL_PAD <= h as f32 - g + 0.5, "{list:?}");
            // The list's bottom is the bottom of one of its cards.
            let ends = (1..=8).filter_map(|id| probe.rect_of(&el, w as f32, h as f32, &format!("qs-note-{id}")));
            assert!(ends.into_iter().any(|c| (c.1 + c.3 - (list.1 + list.3)).abs() < 0.5), "{list:?}");
        }
        theme::scoped(None);
    }

    #[test]
    fn the_header_keeps_the_panel_padding() {
        use crate::theme::{self, ColorStyle, Theme};
        use crate::ui;
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let mut st = super::super::popup_shots::sample(super::super::super::BarPos::Left, 1600, 1000);
        st.topics.get_mut("sys").unwrap()["uptime"] = serde_json::json!("12d 23:59");
        let el = ui::row(vec![super::panel(&st).key("panel")]);
        let p = ui::locate(&el, 4000.0, 4000.0, "panel").unwrap();
        let power = ui::locate(&el, 4000.0, 4000.0, "pl_qs_power").unwrap();
        theme::scoped(None);
        assert!(power.0 + power.2 + 4.0 <= p.0 + p.2 - super::t::PANEL_PAD + 0.5, "{power:?} in {p:?}");
    }

    /// A segmented control (with or without a glide) keeps its names over
    /// the pill while a view transition moves the pill: near the end the
    /// newly chosen name shows on the pill instead of under it.
    #[test]
    fn segmented_names_stay_over_the_pill_through_a_view_transition() {
        use crate::theme::{self, ColorStyle, Theme};
        use crate::ui::{probe::Probe, transition::{preview, Transition}};
        use super::super::super::Msg;
        for theme_ in [Theme::Light, Theme::Dark] {
            theme::scoped(Some((theme_, ColorStyle::Pildora)));
            for glide in [None, Some("quicksettings/test-seg")] {
                let control = |chosen: usize| {
                    crate::ui::tween::forget("quicksettings");
                    let opts = ["Ahorro", "Equilibrado", "Rendimiento"]
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (t.to_string(), i == chosen, Msg::Many(Vec::new()), 1.0))
                        .collect();
                    crate::ui::row(vec![super::w::segmented_glide(336.0, opts, glide)])
                };
                let (old, new) = (control(0), control(2));
                let mut probe = Probe::new();
                let pill = probe.rect_of(&new, 400.0, 80.0, &format!("{}-on", glide.unwrap_or("pl-seg-Ahorro"))).expect("the pill");
                let name = probe.ink(&new, 400.0, 80.0).into_iter().find(|i| i.what == "text:Rendimiento").expect("the name").rect;
                let t = Transition::fade();
                let at = (t.ms as f32 * 0.9) as u64;
                // Opening (the panel comes in) and moving (the choice changes).
                for (when, before) in [("opening", None), ("moving", Some(&old))] {
                    let f = &preview(before, &new, 400, 80, &t, true, &[at])[0];
                    let px = |x: usize, y: usize| {
                        let i = (y * 400 + x) * 4;
                        [f.data()[i], f.data()[i + 1], f.data()[i + 2]]
                    };
                    let fill = px((pill.0 + pill.2 / 2.0) as usize, (pill.1 + 2.0) as usize);
                    let mut far = 0;
                    for y in name.1 as usize..(name.1 + name.3) as usize {
                        for x in name.0 as usize..(name.0 + name.2) as usize {
                            far = far.max(px(x, y).iter().zip(fill).map(|(a, b)| a.abs_diff(b)).max().unwrap());
                        }
                    }
                    assert!(far > 120, "{theme_:?} {glide:?} {when}: the name is under the pill {fill:?} (inkiest {far})");
                }
            }
        }
        crate::ui::tween::forget("quicksettings");
        theme::scoped(None);
    }
}
