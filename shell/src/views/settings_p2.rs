//! Ajustes: Pantalla, Red, Bluetooth y Sonido.
//!
//! Controls for `settings.rs`'s catalog (`Ctl::Custom`), the panel's modal
//! dialogs (Wi-Fi password, "keep this display configuration?", Bluetooth
//! pairing questions from `services::bluetooth`'s agent) and the
//! glue the app calls: which services to wake while a page is visible,
//! applying `display.*` / `sound.*` settings to the services, and saving the
//! monitor layout after it was confirmed.
//!
//! Every action is a `Msg::Run` (backend command on a worker thread). The
//! Wi-Fi password is the exception: it lives only here (UI thread) until
//! Enter / "Conectar", then goes straight to `network::connect_with_password`
//! and is wiped; it never becomes a command line or a log line.

use std::cell::RefCell;

use super::notch::kit as k;
use super::settings_look as look;
use super::{Msg, State};
use crate::i18n::with;
use crate::services::machine::{self, Thing};
use crate::services::outputs::{self, Rect};
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme as t;
use crate::ui::icons as ic;
use crate::ui::{self, Align, Color, Drag, DragPhase, Edges, Element, Ellipsize, FontWeight, Radius, Style};
use serde_json::Value;

/// `Msg::Input` / `Msg::Submit` field of the password dialog.
pub const PASSWORD: &str = "settings_wifi_password";
/// `State::ui` key: show the password in clear.
pub const EYE: &str = "settings_wifi_eye";
/// `Msg::Input` / `Msg::Submit` field of the Bluetooth passkey / PIN dialog.
pub const BT_CODE: &str = "settings_bt_code";
/// `Msg::Drag` source of the monitor canvas.
pub const CANVAS: &str = "settings_outputs_canvas";

const CANVAS_W: f32 = 560.0;
// 180 (was 210): with one monitor the whole Acomodo row fits in the first
// frame at 1600x1000, its note included.
const CANVAS_H: f32 = 180.0;
const CANVAS_PAD: f32 = 18.0;

/// Between the rows of a list.
const ITEM_GAP: f32 = 2.0;

const ICON_LOCK: &str = "\u{f033e}";
const ICON_REFRESH: &str = "\u{f0450}";
pub const ICON_BT: &str = "\u{f00af}";
const ICON_BT_ON: &str = "\u{f00b1}";
const ICON_MOUSE: &str = "\u{f037d}";
const ICON_KEYBOARD: &str = "\u{f030c}";
const ICON_PHONE: &str = "\u{f011c}";
const ICON_GAMEPAD: &str = "\u{f0297}";
const ICON_LAPTOP: &str = "\u{f0322}";
/// nf-md battery 10 %, 20 %, ... 100 %; empty below 5 %.
const BATTERY_LEVELS: [&str; 10] = [
    "\u{f007a}", "\u{f007b}", "\u{f007c}", "\u{f007d}", "\u{f007e}",
    "\u{f007f}", "\u{f0080}", "\u{f0081}", "\u{f0082}", "\u{f0079}",
];
const ICON_BATTERY_EMPTY: &str = "\u{f008e}";
const ICON_SPEAKER: &str = "\u{f04c3}";
const ICON_HEADPHONES: &str = "\u{f02cb}";
const ICON_MIC: &str = "\u{f036c}";
const ICON_MIC_OFF: &str = "\u{f036d}";
const ICON_VOLUME: &str = "\u{f057e}";
const ICON_MUTE: &str = "\u{f075f}";
const ICON_CHECK: &str = "\u{f012c}";
const ICON_EYE: &str = "\u{f0208}";
const ICON_EYE_OFF: &str = "\u{f0209}";
const ICON_DOWN: &str = "\u{f0045}";
const ICON_UP: &str = "\u{f005d}";
const ICON_SUN: &str = "\u{f00e0}";
const WIFI_LEVELS: [&str; 5] = ["\u{f092f}", "\u{f091f}", "\u{f0922}", "\u{f0925}", "\u{f0928}"];

// ---------------------------------------------------------------- view-local state

#[derive(Default)]
struct UiState {
    password: String,
    drag: Option<DragState>,
    save_seq: Option<u64>,
    watching: [bool; 5],
    /// The cameras were listed since Ajustes opened, and the ones asked what
    /// they offer.
    listed: bool,
    asked: std::collections::HashSet<String>,
    /// Passkey / PIN typed in the Bluetooth dialog, and for which question.
    bt_code: String,
    bt_code_for: Option<u64>,
    /// Last pairing question that opened the panel, and the last one refused
    /// because the panel closed (each happens once per question).
    bt_opened: Option<u64>,
    bt_refused: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
struct DragState {
    name: String,
    /// Pointer offset inside the output, in screen pixels.
    grab: (f64, f64),
    /// Current top-left of the dragged output, in screen pixels.
    pos: (f64, f64),
}

thread_local! {
    static UI: RefCell<UiState> = RefCell::new(UiState::default());
}

fn ui_state<R>(f: impl FnOnce(&mut UiState) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8.
    unsafe { s.as_bytes_mut().fill(0) };
    s.clear();
}

/// Panel opened or closed: forget the password, the pairing code and any drag.
pub fn reset_ui() {
    ui_state(|u| {
        wipe(&mut u.password);
        wipe(&mut u.bt_code);
        u.drag = None;
    });
}

pub fn set_password(text: String) {
    ui_state(|u| {
        wipe(&mut u.password);
        u.password = text;
    });
}

/// What was typed in the password field (here or in quick settings' Wi-Fi
/// list) while a prompt is `pending`; once it isn't, it is wiped.
pub fn password_draft(pending: bool) -> String {
    ui_state(|u| {
        if !pending {
            wipe(&mut u.password);
        }
        u.password.clone()
    })
}

/// Enter or "Conectar" in the password dialog.
pub fn submit_password(st: &State) {
    let Some(ssid) = st.topic("wifi")["need_password"].as_str().map(str::to_string) else {
        return;
    };
    let password = ui_state(|u| std::mem::take(&mut u.password));
    if password.is_empty() {
        return;
    }
    crate::services::network::connect_with_password(ssid, password);
}

pub fn set_bt_code(text: String) {
    ui_state(|u| u.bt_code = text);
}

/// What was typed for the pairing question `id`; another question starts
/// empty.
pub fn bt_code_draft(id: u64) -> String {
    ui_state(|u| {
        if u.bt_code_for.replace(id) != Some(id) {
            wipe(&mut u.bt_code);
        }
        u.bt_code.clone()
    })
}

/// 1 to 6 digits (BlueZ pads it to 6 on the other side).
pub fn parse_passkey(s: &str) -> Option<u32> {
    let s = s.trim();
    ((1..=6).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// Enter or "Emparejar" in the passkey / PIN dialog. A code that can't be
/// right stays in the field.
pub fn submit_bt_code(st: &State) {
    use crate::services::bluetooth::{self as bt, Answer};
    let Some((id, r)) = bt_request(st) else {
        return;
    };
    let text = ui_state(|u| u.bt_code.trim().to_string());
    let answer = match r["kind"].as_str() {
        Some("passkey") => parse_passkey(&text).map(Answer::Passkey),
        Some("pin") => bt::valid_pin(&text).then(|| Answer::Pin(text)),
        _ => None,
    };
    if let Some(a) = answer {
        ui_state(|u| wipe(&mut u.bt_code));
        bt::answer(id, a);
    }
}

/// The open pairing question of the agent, with its id.
fn bt_request(st: &State) -> Option<(u64, &Value)> {
    let r = &st.topic("bluetooth")["request"];
    r["id"].as_u64().map(|id| (id, r))
}

/// A pairing question arrived: true the first time we see it (the app opens
/// the panel on the Bluetooth page for it).
pub fn bt_request_is_new(bluetooth: &Value) -> bool {
    match bluetooth["request"]["id"].as_u64() {
        Some(id) => ui_state(|u| u.bt_opened.replace(id) != Some(id)),
        None => false,
    }
}

/// Settings is closed (Escape, click outside, close-all) with a pairing
/// question open: answer no, once, instead of leaving BlueZ waiting on a
/// dialog nobody sees.
pub fn bt_panel_closed(st: &State) {
    let Some((id, _)) = bt_request(st) else {
        return;
    };
    if ui_state(|u| u.bt_refused.replace(id)) != Some(id) {
        crate::services::bluetooth::answer(id, crate::services::bluetooth::Answer::Reject);
    }
}

// ---------------------------------------------------------------- glue for the app

/// Section ids of this phase, in `SECTIONS` order of the panel.
pub const SECTION_IDS: [&str; 5] = ["display", "network", "bluetooth", "sound", "recorder"];

/// What the pages of Ajustes ask of the machine while they are on screen.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Wake {
    Displays,
    Network(bool),
    Bluetooth(bool),
    Sound(bool),
    /// The models that were brought.
    Models,
    /// The names of the cameras. The kernel has them: none is opened.
    Cameras,
    /// What this camera offers, from what the kernel keeps: it isn't opened either.
    CameraModes(String),
}

#[cfg(test)]
thread_local! {
    /// What was asked: a test asks nothing of the machine it runs on.
    pub(super) static WOKEN: RefCell<Vec<Wake>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn wake(what: Wake) {
    WOKEN.with_borrow_mut(|w| w.push(what));
}

#[cfg(not(test))]
fn wake(what: Wake) {
    use crate::services::{bluetooth, brightness, network, recorder, sound};
    match what {
        Wake::Displays => {
            let _ = outputs::command(&["refresh"]);
            brightness::refresh();
        }
        Wake::Network(on) => network::watch(on),
        Wake::Bluetooth(on) => bluetooth::watch(on),
        Wake::Sound(on) => sound::watch(sound::Viewer::Settings, on),
        Wake::Models => {
            recorder::noise::look();
            recorder::voice::shop::look();
            recorder::matte::look();
        }
        Wake::Cameras => *super::snip::cameras() = recorder::take::devices(),
        // On its own thread, and it keeps what they say.
        Wake::CameraModes(path) => recorder::take::modes::learn(path),
    }
}

/// The page on screen wakes its services and the others sleep. A search
/// (None) wakes nothing: what it finds shows what is known, for a letter
/// somebody types is not a reason to scan, to listen or to open a device.
pub fn shown(page: Option<&str>) {
    if !ui_state(|u| std::mem::replace(&mut u.listed, true)) {
        wake(Wake::Cameras);
    }
    watch(SECTION_IDS.map(|id| page == Some(id)));
}

/// Ajustes is not on screen: everything sleeps.
pub fn sleep() {
    ui_state(|u| {
        u.listed = false;
        u.asked.clear();
    });
    watch(Default::default());
}

/// The row of this camera is in view in its page: what it offers is asked, the
/// first time.
pub fn ask_modes(path: String) {
    if ui_state(|u| u.asked.insert(path.clone())) {
        wake(Wake::CameraModes(path));
    }
}

/// What a setting shows is nobody's to say yet: its page wakes who knows. In a
/// search it would be waited for in vain.
pub fn unknown(id: &str, st: &State) -> bool {
    let topic = match id {
        "net_wifi" | "net_saved" => "wifi",
        "net_vpn" => "vpn",
        "net_speed" => "netspeed",
        "bt_adapter" | "bt_paired" | "bt_available" => "bluetooth",
        "snd_output" | "snd_input" | "snd_apps" | "rec_mic_device" => "audio_devices",
        "disp_outputs" | "disp_arrange" => "outputs",
        _ => return false,
    };
    st.topic(topic).is_null()
}

/// `visible[i]`: the page `SECTION_IDS[i]` is on screen.
fn watch(visible: [bool; 5]) {
    let before = ui_state(|u| std::mem::replace(&mut u.watching, visible));
    if before == visible {
        return;
    }
    if visible[0] && !before[0] {
        wake(Wake::Displays);
    }
    if visible[1] != before[1] {
        wake(Wake::Network(visible[1]));
    }
    if visible[2] != before[2] {
        wake(Wake::Bluetooth(visible[2]));
    }
    // Both have the microphones.
    let sound = |v: [bool; 5]| v[3] || v[4];
    if sound(visible) != sound(before) {
        wake(Wake::Sound(sound(visible)));
    }
    if visible[4] && !before[4] {
        wake(Wake::Models);
    }
    if !visible[1] {
        reset_ui();
    }
}

fn night_config(s: &Settings) -> crate::services::nightlight::Config {
    use crate::services::nightlight::{Config, Mode};
    let int = |k: &str, d: i64| s.get(k).as_int().unwrap_or(d);
    Config {
        mode: Mode::parse(s.get("display.night_light").as_str().unwrap_or("off")),
        temp: s.get("display.night_temp").as_float().unwrap_or(4000.0).round() as u32,
        start: int("display.night_start", 1200).clamp(0, 1439) as u32,
        end: int("display.night_end", 420).clamp(0, 1439) as u32,
    }
}

/// GNOME's night light changed (or was just read): `display.night_*` show it
/// and settings.toml keeps what it had.
pub fn mirror_night(gnome: &Value) {
    let mut s = cfg::current();
    let mut put = |key: &'static str, v: Option<Val>| {
        if let Some(v) = v {
            s.mirror(key, v);
        }
    };
    put("display.night_light", gnome["mode"].as_str().map(|m| Val::Str(m.into())));
    put("display.night_temp", gnome["temp"].as_f64().map(Val::Float));
    put("display.night_start", gnome["start"].as_i64().map(Val::Int));
    put("display.night_end", gnome["end"].as_i64().map(Val::Int));
    crate::services::nightlight::gnome::mirrored(night_config(&s));
    if s != cfg::current() {
        crate::bus::publish("settings", &s.to_json());
        cfg::install(s);
    }
}

/// Push `display.*` and `sound.*` to their services (cheap; call after any change).
pub fn apply(s: &Settings) {
    use crate::services::{idle, nightlight, pulse};
    let int = |k: &str, d: i64| s.get(k).as_int().unwrap_or(d);
    nightlight::configure(night_config(s));
    idle::configure(idle::Config {
        lock_after: int("display.lock", 0).clamp(0, 600) as u32,
        screen_off_after: int("display.screen_off", 0).clamp(0, 600) as u32,
    });
    pulse::set_step(int("sound.volume_step", 5));
}

/// Session start: apply the services' settings and re-apply the saved layout.
pub fn startup(s: &Settings) {
    apply(s);
    outputs::set_saved(s.get("display.outputs").as_str().unwrap_or("").to_string());
}

/// New `outputs` topic: what to save as `display.outputs`, when the service
/// says a layout was confirmed, arranged or extended since the last one: all
/// saved layouts (`store`, one per set of outputs), or the current one.
pub fn layout_to_save(value: &Value) -> Option<String> {
    let seq = value["save_seq"].as_u64()?;
    let before = ui_state(|u| u.save_seq.replace(seq));
    // The first value only sets the baseline.
    if before.is_none_or(|b| b == seq) {
        return None;
    }
    value["store"]
        .as_str()
        .or_else(|| value["layout"].as_str())
        .filter(|l| !l.is_empty())
        .map(str::to_string)
}

/// A drag on the monitor canvas; returns what to run on drop.
pub fn drag(st: &State, d: Drag) -> Vec<Msg> {
    let outs = enabled_outputs(st);
    let Some(map) = CanvasMap::new(&outs) else {
        return Vec::new();
    };
    let (sx, sy) = map.to_screen(d.x, d.y);
    match d.phase {
        DragPhase::Start => {
            let hit = outs.iter().find(|o| {
                sx >= f64::from(o.rect.x)
                    && sx < f64::from(o.rect.x + o.rect.w)
                    && sy >= f64::from(o.rect.y)
                    && sy < f64::from(o.rect.y + o.rect.h)
            });
            ui_state(|u| {
                u.drag = hit.map(|o| DragState {
                    name: o.name.clone(),
                    grab: (sx - f64::from(o.rect.x), sy - f64::from(o.rect.y)),
                    pos: (f64::from(o.rect.x), f64::from(o.rect.y)),
                })
            });
            Vec::new()
        }
        DragPhase::Move => {
            ui_state(|u| {
                if let Some(g) = &mut u.drag {
                    g.pos = (sx - g.grab.0, sy - g.grab.1);
                }
            });
            Vec::new()
        }
        DragPhase::End => {
            let Some(g) = ui_state(|u| u.drag.take()) else {
                return Vec::new();
            };
            let pos = (sx - g.grab.0, sy - g.grab.1);
            arrange_after_drop(&outs, &g.name, pos)
                .map(|args| vec![Msg::Run(args)])
                .unwrap_or_default()
        }
    }
}

/// `outputs arrange ...` for a drop, or None when nothing moved.
fn arrange_after_drop(outs: &[Out], name: &str, pos: (f64, f64)) -> Option<Vec<String>> {
    let i = outs.iter().position(|o| o.name == name)?;
    let mut rects: Vec<Rect> = outs.iter().map(|o| o.rect).collect();
    rects[i].x = pos.0.round() as i32;
    rects[i].y = pos.1.round() as i32;
    outputs::snap(&mut rects, i);
    if rects.iter().zip(outs).all(|(r, o)| (r.x, r.y) == (o.rect.x, o.rect.y)) {
        return None;
    }
    let mut args = vec!["outputs".to_string(), "arrange".to_string()];
    args.extend(outs.iter().zip(&rects).map(|(o, r)| format!("{}={},{}", o.name, r.x, r.y)));
    Some(args)
}

// ---------------------------------------------------------------- small pieces

fn label(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(s).halign(Align::Start).with(|st| st.font_size = Some(look::size(size)))
}

fn bold(s: impl Into<String>, size: f32) -> Element<Msg> {
    label(s, size).with(|st| st.font_weight = Some(FontWeight::Bold))
}

fn muted(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text_with(s, Ellipsize::End, false, None).halign(Align::Start).with(|st| {
        st.font_size = Some(look::size(size));
        st.color = Some(t::muted());
    })
}

pub(super) fn error_line(s: &str) -> Element<Msg> {
    ui::text_with(s, Ellipsize::End, true, None).halign(Align::Start).with(|st| {
        st.font_size = Some(12.0);
        st.color = Some(t::readable_text(t::red()));
    })
}

fn glyph(s: &str, size: f32) -> Element<Msg> {
    if look::on() {
        return look::glyph(s, size);
    }
    ui::text(s).with(|st| st.font_size = Some(size))
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|s| (*s).to_string()).collect())
}

/// Small text button. `primary` = accent background.
fn button(text: &str, msg: Msg, key: String, primary: bool) -> Element<Msg> {
    if look::on() {
        return look::button(None, text, msg, key, primary);
    }
    let (normal, hover, pressed) = t::button(false, 9.0);
    let b = ui::row(vec![label(text, 12.0).halign(Align::Center).expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .with(|s| {
            s.padding = Edges::vh(5.0, 11.0);
            if primary {
                s.background = Some(t::accent());
                s.color = Some(t::accent_fg());
            }
        })
        .on_click(msg)
        .key(key)
        .valign(Align::Center);
    if primary {
        b.hover(Style { opacity: 0.85, ..Style::new() })
    } else {
        b
    }
}

/// A state shown where a `button` would go (same size): a check and the
/// text inside a 1 px outline, no fill (buttons are filled), not clickable.
fn badge(text: &str, key: String) -> Element<Msg> {
    if look::on() {
        return look::badge(text, key);
    }
    let card = super::settings::card_color();
    ui::row(vec![glyph(ICON_CHECK, 13.0).valign(Align::Center), label(text, 12.0).valign(Align::Center)])
        .spacing(5.0)
        .with(|s| {
            s.padding = Edges::vh(5.0, 11.0);
            s.radius = Radius::all(9.0);
            s.shadows = vec![t::inset_border_pub(super::settings::edge_line(card))];
        })
        .key(key)
        .valign(Align::Center)
}

fn icon_button(icon: &str, msg: Msg, key: String, tip: &str) -> Element<Msg> {
    if look::on() {
        return look::icon_button(icon, msg, key, tip);
    }
    let (normal, hover, pressed) = t::button(true, 9.0);
    ui::row(vec![glyph(icon, 16.0).halign(Align::Center).expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .with(|s| {
            s.width = Some(32.0);
            s.height = Some(30.0);
        })
        .on_click(msg)
        .key(key)
        .valign(Align::Center)
        .tooltip(tip)
}

/// Toggle switch that runs a command (not a settings key).
fn run_switch(on: bool, msg: Msg, key: String) -> Element<Msg> {
    super::settings::switch_with(on, msg, key)
}

/// Pill of choices that run commands, (label, selected, msg), in `room`
/// px: on as many lines as it takes, inside the same box.
pub(super) fn pill_in(items: Vec<(String, bool, Msg)>, key: &str, room: f32) -> Element<Msg> {
    if look::on() {
        let choices = items.into_iter().enumerate().map(|(i, (text, on, msg))| look::Choice::new(text, on, msg, format!("{key}_{i}")));
        return look::segments(key, choices.collect(), room).halign(Align::Start);
    }
    let (w, one_line) = super::settings::natural_width(ui::row(pill_buttons(items.clone(), key)).spacing(2.0));
    if w + 6.0 <= room {
        return pill_box(one_line);
    }
    pill_box(super::settings::flow(pill_buttons(items, key), room - 6.0, 2.0, 2.0))
}

fn pill_buttons(items: Vec<(String, bool, Msg)>, key: &str) -> Vec<Element<Msg>> {
    items
        .into_iter()
        .enumerate()
        .map(|(i, (text, selected, msg))| {
            let b = ui::row(vec![ui::text(text).with(|s| s.font_size = Some(12.0)).expand(true)])
                .with(|s| {
                    s.padding = Edges::vh(5.0, 10.0);
                    s.radius = Radius::all(9.0);
                    if selected {
                        s.background = Some(t::accent());
                        s.color = Some(t::accent_fg());
                        s.font_weight = Some(FontWeight::Bold);
                    }
                })
                .key(format!("{key}_{i}"));
            if selected {
                b
            } else {
                b.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(msg)
            }
        })
        .collect()
}

fn pill_box(buttons: Element<Msg>) -> Element<Msg> {
    buttons
        .with(|s| {
            s.padding = Edges::all(3.0);
            s.radius = Radius::all(12.0);
            s.background = Some(t::fg().transparentize(0.94));
        })
        .halign(Align::Start)
        .valign(Align::Center)
        .nav(ui::Nav::Pick)
}

/// Slider 0..=max percent that runs `cmd ... N` (N appended).
/// `unmute`: what raising it also runs, while it is muted.
fn percent_slider(
    key: String,
    value: f64,
    max: f64,
    cmd: Vec<String>,
    unmute: Option<Vec<String>>,
    width: f32,
) -> Element<Msg> {
    let frac = (value / max).clamp(0.0, 1.0) as f32;
    let to_msg = move |v: f32| {
        let mut args = cmd.clone();
        args.push(format!("{:.0}", f64::from(v.clamp(0.0, 1.0)) * max));
        match &unmute {
            Some(first) if v > frac => Msg::Many(vec![Msg::Run(first.clone()), Msg::Run(args)]),
            _ => Msg::Run(args),
        }
    };
    if look::on() {
        return look::slider(key, frac, format!("{value:.0}%"), Some(width), to_msg);
    }
    let bar = ui::slider(frac, ui::Direction::Row, super::settings::track_color(), t::accent(), 6.0, to_msg).key(key);
    ui::row(vec![
        super::settings::grooved(bar, 6.0).with(|s| s.width = Some(width)).valign(Align::Center),
        label(format!("{value:.0}%"), 12.0).with(|s| s.min_width = Some(38.0)),
    ])
    .spacing(10.0)
    .valign(Align::Center)
}

/// A list row inside a wide control.
fn item(children: Vec<Element<Msg>>, key: String, active: bool) -> Element<Msg> {
    item_box(children, active).key(key)
}

pub(super) fn item_box(mut children: Vec<Element<Msg>>, active: bool) -> Element<Msg> {
    if active && look::on() && t::is_glass() {
        look::on_gel(&mut children);
    }
    ui::row(children).spacing(10.0).with(|s| {
        s.padding = Edges::vh(6.0, 10.0);
        s.radius = Radius::all(10.0);
        s.min_height = Some(40.0);
        if active {
            s.background = Some(t::fg().transparentize(0.92));
        }
        if look::on() {
            look::item(s, active);
        }
    })
}

/// The name of a row of a list, as the notch's lists have it.
fn name(s: &str) -> Element<Msg> {
    if look::on() { bold(s, 13.0) } else { label(s, 13.0) }
}

/// A color of a row, unless it is the one in use: over the accent, its ink.
fn ink(active: bool, c: Color) -> Option<Color> {
    (!(active && look::on())).then_some(c)
}

fn wait(active: bool) -> Element<Msg> {
    label(tr("Un momento…", "One moment…"), 12.0).valign(Align::Center).with(|s| s.color = ink(active, t::muted()))
}

pub(super) fn list(rows: Vec<Element<Msg>>) -> Element<Msg> {
    ui::column(rows).spacing(ITEM_GAP)
}

pub(super) fn empty(text: &str) -> Element<Msg> {
    // In the look it starts where the name of its card does.
    let (v, h) = if look::on() { (0.0, 0.0) } else { (6.0, 10.0) };
    muted(text, 12.0).with(|s| s.padding = Edges::vh(v, h))
}

// ---------------------------------------------------------------- Pantalla

struct Out {
    name: String,
    primary: bool,
    rect: Rect,
}

fn enabled_outputs(st: &State) -> Vec<Out> {
    st.topic("outputs")["outputs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|o| o["enabled"].as_bool().unwrap_or(false) && o["mirror"].as_str().is_none_or(str::is_empty))
                .filter_map(|o| {
                    Some(Out {
                        name: o["name"].as_str()?.to_string(),
                        primary: o["primary"].as_bool().unwrap_or(false),
                        rect: Rect {
                            x: o["x"].as_i64()? as i32,
                            y: o["y"].as_i64()? as i32,
                            w: o["w"].as_i64()? as i32,
                            h: o["h"].as_i64()? as i32,
                        },
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Screen pixels ↔ canvas (logical) coordinates.
struct CanvasMap {
    minx: f64,
    miny: f64,
    f: f64,
    ox: f64,
    oy: f64,
}

impl CanvasMap {
    fn new(outs: &[Out]) -> Option<CanvasMap> {
        let minx = outs.iter().map(|o| o.rect.x).min()?;
        let miny = outs.iter().map(|o| o.rect.y).min()?;
        let maxx = outs.iter().map(|o| o.rect.x + o.rect.w).max()?;
        let maxy = outs.iter().map(|o| o.rect.y + o.rect.h).max()?;
        let (bw, bh) = (f64::from((maxx - minx).max(1)), f64::from((maxy - miny).max(1)));
        let (cw, ch, pad) = (f64::from(CANVAS_W), f64::from(CANVAS_H), f64::from(CANVAS_PAD));
        // Leave room around the outputs to drag one beside the others.
        let f = ((cw - 2.0 * pad) / bw).min((ch - 2.0 * pad) / bh) * 0.7;
        Some(CanvasMap {
            minx: f64::from(minx),
            miny: f64::from(miny),
            f,
            ox: (cw - bw * f) / 2.0,
            oy: (ch - bh * f) / 2.0,
        })
    }

    fn to_canvas(&self, x: f64, y: f64) -> (f32, f32) {
        ((self.ox + (x - self.minx) * self.f) as f32, (self.oy + (y - self.miny) * self.f) as f32)
    }

    /// Fractions of the canvas (from a drag) to screen pixels.
    fn to_screen(&self, fx: f32, fy: f32) -> (f64, f64) {
        (
            self.minx + (f64::from(fx) * f64::from(CANVAS_W) - self.ox) / self.f,
            self.miny + (f64::from(fy) * f64::from(CANVAS_H) - self.oy) / self.f,
        )
    }
}

fn fmt_rate(r: f64) -> String {
    if (r - r.round()).abs() < 0.005 {
        format!("{:.0} Hz", r)
    } else {
        format!("{r:.2} Hz")
    }
}

fn fmt_scale(s: f64) -> String {
    let t = format!("{s:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{t}×")
}

/// `many`: there is a primary to choose. `full`: each monitor also turns,
/// and with several (`count`) it can be off. `room`: the card's width (the
/// controls get it less their 102 px label).
fn output_card(o: &Value, many: bool, full: bool, count: usize, room: f32) -> Element<Msg> {
    let room = room - 92.0 - 10.0;
    let name = o["name"].as_str().unwrap_or("");
    let cur_res = o["mode"].as_str().unwrap_or("");
    let cur_rate = o["rate"].as_f64().unwrap_or(0.0);
    let cur_scale = o["scale"].as_f64().unwrap_or(1.0);
    let preferred = o["preferred"].as_str().unwrap_or("");
    let resolutions = o["resolutions"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut title = vec![glyph(if outputs::is_internal(name) { ICON_LAPTOP } else { ic::DISPLAY }, 16.0).valign(Align::Center), bold(name, 13.0).valign(Align::Center)];
    let power = |on: bool| {
        let msg = run(&["outputs", if on { "off" } else { "on" }, name]);
        run_switch(on, msg, format!("settings_output_on_{name}")).valign(Align::Center)
    };
    let switches = full && count > 1;
    if !o["enabled"].as_bool().unwrap_or(false) {
        if switches {
            title.extend([ui::spacer(), power(false)]);
        } else {
            title.push(muted(tr("apagado", "off"), 12.0));
        }
        return ui::row(title).spacing(8.0);
    }
    // The bar's monitor: a badge says which one it is (a state), the
    // others get the action, both at the end of the title row.
    if many {
        title.push(ui::spacer());
        title.push(if o["primary"].as_bool().unwrap_or(false) {
            badge(tr("Principal", "Primary"), format!("settings_primary_{name}"))
        } else {
            button(tr("Hacer principal", "Make primary"), run(&["outputs", "primary", name]), format!("settings_make_primary_{name}"), false)
        });
    }
    if switches {
        if !many {
            title.push(ui::spacer());
        }
        title.push(power(true));
    }
    // On Hyprland one that mirrors another shows it as it can: there is
    // nothing of its own to choose.
    if o["mirror"].as_str().is_some_and(|of| !of.is_empty()) {
        return ui::row(title).spacing(8.0);
    }
    // Resolutions: the 8 largest plus the current and preferred ones.
    let mut shown: Vec<&Value> = resolutions.iter().take(8).collect();
    for want in [cur_res, preferred] {
        if let Some(r) = resolutions.iter().find(|r| r["res"] == want) {
            if !shown.iter().any(|s| s["res"] == want) {
                shown.push(r);
            }
        }
    }
    let mut res_picks = Vec::new();
    let res_cells: Vec<Element<Msg>> = shown
        .iter()
        .filter_map(|r| {
            let res = r["res"].as_str()?;
            let selected = res == cur_res;
            let text = res.replace('x', " × ");
            if look::on() {
                res_picks.push((text, selected, run(&["outputs", "mode", name, res])));
                return None;
            }
            let key = format!("settings_res_{name}_{res}");
            Some(if selected {
                button(&text, Msg::Many(vec![]), key, true)
            } else {
                button(&text, run(&["outputs", "mode", name, res]), key, false)
            })
        })
        .collect();
    let rates: Vec<f64> = resolutions
        .iter()
        .find(|r| r["res"] == cur_res)
        .and_then(|r| r["rates"].as_array())
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let rate_pill = pill_in(
        rates
            .iter()
            .take(6)
            .map(|r| {
                (
                    fmt_rate(*r),
                    (r - cur_rate).abs() < 0.05,
                    run(&["outputs", "rate", name, &format!("{r:.2}")]),
                )
            })
            .collect(),
        &format!("settings_rate_{name}"),
        room,
    );
    // The service says which (on Hyprland only the ones it takes for this
    // mode as they are); older states: the presets.
    let mut scales: Vec<f64> = o["scales"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .filter(|v: &Vec<f64>| !v.is_empty())
        .unwrap_or_else(|| outputs::SCALES.to_vec());
    if !scales.iter().any(|s| (s - cur_scale).abs() < 0.01) {
        scales.push(cur_scale);
    }
    let scale_pill = pill_in(
        scales
            .iter()
            .map(|s| {
                (
                    fmt_scale(*s),
                    (s - cur_scale).abs() < 0.01,
                    run(&["outputs", "scale", name, &format!("{s}")]),
                )
            })
            .collect(),
        &format!("settings_scale_{name}"),
        room,
    );
    let field = |text: &str, ctl: Element<Msg>| {
        let label = ui::row(vec![muted(text, 12.0)]).with(|s| s.min_width = Some(92.0)).valign(Align::Center);
        ui::row(vec![label, ctl.expand(true)]).spacing(10.0)
    };
    let sizes = if look::on() { pill_in(res_picks, &format!("settings_res_{name}"), room - 102.0) } else { super::settings::grid_in(res_cells, 4, 6.0, room) };
    let mut rows = vec![
        ui::row(title).spacing(8.0),
        field(tr("Resolución", "Resolution"), sizes),
        field(tr("Frecuencia", "Refresh rate"), rate_pill),
    ];
    // A PRIME sink only takes the global scale: nothing to choose.
    if !o["sink"].as_bool().unwrap_or(false) {
        rows.push(field(tr("Escala", "Scale"), scale_pill));
    }
    let rotation = o["rotation"].as_u64().unwrap_or(0);
    // The laptop's panel only when it is turned (by its sensor, say).
    if full && (rotation != 0 || !outputs::is_internal(name)) {
        let turns = ["0", "90", "180", "270"].iter().zip(0u64..);
        let pill = pill_in(
            turns.map(|(d, i)| (format!("{d}°"), i == rotation, run(&["outputs", "rotate", name, d]))).collect(),
            &format!("settings_rotation_{name}"),
            room,
        );
        rows.push(field(tr("Rotación", "Rotation"), pill));
    }
    ui::column(rows).spacing(10.0)
}

/// X11's primary, or on Hyprland the one the bar keeps (`display.main`).
fn has_main() -> bool {
    !crate::session::is_wayland() || crate::session::is_hyprland()
}

pub fn outputs_control(st: &State, _: &Settings) -> Element<Msg> {
    let topic = st.topic("outputs");
    let outs = topic["outputs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if outs.is_empty() {
        return empty(tr("No se encontraron monitores", "No monitors found"));
    }
    let (gnome, full) = (topic["gnome"] == true, topic["gnome"] == true || topic["full"] == true);
    // Sway has no primary output: nothing to show or choose there.
    let primary = outs.len() > 1 && (gnome || has_main());
    let room = super::settings::row_width(st);
    let mut rows: Vec<Element<Msg>> = outs.iter().map(|o| output_card(o, primary, full, outs.len(), room)).collect();
    if full && outs.len() > 1 {
        let on = outs.iter().any(|o| o["mirrored"] == true);
        rows.push(
            ui::row(vec![
                ui::row(vec![muted(tr("Duplicar", "Mirror"), 12.0).valign(Align::Center)]).with(|s| s.width = Some(92.0)),
                run_switch(on, run(&["outputs", "mirror", if on { "off" } else { "on" }]), "settings_mirror".into()),
            ])
            .spacing(10.0),
        );
    }
    if let Some(e) = topic["error"].as_str() {
        rows.push(error_line(e));
    }
    // 12 between monitors (their bold names set them apart): with two, the
    // map below starts in the first view.
    ui::column(rows).spacing(12.0)
}

pub fn arrange_control(st: &State, _: &Settings) -> Element<Msg> {
    let outs = enabled_outputs(st);
    let Some(map) = CanvasMap::new(&outs) else {
        return empty(tr("Sin monitores", "No monitors"));
    };
    let drag = ui_state(|u| u.drag.clone());
    let mut children: Vec<Element<Msg>> = Vec::new();
    for o in &outs {
        let dragging = drag.as_ref().is_some_and(|d| d.name == o.name);
        let (x, y) = match &drag {
            Some(d) if dragging => (d.pos.0, d.pos.1),
            _ => (f64::from(o.rect.x), f64::from(o.rect.y)),
        };
        let (cx, cy) = map.to_canvas(x, y);
        let (w, h) = ((f64::from(o.rect.w) * map.f) as f32, (f64::from(o.rect.h) * map.f) as f32);
        let (cx, cy) = (cx.clamp(0.0, (CANVAS_W - w).max(0.0)), cy.clamp(0.0, (CANVAS_H - h).max(0.0)));
        let mut text = vec![bold(&o.name, 12.0).halign(Align::Center)];
        if o.primary && outs.len() > 1 && (has_main() || st.topic("outputs")["gnome"] == true) {
            text.push(muted(tr("principal", "primary"), 11.0).halign(Align::Center));
        }
        if look::on() {
            text = vec![ui::column(text).spacing(2.0).valign(Align::Center).expand(true)];
        }
        children.push(
            ui::column(text)
                .spacing(2.0)
                .valign(Align::Center)
                .halign(Align::Start)
                .with(|s| {
                    s.margin = Edges::trbl(cy.round(), 0.0, 0.0, cx.round());
                    s.width = Some(w.max(24.0));
                    s.height = Some(h.max(18.0));
                    s.radius = Radius::all(8.0);
                    s.background = Some(if dragging { t::accent() } else if look::on() { t::button_bg() } else { t::fg().transparentize(0.82) });
                    s.color = Some(if dragging { t::accent_fg() } else { t::fg() });
                    s.padding = Edges::all(4.0);
                })
                .valign(Align::Start)
                .key(format!("settings_canvas_{}", o.name)),
        );
    }
    ui::overlay(children)
        .with(|s| {
            s.width = Some(CANVAS_W);
            s.height = Some(CANVAS_H);
            s.radius = Radius::all(12.0);
            s.background = Some(if look::on() { t::bg() } else { t::fg().transparentize(0.95) });
            if look::on() && t::is_glass() {
                s.fill(super::notch::kit::well());
            }
        })
        .on_drag(|d| Msg::Drag(CANVAS, d))
        .key(CANVAS)
        .halign(Align::Center)
}

pub fn brightness_control(st: &State, _: &Settings) -> Element<Msg> {
    match st.topic("brightness")["level"].as_f64() {
        Some(level) => ui::row(vec![
            glyph(ICON_SUN, 16.0).valign(Align::Center),
            percent_slider(
                "settings_brightness".into(),
                level,
                100.0,
                vec!["brightness".into(), "set-quiet".into()],
                None,
                200.0,
            ),
        ])
        .spacing(10.0)
        .halign(Align::End)
        .valign(Align::Center),
        None => muted(tr("Sin control de brillo", "No brightness control"), 12.0)
            .halign(Align::End)
            .valign(Align::Center),
    }
}

pub(super) const MINUTE_STEPS: &[i64] = &[0, 1, 2, 3, 5, 10, 15, 20, 30, 45, 60, 90, 120];

pub(super) fn minutes_text(m: i64) -> String {
    match m {
        0 => tr("Nunca", "Never").into(),
        m if m < 60 => format!("{m} min"),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

/// − value + over `steps`, writing an Int key.
pub(super) fn steps_control(key: &'static str, value: i64, steps: &[i64], text: impl Fn(i64) -> String) -> Element<Msg> {
    steps_to(key, value, steps, text, |v| Msg::Setting(key, Val::Int(v)))
}

/// `steps_control` for a value that isn't a setting.
pub(super) fn steps_to(key: &str, value: i64, steps: &[i64], text: impl Fn(i64) -> String, to_msg: impl Fn(i64) -> Msg) -> Element<Msg> {
    let prev = steps.iter().rev().find(|v| **v < value).copied();
    let next = steps.iter().find(|v| **v > value).copied();
    if look::on() {
        return look::stepper(key, prev.map(&to_msg), text(value), next.map(&to_msg));
    }
    let step = |icon: &str, to: Option<i64>, name: &str| {
        let b = ui::row(vec![glyph(icon, 16.0).halign(Align::Center).expand(true)]).with(|s| {
            s.width = Some(32.0);
            s.height = Some(32.0);
            // Pildora: the round buttons of the steppers (its rows are
            // widget_bg already, so widget_bg would hide them).
            let pill = t::pildora();
            s.radius = Radius::all(if pill { 16.0 } else { 10.0 });
            s.background = Some(if pill { t::button_bg() } else { t::widget_bg() });
        });
        match to {
            Some(v) => b
                .hover(Style { background: Some(t::hover()), ..Style::new() })
                .on_click(to_msg(v))
                .key(format!("settings_step_{key}_{name}")),
            None => b.with(|s| s.opacity = 0.4),
        }
    };
    ui::row(vec![
        step("\u{f0374}", prev, "minus"),
        label(text(value), 13.0).halign(Align::Center).with(|s| s.min_width = Some(70.0)),
        step("\u{f0415}", next, "plus"),
    ])
    .spacing(6.0)
    .halign(Align::End)
    .valign(Align::Center)
    .key(format!("settings_steps_{key}"))
    .nav(ui::Nav::Step)
}

pub fn lock_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("display.lock", s.get("display.lock").as_int().unwrap_or(0), MINUTE_STEPS, minutes_text)
}

pub fn screen_off_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("display.screen_off", s.get("display.screen_off").as_int().unwrap_or(0), MINUTE_STEPS, minutes_text)
}

fn hhmm(m: i64) -> String {
    crate::settings::day_time((m / 60) as u32, (m % 60) as u32)
}

fn half_hours() -> Vec<i64> {
    (0..48).map(|i| i * 30).collect()
}

pub fn night_control(_: &State, s: &Settings) -> Element<Msg> {
    let options = [
        ("off", "Apagada", "Off"),
        ("on", "Encendida", "On"),
        ("schedule", "Horario", "Schedule"),
        ("auto", "Con el sol", "Sunset to sunrise"),
    ];
    // Where somebody knows where the sun is; elsewhere the hours are given.
    let n = if crate::services::gnome::offers("luz.poner") { 4 } else { 3 };
    super::settings::select("display.night_light", &s.s("display.night_light"), &options[..n])
}

pub fn night_start_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("display.night_start", s.get("display.night_start").as_int().unwrap_or(1200), &half_hours(), hhmm)
}

pub fn night_end_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("display.night_end", s.get("display.night_end").as_int().unwrap_or(420), &half_hours(), hhmm)
}

/// Ajustes → Barra → Tema automático, by hours.
pub fn theme_light_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("bar.theme_light", s.get("bar.theme_light").as_int().unwrap_or(420), &half_hours(), hhmm)
}

pub fn theme_dark_control(_: &State, s: &Settings) -> Element<Msg> {
    steps_control("bar.theme_dark", s.get("bar.theme_dark").as_int().unwrap_or(1140), &half_hours(), hhmm)
}

// ---------------------------------------------------------------- Red

fn wifi_signal(signal: i64) -> Element<Msg> {
    if look::on() {
        use super::notch::widgets::nets;
        return nets::fan(nets::level(signal), super::notch::kit::ICON);
    }
    glyph(wifi_icon(signal), 18.0).valign(Align::Center)
}

fn wifi_icon(signal: i64) -> &'static str {
    WIFI_LEVELS[((signal.clamp(0, 100) + 12) / 25) as usize]
}

pub fn wifi_control(st: &State, _: &Settings) -> Element<Msg> {
    let w = st.topic("wifi");
    if w.is_null() {
        return empty(tr("Cargando…", "Loading…"));
    }
    if !w["available"].as_bool().unwrap_or(false) {
        // The card is there and nobody drives it.
        let idle = machine::has(Thing::WifiRadio) && machine::lacks(Thing::Networks);
        return empty(if idle { tr("Falta NetworkManager", "NetworkManager is missing") } else { tr("No hay un adaptador Wi-Fi", "No Wi-Fi adapter") });
    }
    let enabled = w["enabled"].as_bool().unwrap_or(false);
    let busy = w["busy"].as_str();
    let mut rows = Vec::new();
    if let Some(e) = w["error"].as_str() {
        rows.push(error_line(e));
    }
    if enabled {
        let nets = w["networks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if nets.is_empty() {
            rows.push(empty(tr("No se ven redes", "No networks in range")));
        }
        for n in nets.iter().take(12) {
            let ssid = n["ssid"].as_str().unwrap_or("");
            let active = n["active"].as_bool().unwrap_or(false);
            let saved = n["saved"].as_bool().unwrap_or(false);
            let uuid = n["uuid"].as_str().unwrap_or("");
            let mut row = vec![wifi_signal(n["signal"].as_i64().unwrap_or(0)), name(ssid).valign(Align::Center).expand(true)];
            if busy == Some(ssid) {
                row.push(muted(tr("Conectando…", "Connecting…"), 12.0).valign(Align::Center));
            }
            if !active && n["secure"].as_bool().unwrap_or(false) {
                row.push(glyph(ICON_LOCK, 13.0).valign(Align::Center).with(|s| s.color = Some(t::fg().transparentize(0.5))));
            }
            if saved && !uuid.is_empty() {
                row.push(button(tr("Olvidar", "Forget"), run(&["wifi", "forget", uuid]), format!("settings_wifi_forget_{ssid}"), false).on_release());
            }
            if active && !uuid.is_empty() {
                row.push(button(tr("Desconectar", "Disconnect"), run(&["wifi", "disconnect", uuid]), format!("settings_wifi_down_{ssid}"), false));
            } else if !active && busy.is_none() {
                row.push(button(tr("Conectar", "Connect"), run(&["wifi", "connect", ssid]), format!("settings_wifi_up_{ssid}"), !look::on()));
            }
            rows.push(item(row, format!("settings_wifi_{ssid}"), active));
        }
    } else {
        rows.push(empty(tr("Apagado", "Off")));
    }
    list(rows)
}

/// On the line of the title: look for networks, and the radio's switch.
pub fn wifi_corner(st: &State) -> Vec<Element<Msg>> {
    let w = st.topic("wifi");
    if w["available"] != true {
        return Vec::new();
    }
    let on = w["enabled"] == true;
    let mut out = Vec::new();
    if on && w["scanning"] == true {
        out.push(muted(tr("Buscando…", "Scanning…"), 12.0).valign(Align::Center));
    } else if on {
        out.push(icon_button(ICON_REFRESH, run(&["wifi", "scan"]), "settings_wifi_scan".into(), tr("Buscar redes", "Scan")));
    }
    out.push(run_switch(on, run(&["wifi", if on { "off" } else { "on" }]), "settings_wifi_radio".into()));
    out
}

pub fn saved_control(st: &State, _: &Settings) -> Element<Msg> {
    let w = st.topic("wifi");
    let in_range: Vec<&str> = w["networks"]
        .as_array()
        .map(|a| a.iter().filter_map(|n| n["uuid"].as_str()).collect())
        .unwrap_or_default();
    let saved: Vec<&Value> = w["saved"]
        .as_array()
        .map(|a| a.iter().filter(|c| !in_range.contains(&c["uuid"].as_str().unwrap_or(""))).collect())
        .unwrap_or_default();
    if saved.is_empty() {
        return empty(tr("Ninguna", "None"));
    }
    list(
        saved
            .iter()
            .map(|c| {
                let name = c["name"].as_str().unwrap_or("");
                let uuid = c["uuid"].as_str().unwrap_or("");
                item(
                    vec![
                        self::name(name).valign(Align::Center).expand(true),
                        button(tr("Olvidar", "Forget"), run(&["wifi", "forget", uuid]), format!("settings_saved_forget_{uuid}"), false).on_release(),
                    ],
                    format!("settings_saved_{uuid}"),
                    false,
                )
            })
            .collect(),
    )
}

/// Bars of the last 60 s (download up, upload down) with the numbers.
pub fn speed_control(st: &State, _: &Settings) -> Element<Msg> {
    let n = st.topic("netspeed");
    if n.is_null() {
        return empty(tr("Midiendo…", "Measuring…"));
    }
    let hist = |k: &str| -> Vec<f64> { n[k].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default() };
    let (rx, tx) = (hist("hist_rx"), hist("hist_tx"));
    const H: f32 = 44.0;
    // With the notch they are as wide as the card.
    let wide = if look::on() { ((super::settings::row_width(st) - 59.0 * 3.0) / 60.0).max(2.0) } else { 6.0 };
    // Each direction on its own scale (upload is usually tiny next to download).
    let bars = |vals: &[f64], color: Color, up: bool| {
        let max = vals.iter().copied().fold(1024.0, f64::max);
        let mut cells: Vec<Element<Msg>> = Vec::with_capacity(60);
        for _ in vals.len()..60 {
            cells.push(ui::spacer().with(|s| s.width = Some(wide)));
        }
        for v in vals {
            let h = ((v / max) as f32 * H).clamp(1.0, H);
            cells.push(ui::row(vec![]).valign(if up { Align::End } else { Align::Start }).with(|s| {
                s.width = Some(wide);
                s.height = Some(h);
                s.radius = Radius::all(2.0);
                s.background = Some(color);
            }));
        }
        ui::row(cells).spacing(3.0).with(|s| s.height = Some(H))
    };
    let stat = |icon: &str, text: &str, color: Color| {
        ui::row(vec![glyph(icon, 14.0).with(|s| s.color = Some(color)), bold(text, 13.0)]).spacing(6.0)
    };
    ui::column(vec![
        ui::row(vec![
            stat(ICON_DOWN, n["rx"].as_str().unwrap_or(""), t::accent_ink()),
            stat(ICON_UP, n["tx"].as_str().unwrap_or(""), t::readable_text(t::magenta())),
            ui::spacer(),
            muted(n["iface"].as_str().unwrap_or(""), 12.0).valign(Align::Center),
        ])
        .spacing(18.0),
        ui::column(vec![bars(&rx, t::accent(), true), bars(&tx, t::readable_text(t::magenta()), false)]).spacing(2.0),
    ])
    .spacing(10.0)
}

pub fn vpn_control(st: &State, _: &Settings) -> Element<Msg> {
    let v = st.topic("vpn");
    let conns = v["connections"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut rows = Vec::new();
    if let Some(e) = v["error"].as_str() {
        rows.push(error_line(e));
    }
    if conns.is_empty() {
        rows.push(empty(tr("No hay VPNs en NetworkManager", "No NetworkManager VPNs")));
    }
    let busy = v["busy"].as_str();
    for c in conns {
        let name = c["name"].as_str().unwrap_or("");
        let uuid = c["uuid"].as_str().unwrap_or("");
        let active = c["active"].as_bool().unwrap_or(false);
        let mut row = vec![
            glyph(ic::VPN, 16.0).valign(Align::Center),
            self::name(name).valign(Align::Center).expand(true),
        ];
        if busy == Some(uuid) {
            row.push(wait(active));
        } else if active {
            row.push(button(tr("Desconectar", "Disconnect"), run(&["vpn", "down", uuid]), format!("settings_vpn_down_{uuid}"), false));
        } else {
            row.push(button(tr("Conectar", "Connect"), run(&["vpn", "up", uuid]), format!("settings_vpn_up_{uuid}"), !look::on()));
        }
        rows.push(item(row, format!("settings_vpn_{uuid}"), active));
    }
    list(rows)
}

// ---------------------------------------------------------------- Bluetooth

/// Glyph for BlueZ's `Icon` property.
fn bt_device_icon(icon: &str, connected: bool) -> &'static str {
    match icon {
        i if i.starts_with("audio-head") => ICON_HEADPHONES,
        i if i.starts_with("audio") => ICON_SPEAKER,
        "input-mouse" | "input-tablet" => ICON_MOUSE,
        "input-keyboard" => ICON_KEYBOARD,
        "input-gaming" => ICON_GAMEPAD,
        "phone" => ICON_PHONE,
        "computer" => ICON_LAPTOP,
        _ if connected => ICON_BT_ON,
        _ => ICON_BT,
    }
}

fn battery_glyph(percent: i64) -> &'static str {
    if percent < 5 {
        return ICON_BATTERY_EMPTY;
    }
    BATTERY_LEVELS[((percent.clamp(0, 100) + 5) / 10 - 1).clamp(0, 9) as usize]
}

/// BlueZ has none: there isn't one, or it is not running.
fn no_adapter() -> &'static str {
    if machine::has(Thing::BluetoothRadio) { tr("Falta BlueZ", "BlueZ is missing") } else { tr("No hay un adaptador Bluetooth", "No Bluetooth adapter") }
}

/// The bluetooth topic when there is a powered adapter, else the row to show.
fn bt_ready(st: &State) -> Result<&Value, Element<Msg>> {
    let b = st.topic("bluetooth");
    if b.is_null() {
        Err(empty(tr("Cargando…", "Loading…")))
    } else if !b["available"].as_bool().unwrap_or(false) {
        Err(empty(no_adapter()))
    } else if !b["powered"].as_bool().unwrap_or(false) {
        Err(empty(tr("Bluetooth apagado", "Bluetooth is off")))
    } else {
        Ok(b)
    }
}

/// Adapter on/off.
pub fn bt_adapter_control(st: &State, _: &Settings) -> Element<Msg> {
    let b = st.topic("bluetooth");
    let end = |e: Element<Msg>| e.halign(Align::End).valign(Align::Center);
    if b.is_null() {
        return end(muted(tr("Cargando…", "Loading…"), 12.0));
    }
    if !b["available"].as_bool().unwrap_or(false) {
        return end(muted(no_adapter(), 12.0));
    }
    let powered = b["powered"].as_bool().unwrap_or(false);
    end(run_switch(powered, run(&["bluetooth", if powered { "off" } else { "on" }]), "settings_bt_power".into()))
}

/// Which list a device goes to (`class` from the service; older data only
/// had `paired`).
fn bt_class(d: &Value) -> &str {
    d["class"].as_str().unwrap_or(if d["paired"].as_bool().unwrap_or(false) { "paired" } else { "available" })
}

/// One device row: icon, name, status / battery and its buttons.
fn bt_device(d: &Value, busy: Option<&str>) -> Element<Msg> {
    let addr = d["address"].as_str().unwrap_or("");
    let name = d["name"].as_str().unwrap_or(addr);
    let class = bt_class(d);
    let paired = class == "paired";
    let connected = d["connected"].as_bool().unwrap_or(false);
    let mut row = vec![
        glyph(bt_device_icon(d["icon"].as_str().unwrap_or(""), connected), 16.0).valign(Align::Center),
        self::name(name).valign(Align::Center).expand(true),
    ];
    if let Some(p) = d["battery"].as_i64() {
        let ink = |c: Color| ink(connected, c);
        row.push(
            ui::row(vec![
                glyph(battery_glyph(p), 12.0).valign(Align::Center).with(|s| {
                    s.color = ink(if p < 20 { t::readable_text(t::red()) } else { t::muted() })
                }),
                label(format!("{p}%"), 11.0).valign(Align::Center).with(|s| s.color = ink(t::muted())),
            ])
            .spacing(3.0),
        );
    }
    let forget = || button(tr("Olvidar", "Forget"), run(&["bluetooth", "forget", addr]), format!("settings_bt_forget_{addr}"), false).on_release();
    if busy == Some(addr) {
        row.push(wait(connected));
    } else if paired {
        row.push(forget());
        if connected {
            row.push(button(tr("Desconectar", "Disconnect"), run(&["bluetooth", "disconnect", addr]), format!("settings_bt_down_{addr}"), false));
        } else {
            row.push(button(tr("Conectar", "Connect"), run(&["bluetooth", "connect", addr]), format!("settings_bt_up_{addr}"), !look::on()));
        }
    } else {
        // BlueZ remembers it: it can be forgotten too.
        if class == "known" {
            row.push(forget());
        }
        row.push(button(tr("Emparejar", "Pair"), run(&["bluetooth", "pair", addr]), format!("settings_bt_pair_{addr}"), !look::on()));
    }
    item(row, format!("settings_bt_{addr}"), connected)
}

/// Paired devices, or the rest (known ones first, then the ones the scan found).
fn bt_devices(b: &Value, paired: bool) -> Vec<&Value> {
    let mut v: Vec<&Value> = b["devices"]
        .as_array()
        .map(|a| a.iter().filter(|d| (bt_class(d) == "paired") == paired).collect())
        .unwrap_or_default();
    v.sort_by_key(|d| bt_class(d) != "known");
    v
}

/// The sentence for an error code of the service (raw BlueZ text is only in the log).
pub fn bt_error_text(code: &str) -> &'static str {
    match code {
        "key_missing" => tr(
            "Este dispositivo ya no está emparejado. Olvídalo y vuelve a emparejarlo.",
            "This device isn't paired anymore. Forget it and pair it again.",
        ),
        "auth_failed" => tr(
            "No se pudo emparejar: el código no coincidió o el dispositivo lo rechazó.",
            "Pairing failed: the code didn't match or the device rejected it.",
        ),
        "auth_canceled" => tr("Se canceló el emparejamiento.", "Pairing was canceled."),
        "timeout" => tr("El dispositivo no respondió a tiempo.", "The device didn't answer in time."),
        "attempt_failed" => tr(
            "No se pudo conectar. Revisa que esté encendido y cerca.",
            "Couldn't connect. Make sure it's on and nearby.",
        ),
        "page_timeout" => tr(
            "El dispositivo no respondió. Revisa que esté encendido y cerca.",
            "The device didn't respond. Make sure it's on and nearby.",
        ),
        "refused" => tr(
            "El dispositivo rechazó la conexión o no tiene un perfil compatible.",
            "The device refused the connection or has no supported profile.",
        ),
        "in_progress" => tr(
            "Ya hay algo en curso con este dispositivo. Espera un momento.",
            "Something is already in progress with this device. Give it a moment.",
        ),
        "already_connected" => tr("Ya está conectado.", "It's already connected."),
        "already_paired" => tr(
            "Ya está emparejado. Si no conecta, olvídalo y vuelve a emparejarlo.",
            "It's already paired. If it won't connect, forget it and pair it again.",
        ),
        "not_ready" => tr("El Bluetooth no está listo. Revisa que esté encendido.", "Bluetooth isn't ready. Make sure it's on."),
        _ => tr("No se pudo completar. Los detalles están en el log.", "That didn't work. The details are in the log."),
    }
}

/// The error line, with Pair for a device that lost its pairing.
fn bt_error_row(e: &Value, busy: Option<&str>) -> Option<Element<Msg>> {
    let code = e["code"].as_str()?;
    let text = bt_error_text(code);
    let text = match e["name"].as_str() {
        Some(n) if !n.is_empty() => format!("{n}: {text}"),
        _ => text.to_string(),
    };
    let mut row = vec![error_line(&text).valign(Align::Center).expand(true)];
    if let (Some(addr), "key_missing") = (e["address"].as_str(), code) {
        if busy != Some(addr) {
            row.push(button(tr("Emparejar", "Pair"), run(&["bluetooth", "pair", addr]), format!("settings_bt_err_pair_{addr}"), true));
        }
    }
    Some(ui::row(row).spacing(8.0).with(|s| s.padding = Edges::vh(2.0, 10.0)))
}

/// Paired devices: connect, disconnect, forget, battery.
pub fn bt_paired_control(st: &State, _: &Settings) -> Element<Msg> {
    let b = match bt_ready(st) {
        Ok(b) => b,
        Err(row) => return row,
    };
    let busy = b["busy"].as_str();
    let mut rows = Vec::new();
    rows.extend(bt_error_row(&b["error"], busy));
    let devs = bt_devices(b, true);
    if devs.is_empty() {
        rows.push(empty(tr("Sin dispositivos emparejados", "No paired devices")));
    }
    rows.extend(devs.into_iter().take(14).map(|d| bt_device(d, busy)));
    list(rows)
}

/// Devices that aren't paired: the ones BlueZ remembers (even before a
/// scan) and the ones the scan finds.
pub fn bt_available_control(st: &State, _: &Settings) -> Element<Msg> {
    let b = match bt_ready(st) {
        Ok(b) => b,
        Err(row) => return row,
    };
    let busy = b["busy"].as_str();
    let devs = bt_devices(b, false);
    if devs.is_empty() {
        return empty(if b["discovering"] == true { tr("Buscando…", "Scanning…") } else { tr("Ninguno", "None") });
    }
    list(devs.into_iter().take(14).map(|d| bt_device(d, busy)).collect())
}

/// On the line of the title: look for devices, or stop.
pub fn bt_scan_corner(st: &State) -> Vec<Element<Msg>> {
    let Ok(b) = bt_ready(st) else { return Vec::new() };
    vec![if b["busy"] == "scan" {
        muted(tr("Un momento…", "One moment…"), 12.0).valign(Align::Center)
    } else if b["discovering"] == true {
        button(tr("Detener", "Stop"), run(&["bluetooth", "scan-stop"]), "settings_bt_scan".into(), false)
    } else {
        icon_button(ICON_REFRESH, run(&["bluetooth", "scan"]), "settings_bt_scan".into(), tr("Buscar", "Scan"))
    }]
}

// ---------------------------------------------------------------- Sonido

/// One of a list of devices, and what picks it.
pub(super) struct Pick {
    pub icon: &'static str,
    pub text: String,
    /// It was chosen and is not plugged in.
    pub away: bool,
    pub key: String,
    pub msg: Msg,
}

/// Two plugs apart.
const AWAY: (&str, &str) = ("\u{f06a5}", "\u{eb56}");

/// A list to pick one from, `at` the one in use.
pub(super) fn picks(st: &State, id: &str, all: &[Pick], at: Option<usize>) -> Element<Msg> {
    let face = |d: &Pick| {
        let text = ui::text_with(d.text.as_str(), Ellipsize::End, false, None).with(|s| {
            s.font_size = Some(13.0);
            s.font_weight = look::on().then_some(FontWeight::Bold);
        });
        let mut parts = vec![glyph(d.icon, 16.0).valign(Align::Center), text.halign(Align::Start).valign(Align::Center).expand(true)];
        if d.away {
            let icon = if look::on() { AWAY.1 } else { AWAY.0 };
            parts.push(glyph(icon, 16.0).valign(Align::Center).tooltip(tr("Sin conectar", "Not connected")));
        }
        parts
    };
    let check = || glyph(ICON_CHECK, 16.0).valign(Align::Center).with(|s| s.color = Some(t::accent_ink()));
    // The box of the one in use slides to the next, over the rows.
    let mark = k::mark(&format!("{}/{id}", super::settings::WINDOW), at);
    let still = at.is_none_or(|i| mark == i as f32);
    let row = |(i, d): (usize, &Pick)| {
        let on = at == Some(i);
        let mut parts = face(d);
        if on && still && !look::on() {
            parts.push(check());
        }
        let r = item(parts, d.key.clone(), on && still);
        if on {
            r
        } else {
            r.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(d.msg.clone())
        }
    };
    let sliding = (!still).then(|| {
        let w = super::settings::row_width(st);
        let h = ui::measure(item_box(face(&all[0]), false), w).1;
        let y = mark * (h + ITEM_GAP);
        if look::on() {
            let lit = list(all.iter().map(|d| item_box(face(d), false)).collect());
            return look::passing(y, (w, h), all.len() as f32 * (h + ITEM_GAP) - ITEM_GAP, lit);
        }
        item_box(vec![ui::spacer(), check()], true).untouched().valign(Align::Start).with(|s| (s.height, s.margin.top) = (Some(h), y))
    });
    let own = list(all.iter().enumerate().map(row).collect());
    ui::overlay(std::iter::once(own).chain(sliding).collect())
}

fn device_list(st: &State, kind: &str) -> Element<Msg> {
    let a = st.topic("audio_devices");
    if a.is_null() {
        return empty(tr("Cargando…", "Loading…"));
    }
    if !a["available"].as_bool().unwrap_or(false) {
        // The lists are its; the volume goes without it.
        return empty(if machine::lacks(Thing::Pactl) { tr("Falta pactl", "pactl is missing") } else { tr("No hay servidor de audio", "No sound server") });
    }
    let (list_key, default_key, cmd) = match kind {
        "output" => ("sinks", "default_sink", "output"),
        _ => ("sources", "default_source", "input"),
    };
    let default = a[default_key].as_str().unwrap_or("");
    let devs = a[list_key].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let all: Vec<_> = devs
        .iter()
        .map(|d| {
            let name = d["name"].as_str().unwrap_or("");
            Pick {
                icon: match (kind, d["bluetooth"].as_bool().unwrap_or(false)) {
                    ("output", true) => ICON_HEADPHONES,
                    ("output", false) => ICON_SPEAKER,
                    _ => ICON_MIC,
                },
                text: d["description"].as_str().or(d["name"].as_str()).unwrap_or("").to_owned(),
                away: false,
                key: format!("settings_{cmd}_{name}"),
                msg: run(&["sound", cmd, name]),
            }
        })
        .collect();
    let mut rows = Vec::new();
    if !all.is_empty() {
        rows.push(picks(st, list_key, &all, devs.iter().position(|d| d["name"] == default)));
    }
    if rows.is_empty() {
        rows.push(empty(tr("Sin dispositivos", "No devices")));
    }
    // Volume of the selected device: 320 px, or what the card leaves next
    // to the mute button and the percentage.
    let slider = (super::settings::row_width(st) - 4.0 - 32.0 - 8.0 - 10.0 - 38.0).min(320.0);
    let slider = if look::on() { look::slider_in(super::settings::row_width(st) - 4.0 - 32.0 - 8.0) } else { slider };
    if kind == "output" {
        let v = st.topic("volume");
        if let Some(level) = v["level"].as_f64() {
            let muted_now = v["muted"].as_bool().unwrap_or(false);
            rows.push(
                ui::row(vec![
                    icon_button(if muted_now { ICON_MUTE } else { ICON_VOLUME }, run(&["volume", "mute-toggle"]), "settings_out_mute".into(), tr("Silenciar", "Mute")),
                    percent_slider(
                        "settings_out_volume".into(),
                        level,
                        100.0,
                        vec!["volume".into(), "set".into()],
                        muted_now.then(|| vec!["volume".into(), "unmute".into()]),
                        slider,
                    ),
                ])
                .spacing(8.0)
                .with(|s| s.padding = Edges::trbl(6.0, 0.0, 0.0, 4.0)),
            );
        }
    } else if let Some(d) = devs.iter().find(|d| d["name"] == default) {
        let muted_now = d["muted"].as_bool().unwrap_or(false);
        rows.push(
            ui::row(vec![
                icon_button(if muted_now { ICON_MIC_OFF } else { ICON_MIC }, run(&["sound", "input-mute"]), "settings_in_mute".into(), tr("Silenciar", "Mute")),
                percent_slider(
                    "settings_in_volume".into(),
                    d["volume"].as_f64().unwrap_or(0.0),
                    100.0,
                    vec!["sound".into(), "input-volume".into()],
                    muted_now.then(|| vec!["volume".into(), "mic-unmute".into()]),
                    slider,
                ),
            ])
            .spacing(8.0)
            .with(|s| s.padding = Edges::trbl(6.0, 0.0, 0.0, 4.0)),
        );
    }
    list(rows)
}

pub fn sound_output_control(st: &State, _: &Settings) -> Element<Msg> {
    device_list(st, "output")
}

pub fn sound_input_control(st: &State, _: &Settings) -> Element<Msg> {
    device_list(st, "input")
}

pub fn sound_apps_control(st: &State, _: &Settings) -> Element<Msg> {
    let apps = st.topic("audio_devices")["apps"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if apps.is_empty() {
        return empty(tr("Ninguna app está sonando", "No app is playing sound"));
    }
    list(
        apps.iter()
            .map(|a| {
                let idx = a["index"].as_u64().unwrap_or(0).to_string();
                let muted_now = a["muted"].as_bool().unwrap_or(false);
                let mut text = vec![name(a["app"].as_str().unwrap_or("?"))];
                if let Some(m) = a["media"].as_str().filter(|m| !m.is_empty() && *m != a["app"]) {
                    text.push(muted(m, 11.0));
                }
                item(
                    vec![
                        icon_button(
                            if muted_now { ICON_MUTE } else { ICON_VOLUME },
                            run(&["sound", "app-mute", &idx]),
                            format!("settings_app_mute_{idx}"),
                            tr("Silenciar", "Mute"),
                        ),
                        ui::column(text).spacing(1.0).valign(Align::Center).expand(true),
                        percent_slider(
                            format!("settings_app_volume_{idx}"),
                            a["volume"].as_f64().unwrap_or(0.0),
                            100.0,
                            vec!["sound".into(), "app-volume".into(), idx.clone()],
                            muted_now.then(|| vec!["sound".into(), "app-unmute".into(), idx.clone()]),
                            180.0,
                        ),
                    ],
                    format!("settings_app_{idx}"),
                    false,
                )
            })
            .collect(),
    )
}

// ---------------------------------------------------------------- modal dialogs

/// The display countdown wins, then a Bluetooth pairing question, then the
/// Wi-Fi password, and then the apps to pick from.
pub fn modal_open(st: &State) -> bool {
    !st.topic("outputs")["pending"].is_null() || bt_request(st).is_some() || st.topic("wifi")["need_password"].is_string() || super::settings_rules::picking()
}

/// "123456" → "123 456" (easier to compare); anything else as is.
fn spaced_code(code: &str) -> String {
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_string()
    }
}

/// The agent's question: compare, allow, type or show a code.
fn bt_dialog(id: u64, r: &Value) -> Element<Msg> {
    let draft = bt_code_draft(id);
    let name = r["name"].as_str().filter(|n| !n.is_empty()).or(r["address"].as_str()).unwrap_or("?");
    let code = r["code"].as_str().unwrap_or("");
    let id = id.to_string();
    let yes = |text: &str| button(text, run(&["bluetooth", "agent", "accept", &id]), "settings_modal_bt_accept".into(), true);
    let no = |text: &str| button(text, run(&["bluetooth", "agent", "reject", &id]), "settings_modal_bt_reject".into(), false);
    let code_box = |c: &str| {
        let digits = ui::text(spaced_code(c)).halign(Align::Center).expand(true).with(|s| {
            s.font_size = Some(34.0);
            s.font_weight = Some(FontWeight::Bold);
        });
        ui::row(vec![digits])
            .with(|s| {
                s.padding = Edges::vh(10.0, 0.0);
                s.radius = Radius::all(12.0);
                s.background = Some(t::fg().transparentize(0.94));
            })
            .key("settings_modal_bt_code")
    };
    let field = |placeholder: &str| {
        let value = draft.clone();
        super::settings::placeheld(
            ui::input(BT_CODE, value, placeholder, |v| Msg::Input(BT_CODE, v), Some(Msg::Submit(BT_CODE)))
                .style(super::settings::field_style(t::bg()))
                .with(|s| s.padding = Edges::vh(8.0, 12.0))
                .expand(true),
        )
    };
    let submit = || button(tr("Emparejar", "Pair"), Msg::Submit(BT_CODE), "settings_modal_bt_accept".into(), true);
    let cancel = tr("Cancelar", "Cancel");
    let (title, text, middle, buttons): (&str, String, Option<Element<Msg>>, Vec<Element<Msg>>) = match r["kind"].as_str().unwrap_or("") {
        "confirm" => (
            tr("Emparejar dispositivo", "Pair device"),
            with(tr("Revisa que {} muestre el mismo código.", "Check that {} shows the same code."), &name),
            Some(code_box(code)),
            vec![no(cancel), yes(tr("Confirmar", "Confirm"))],
        ),
        "authorize" => (
            tr("¿Emparejar dispositivo?", "Pair device?"),
            with(tr("{} quiere emparejarse con esta computadora.", "{} wants to pair with this computer."), &name),
            None,
            vec![no(cancel), yes(tr("Emparejar", "Pair"))],
        ),
        "service" => {
            let service = r["service"].as_str().unwrap_or("?");
            (
                tr("¿Permitir la conexión?", "Allow the connection?"),
                with(&with(tr("{} quiere usar {}.", "{} wants to use {}."), &name), &service),
                None,
                vec![no(tr("Rechazar", "Deny")), yes(tr("Permitir", "Allow"))],
            )
        }
        "passkey" => (
            tr("Código de emparejamiento", "Pairing code"),
            with(tr("Escribe el código de 6 dígitos que muestra {}.", "Type the 6-digit code shown on {}."), &name),
            Some(field(tr("Código", "Code"))),
            vec![no(cancel), submit()],
        ),
        "pin" => (
            tr("PIN de emparejamiento", "Pairing PIN"),
            with(tr("Escribe el PIN de {} (suele ser 0000 o 1234).", "Type the PIN for {} (often 0000 or 1234)."), &name),
            Some(field("PIN")),
            vec![no(cancel), submit()],
        ),
        kind @ ("show_passkey" | "show_pin") => {
            let typed = r["entered"].as_u64().filter(|n| *n > 0 && kind == "show_passkey");
            let mut text = with(tr("Escríbelo en {} y pulsa Enter.", "Type it on {} and press Enter."), &name);
            if let Some(n) = typed {
                text.push_str(&with(tr(" Van {} de 6.", " {} of 6 typed."), &n));
            }
            (tr("Escribe este código", "Type this code"), text, Some(code_box(code)), vec![no(cancel)])
        }
        _ => (tr("Emparejar dispositivo", "Pair device"), name.to_string(), None, vec![no(cancel)]),
    };
    let text = ui::text_with(text, Ellipsize::None, true, None).halign(Align::Start).with(|s| {
        s.font_size = Some(13.0);
        s.color = Some(t::fg().transparentize(0.25));
    });
    let mut children = vec![bold(title, 16.0), text];
    children.extend(middle);
    let mut row = vec![ui::spacer()];
    row.extend(buttons);
    children.push(ui::row(row).spacing(8.0));
    dialog(children)
}

fn dialog(children: Vec<Element<Msg>>) -> Element<Msg> {
    asked(children, Msg::Many(vec![]), |_| {})
}

/// `dialog` with what a click out of it does, and its own size.
pub(super) fn asked(children: Vec<Element<Msg>>, out: Msg, size: impl FnOnce(&mut Style)) -> Element<Msg> {
    let card = if look::on() {
        look::dialog(children)
    } else {
        ui::column(children).spacing(14.0).style(t::floating_widget(true, 20.0)).with(|s| {
            s.width = Some(380.0);
            s.radius = Radius::all(18.0);
            s.shadows.push(t::inset_border_pub(t::fg().transparentize(0.88)));
        })
    };
    let card = card.halign(Align::Center).valign(Align::Center).key("settings_modal_card").with(size);
    // The dim layer eats clicks so nothing behind it reacts.
    ui::overlay(vec![
        ui::spacer()
            .with(|s| {
                // Light glass goes to a brown gray with as much.
                let much = if look::on() && t::is_glass() && t::is_light() { 64 } else { 110 };
                s.background = Some(Color::rgba(0, 0, 0, much));
                s.radius = Radius::all(if look::on() { super::notch::kit::RADIUS_OUT } else { 22.0 });
            })
            .on_click(out)
            .key("settings_modal_dim"),
        card,
    ])
}

pub fn modal(st: &State) -> Option<Element<Msg>> {
    if let Some(p) = st.topic("outputs")["pending"].as_object() {
        let secs = p.get("seconds").and_then(Value::as_u64).unwrap_or(0);
        // Going back failed: the change is still on and it is tried again.
        let failed = p.get("failed").and_then(Value::as_bool).unwrap_or(false);
        return Some(dialog(vec![
            bold(tr("¿Conservar esta configuración?", "Keep this display configuration?"), 16.0),
            muted(
                with(if failed { tr("No se pudo revertir, se reintenta en {} s", "Couldn't revert. Trying again in {} s") } else { tr("Se revierte en {} s", "Reverting in {} s") }, &secs),
                13.0,
            ),
            ui::row(vec![
                ui::spacer(),
                button(tr("Revertir", "Revert"), run(&["outputs", "revert"]), "settings_modal_revert".into(), false),
                button(tr("Conservar", "Keep"), run(&["outputs", "confirm"]), "settings_modal_keep".into(), true),
            ])
            .spacing(8.0),
        ]));
    }
    match bt_request(st) {
        Some((id, r)) => return Some(bt_dialog(id, r)),
        // Question gone (answered, cancelled, timed out): drop what was typed.
        None => ui_state(|u| wipe(&mut u.bt_code)),
    }
    let Some(ssid) = st.topic("wifi")["need_password"].as_str() else {
        // Prompt gone (cancelled, closed, timed out): drop what was typed.
        ui_state(|u| wipe(&mut u.password));
        return super::settings_rules::picker(st);
    };
    let show = st.ui(EYE) != 0;
    let value = ui_state(|u| u.password.clone());
    let field = super::settings::placeheld(
        ui::input(PASSWORD, value, tr("Contraseña", "Password"), |v| Msg::Input(PASSWORD, v), Some(Msg::Submit(PASSWORD)))
            .masked(!show)
            .style(super::settings::field_style(t::bg()))
            .with(|s| s.padding = Edges::vh(8.0, 12.0))
            .expand(true),
    );
    Some(dialog(vec![
        bold(tr("Contraseña de la red", "Network password"), 16.0),
        muted(ssid, 13.0),
        ui::row(vec![
            field,
            icon_button(
                if show { ICON_EYE_OFF } else { ICON_EYE },
                Msg::SetUi(EYE, i64::from(!show)),
                "settings_modal_eye".into(),
                if show { tr("Ocultar", "Hide") } else { tr("Mostrar", "Show") },
            ),
        ])
        .spacing(6.0),
        ui::row(vec![
            ui::spacer(),
            button(tr("Cancelar", "Cancel"), run(&["wifi", "cancel"]), "settings_modal_cancel".into(), false),
            button(tr("Conectar", "Connect"), Msg::Submit(PASSWORD), "settings_modal_connect".into(), true),
        ])
        .spacing(8.0),
    ]))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn out(name: &str, x: i32, y: i32, w: i32, h: i32) -> Out {
        Out { name: name.into(), primary: false, rect: Rect { x, y, w, h } }
    }

    /// On its way the box of the device in use fits the rows: nothing moves.
    #[test]
    fn the_device_in_use_slides_over_rows_that_stay() {
        use crate::ui::tween;
        let window = super::super::settings::WINDOW;
        for notch in ["off", "on"] {
            let mut s = Settings::builtin();
            s.set("notch.enabled", Val::Str(notch.into())).unwrap();
            cfg::install(s);
            let mut app = super::super::ShellApp::new();
            let st = &mut app.st;
            let sink = |n: &str| serde_json::json!({"name": n, "description": n});
            st.topics.insert("audio_devices", serde_json::json!({"available": true, "default_sink": "a", "sinks": [sink("a"), sink("b"), sink("c")]}));
            let tall = |st: &State| ui::measure(device_list(st, "output"), 600.0).1;
            tween::forget(window);
            let still = tall(st);
            st.topics.get_mut("audio_devices").unwrap()["default_sink"] = "c".into();
            assert_eq!(tall(st), still, "{notch}");
            assert!(tween::moving(window), "{notch}");
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn canvas_maps_both_ways() {
        let outs = vec![out("a", 0, 0, 2560, 1600), out("b", 2560, 0, 1920, 1080)];
        let m = CanvasMap::new(&outs).unwrap();
        let (cx, cy) = m.to_canvas(2560.0, 0.0);
        let (sx, sy) = m.to_screen(cx / CANVAS_W, cy / CANVAS_H);
        assert!((sx - 2560.0).abs() < 1.0 && sy.abs() < 1.0, "{sx},{sy}");
        // Everything fits inside the canvas.
        let (ex, ey) = m.to_canvas(4480.0, 1600.0);
        assert!(ex <= CANVAS_W && ey <= CANVAS_H);
    }

    #[test]
    fn drop_snaps_and_builds_the_command() {
        let outs = vec![out("eDP-1", 0, 0, 1600, 1000), out("HDMI-1", 1600, 0, 1920, 1080)];
        // HDMI dropped left of the laptop panel.
        let args = arrange_after_drop(&outs, "HDMI-1", (-2000.0, 50.0)).unwrap();
        assert_eq!(args, ["outputs", "arrange", "eDP-1=1920,0", "HDMI-1=0,0"]);
        // Dropped where it already was: nothing to do.
        assert!(arrange_after_drop(&outs, "HDMI-1", (1610.0, 5.0)).is_none());
        assert!(arrange_after_drop(&outs, "nope", (0.0, 0.0)).is_none());
    }

    #[test]
    fn texts() {
        crate::i18n::install(false);
        assert_eq!(minutes_text(0), "Nunca");
        assert_eq!(minutes_text(5), "5 min");
        assert_eq!(minutes_text(90), "1 h 30 min");
        assert_eq!(minutes_text(120), "2 h");
        assert_eq!(hhmm(1230), "20:30");
        assert_eq!(fmt_rate(239.96), "239.96 Hz");
        assert_eq!(fmt_rate(60.0), "60 Hz");
        assert_eq!(fmt_scale(1.25), "1.25×");
        assert_eq!(fmt_scale(2.0), "2×");
        assert_eq!(fmt_scale(1.6), "1.6×");
        assert_eq!(wifi_icon(0), WIFI_LEVELS[0]);
        assert_eq!(wifi_icon(100), WIFI_LEVELS[4]);
        assert_eq!(wifi_icon(55), WIFI_LEVELS[2]);
        assert_eq!(battery_glyph(100), BATTERY_LEVELS[9]);
        assert_eq!(battery_glyph(80), BATTERY_LEVELS[7]);
        assert_eq!(battery_glyph(5), BATTERY_LEVELS[0]);
        assert_eq!(battery_glyph(4), ICON_BATTERY_EMPTY);
        assert_eq!(battery_glyph(250), BATTERY_LEVELS[9]);
        assert_eq!(bt_device_icon("audio-headset", false), ICON_HEADPHONES);
        assert_eq!(bt_device_icon("audio-headphones", false), ICON_HEADPHONES);
        assert_eq!(bt_device_icon("audio-card", false), ICON_SPEAKER);
        assert_eq!(bt_device_icon("input-mouse", true), ICON_MOUSE);
        assert_eq!(bt_device_icon("", true), ICON_BT_ON);
        assert_eq!(bt_device_icon("", false), ICON_BT);
    }

    /// Keys of every element in the tree, in order.
    pub(in crate::views) fn keys(el: &Element<Msg>) -> Vec<String> {
        fn walk(el: &Element<Msg>, out: &mut Vec<String>) {
            if let Some(k) = &el.key {
                out.push(k.to_string());
            }
            match &el.kind {
                crate::ui::Kind::Box { children, .. } | crate::ui::Kind::Overlay { children } => {
                    children.iter().for_each(|c| walk(c, out))
                }
                crate::ui::Kind::Scroll { child, .. } => walk(child, out),
                crate::ui::Kind::Input { key, .. } => out.push(format!("input:{key}")),
                _ => {}
            }
        }
        let mut out = Vec::new();
        walk(el, &mut out);
        out
    }

    #[test]
    fn sink_outputs_have_no_scale_to_choose() {
        use serde_json::json;
        let o = |name: &str, sink: bool| {
            json!({"name": name, "primary": !sink, "enabled": true, "mode": "2560x1440", "rate": 144.0,
                   "scale": 1.6, "sink": sink, "resolutions": [{"res": "2560x1440", "rates": [144.0]}]})
        };
        let k = keys(&output_card(&o("eDP-1", false), true, false, 2, 602.0));
        assert!(k.iter().any(|k| k.starts_with("settings_scale_eDP-1_")));
        let k = keys(&output_card(&o("HDMI-1-0", true), true, false, 2, 602.0));
        assert!(!k.iter().any(|k| k.starts_with("settings_scale_")), "{k:?}");
        // Resolution, rate and the primary button stay.
        assert!(k.iter().any(|k| k.starts_with("settings_rate_HDMI-1-0")));
        assert!(k.contains(&"settings_make_primary_HDMI-1-0".to_string()));
    }

    #[test]
    fn a_saved_network_in_range_is_listed_once() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        // The connection has another name than its network.
        app.st.topics.insert(
            "wifi",
            json!({"networks": [{"ssid": "Phone", "saved": true, "uuid": "u1"}, {"ssid": "Cafe", "saved": false, "uuid": null}],
                   "saved": [{"name": "My phone", "uuid": "u1"}, {"name": "Hotel", "uuid": "u2"}]}),
        );
        let found = keys(&saved_control(&app.st, &Settings::builtin()));
        let forget: Vec<&String> = found.iter().filter(|k| k.starts_with("settings_saved_forget_")).collect();
        assert_eq!(forget, ["settings_saved_forget_u2"]);
    }

    #[test]
    fn raising_what_is_muted_unmutes_it() {
        use crate::ui::Kind;
        fn moved(e: &Element<Msg>, to: f32) -> Option<Msg> {
            match &e.kind {
                Kind::Slider { on_change: Some(f), .. } => Some(f(to)),
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| moved(c, to)),
                _ => None,
            }
        }
        let run = |to| {
            let cmd = vec!["volume".to_string(), "set".into()];
            let e = percent_slider("k".into(), 40.0, 100.0, cmd, Some(vec!["volume".into(), "unmute".into()]), 100.0);
            moved(&e, to).unwrap()
        };
        assert!(matches!(run(0.6), Msg::Many(m) if matches!(&m[..], [Msg::Run(a), Msg::Run(b)] if a[1] == "unmute" && b[2] == "60")));
        assert!(matches!(run(0.2), Msg::Run(a) if a[2] == "20"));
    }

    #[test]
    fn bluetooth_rows_follow_the_device_state() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let s = Settings::builtin();
        // No topic yet, no adapter, adapter off: no device rows anywhere.
        for v in [None, Some(json!({"available": false})), Some(json!({"available": true, "powered": false, "devices": [{"address": "A", "paired": true}]}))] {
            match v {
                Some(v) => app.st.topics.insert("bluetooth", v),
                None => app.st.topics.remove("bluetooth"),
            };
            for f in [bt_paired_control, bt_available_control] {
                assert!(!keys(&f(&app.st, &s)).iter().any(|k| k.starts_with("settings_bt_")));
            }
        }
        app.st.topics.insert(
            "bluetooth",
            json!({"available": true, "powered": true, "discovering": false, "busy": "B", "error": null, "devices": [
                {"address": "A", "name": "Buds", "paired": true, "connected": true, "battery": 70},
                {"address": "B", "name": "Mouse", "paired": true, "connected": false},
                {"address": "C", "name": "Keys", "paired": true, "connected": false},
                {"address": "D", "name": "Speaker", "paired": false, "connected": false}]}),
        );
        let paired = keys(&bt_paired_control(&app.st, &s));
        for k in ["settings_bt_down_A", "settings_bt_forget_A", "settings_bt_up_C", "settings_bt_forget_C"] {
            assert!(paired.contains(&k.to_string()), "{k} {paired:?}");
        }
        // Busy device: no buttons; unpaired ones are only on the other list.
        assert!(!paired.iter().any(|k| k.ends_with("_B") && k != "settings_bt_B"));
        assert!(!paired.iter().any(|k| k.contains("_D")));
        let available = keys(&bt_available_control(&app.st, &s));
        assert!(available.contains(&"settings_bt_pair_D".to_string()), "{available:?}");
        assert_eq!(bt_scan_corner(&app.st).iter().flat_map(keys).collect::<Vec<_>>(), ["settings_bt_scan"]);
        assert!(!available.iter().any(|k| k.contains("_A") || k.contains("_C")));
        let adapter = keys(&bt_adapter_control(&app.st, &s));
        assert!(adapter.contains(&"settings_bt_power".to_string()));
    }

    #[test]
    fn bluetooth_lists_use_the_class_and_known_devices_come_first() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let s = Settings::builtin();
        // A phone that is known and trusted but not paired, plus a stale
        // "Connected" that must not put it under Paired.
        app.st.topics.insert(
            "bluetooth",
            json!({"available": true, "powered": true, "discovering": false, "busy": null, "error": null, "devices": [
                {"address": "A", "name": "Buds", "paired": true, "class": "paired", "connected": true},
                {"address": "N", "name": "Speaker", "paired": false, "class": "available", "connected": false},
                {"address": "P", "name": "Phone 5 Pro Max", "paired": false, "class": "known", "trusted": true, "connected": true}]}),
        );
        let paired = keys(&bt_paired_control(&app.st, &s));
        assert!(paired.contains(&"settings_bt_A".to_string()));
        assert!(!paired.iter().any(|k| k.ends_with("_P") || k.ends_with("_N")), "{paired:?}");
        let available = keys(&bt_available_control(&app.st, &s));
        let rows: Vec<_> = available.iter().filter(|k| ["settings_bt_P", "settings_bt_N"].contains(&k.as_str())).collect();
        assert_eq!(rows, ["settings_bt_P", "settings_bt_N"], "known first");
        // Known: Pair and Forget. Found by a scan: only Pair.
        for k in ["settings_bt_pair_P", "settings_bt_forget_P", "settings_bt_pair_N"] {
            assert!(available.contains(&k.to_string()), "{k} {available:?}");
        }
        assert!(!available.contains(&"settings_bt_forget_N".to_string()));
        // Shown before any scan: no "press Scan" placeholder.
        assert!(!available.iter().any(|k| k.contains("_A")));
    }

    #[test]
    fn bluetooth_errors_are_sentences_with_pair_for_a_lost_pairing() {
        crate::i18n::install(false);
        use serde_json::json;
        let codes = [
            "key_missing", "auth_failed", "auth_canceled", "timeout", "attempt_failed", "page_timeout", "refused",
            "in_progress", "already_connected", "already_paired", "not_ready", "failed",
        ];
        let mut es: Vec<&str> = codes.iter().map(|c| bt_error_text(c)).collect();
        assert_eq!(es[0], "Este dispositivo ya no está emparejado. Olvídalo y vuelve a emparejarlo.");
        assert_eq!(bt_error_text("something-new"), bt_error_text("failed"));
        es.sort();
        es.dedup();
        assert_eq!(es.len(), codes.len(), "one sentence per code");
        let mut en_settings = Settings::builtin();
        en_settings.set("general.language", Val::Str("en".into())).unwrap();
        crate::settings::install(en_settings);
        assert_eq!(bt_error_text("key_missing"), "This device isn't paired anymore. Forget it and pair it again.");
        assert!(codes.iter().all(|c| !bt_error_text(c).contains("br-") && bt_error_text(c).is_ascii()));
        crate::settings::install(Settings::builtin());

        let row = |e: Value, busy: Option<&str>| bt_error_row(&e, busy).map(|el| keys(&el)).unwrap_or_default();
        let lost = json!({"code": "key_missing", "address": "AA:01", "name": "Phone 5 Pro Max"});
        assert!(row(lost.clone(), None).contains(&"settings_bt_err_pair_AA:01".to_string()));
        // Already pairing it: no second button.
        assert!(!row(lost, Some("AA:01")).iter().any(|k| k.starts_with("settings_bt_err_pair")));
        assert!(!row(json!({"code": "refused", "address": "AA:01"}), None).iter().any(|k| k.starts_with("settings_bt_err_pair")));
        // Old string errors or none: no row.
        assert!(bt_error_row(&json!("Failed: br-connection-key-missing"), None).is_none());
        assert!(bt_error_row(&Value::Null, None).is_none());
    }

    #[test]
    fn a_pairing_question_opens_settings_on_the_bluetooth_page_once() {
        use crate::ui::App;
        use serde_json::json;
        let win = super::super::settings::WINDOW;
        let mut app = super::super::ShellApp::new();
        let v = json!({"available": true, "powered": true, "devices": [],
            "request": {"id": 41, "kind": "confirm", "address": "AA:01", "name": "Phone", "code": "042917"}});
        app.on_topic("bluetooth", &v);
        assert!(app.st.open.contains(win));
        let bt = super::super::settings::SECTIONS.iter().position(|s| s.id == "bluetooth").unwrap() as i64;
        assert_eq!(app.st.ui(super::super::settings::SECTION_KEY), bt);
        // Closed by the user (the question is refused): not reopened for it.
        app.update(Msg::Close(win));
        let _ = app.windows();
        app.on_topic("bluetooth", &v);
        assert!(!app.st.open.contains(win));
        // Without a question nothing opens; a new one opens it again.
        app.on_topic("bluetooth", &json!({"available": true, "request": null}));
        assert!(!app.st.open.contains(win));
        let mut v2 = v.clone();
        v2["request"]["id"] = json!(42);
        app.on_topic("bluetooth", &v2);
        assert!(app.st.open.contains(win));
    }

    #[test]
    fn bluetooth_pairing_dialog_per_question() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let req = |kind: &str, code: &str| json!({"available": true, "powered": true, "devices": [],
            "request": {"id": 7, "kind": kind, "address": "AA:01", "name": "Phone 5 Pro Max", "code": code, "entered": null, "service": "HFP"}});
        app.st.topics.insert("bluetooth", json!({"available": true, "powered": true, "devices": [], "request": null}));
        assert!(!modal_open(&app.st) && modal(&app.st).is_none());
        for (kind, code, input, accept) in [
            ("confirm", "042917", false, true),
            ("authorize", "", false, true),
            ("service", "", false, true),
            ("passkey", "", true, true),
            ("pin", "", true, true),
            ("show_passkey", "123456", false, false),
            ("show_pin", "0000", false, false),
        ] {
            app.st.topics.insert("bluetooth", req(kind, code));
            assert!(modal_open(&app.st), "{kind}");
            let k = keys(&modal(&app.st).unwrap());
            assert!(k.contains(&"settings_modal_bt_reject".to_string()), "{kind} {k:?}");
            assert_eq!(k.contains(&"settings_modal_bt_accept".to_string()), accept, "{kind}");
            assert_eq!(k.contains(&format!("input:{BT_CODE}")), input, "{kind}");
            assert_eq!(k.contains(&"settings_modal_bt_code".to_string()), !code.is_empty(), "{kind}");
        }
        // The display countdown still wins.
        app.st.topics.insert("outputs", json!({"pending": {"seconds": 5}}));
        assert!(keys(&modal(&app.st).unwrap()).contains(&"settings_modal_keep".to_string()));
        assert_eq!(spaced_code("042917"), "042 917");
        assert_eq!(spaced_code("0000"), "0000");
        assert_eq!(parse_passkey(" 042917 "), Some(42917));
        assert_eq!(parse_passkey("12"), Some(12));
        for bad in ["", "1234567", "12a456", "-1"] {
            assert_eq!(parse_passkey(bad), None, "{bad}");
        }
        // A new question opens the panel once; no question, nothing to open.
        assert!(bt_request_is_new(&req("confirm", "1")));
        assert!(!bt_request_is_new(&req("confirm", "1")));
        assert!(!bt_request_is_new(&json!({"request": null})));
    }

    #[test]
    fn layout_saves_only_after_a_new_seq() {
        ui_state(|u| u.save_seq = None);
        let v = |seq: u64| serde_json::json!({"save_seq": seq, "layout": "eDP-1=1x1@60.00*1+0+0"});
        assert_eq!(layout_to_save(&v(3)), None);
        assert_eq!(layout_to_save(&v(3)), None);
        assert_eq!(layout_to_save(&v(4)).as_deref(), Some("eDP-1=1x1@60.00*1+0+0"));
        // With several saved layouts the whole store is saved.
        let store = "eDP-1=1x1@60.00*1+0+0+p|DP-1=1x1@60.00*1+0+0+p;eDP-1=1x1@60.00*1+1+0";
        let w = serde_json::json!({"save_seq": 5, "layout": "eDP-1=1x1@60.00*1+0+0", "store": store});
        assert_eq!(layout_to_save(&w).as_deref(), Some(store));
    }

    #[test]
    fn steps_find_neighbours() {
        let el = steps_control("display.lock", 7, MINUTE_STEPS, minutes_text);
        // Renders without panicking for values between presets and at the ends.
        let _ = el;
        let _ = steps_control("display.lock", 0, MINUTE_STEPS, minutes_text);
        let _ = steps_control("display.lock", 120, MINUTE_STEPS, minutes_text);
        let _ = steps_control("display.lock", 999, MINUTE_STEPS, minutes_text);
    }
}

/// Read-only smoke test against the real session (RandR, nmcli, BlueZ, pactl):
/// `cargo test --lib phase2_live_readonly -- --ignored --nocapture`.
#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn phase2_live_readonly() {
        use x11rb::connection::Connection;
        let (c, screen) = x11rb::connect(None).unwrap();
        let root = c.setup().roots[screen].root;
        let outs = crate::services::outputs::read(&c, root).unwrap();
        for o in &outs {
            println!("output {} enabled={} {}x{}+{}+{} t={} modes={} cur={:?}", o.name, o.enabled, o.w, o.h, o.x, o.y, o.transform, o.modes.len(), o.current());
        }
        crate::services::network::command(&["wifi", "refresh"]).unwrap();
        crate::services::bluetooth::command(&["refresh"]).unwrap();
        crate::services::sound::watch(crate::services::sound::Viewer::Settings, true);
        std::thread::sleep(std::time::Duration::from_secs(6));
        for t in ["wifi", "vpn", "bluetooth", "audio_devices"] {
            let v = crate::bus::last(t).unwrap_or_default();
            println!("{t}: {}", &v[..v.len().min(600)]);
        }
    }
}

/// Offscreen PNGs of these pages with sample data:
/// `scripts/dev/cargo-prueba test --lib render_phase2_pngs -- --ignored` → target/settings-shots/p2-*.png
#[cfg(test)]
pub(super) mod shots {
    use super::super::settings::{set_query, view, SECTIONS, SECTION_KEY};
    use super::*;
    use serde_json::json;

    pub(in crate::views) fn sample(st: &mut State) {
        st.topics.insert(
            "outputs",
            json!({"dpi": 1.6, "layout": "", "pending": null, "error": null, "save_seq": 0, "outputs": [
                {"name": "eDP-1", "primary": true, "enabled": true, "x": 0, "y": 0, "w": 2560, "h": 1600, "mode": "2560x1600", "rate": 240.0, "scale": 1.6, "preferred": "2560x1600",
                 "resolutions": [{"res": "2560x1600", "rates": [240.0, 60.0]}, {"res": "1920x1200", "rates": [240.0, 60.0]}, {"res": "1920x1080", "rates": [60.0]}, {"res": "1680x1050", "rates": [60.0]}, {"res": "1280x800", "rates": [60.0]}]},
                {"name": "HDMI-A-1", "primary": false, "enabled": true, "x": 2560, "y": 200, "w": 1920, "h": 1080, "mode": "1920x1080", "rate": 60.0, "scale": 1.6, "preferred": "1920x1080",
                 "resolutions": [{"res": "1920x1080", "rates": [60.0, 50.0, 30.0]}, {"res": "1280x720", "rates": [60.0]}]}]}),
        );
        st.topics.insert("brightness", json!({"level": 64}));
        st.topics.insert(
            "wifi",
            json!({"available": true, "enabled": true, "device": "wlan0", "scanning": false, "busy": null, "error": null, "need_password": null,
                   "networks": [{"ssid": "Casa", "signal": 89, "secure": true, "active": true, "saved": true, "uuid": "u1"},
                                {"ssid": "Oficina", "signal": 60, "secure": true, "active": false, "saved": true, "uuid": "u2"},
                                {"ssid": "Cafe libre", "signal": 40, "secure": false, "active": false, "saved": false, "uuid": null},
                                {"ssid": "Vecino 5G", "signal": 20, "secure": true, "active": false, "saved": false, "uuid": null}],
                   "saved": [{"name": "Casa", "uuid": "u1", "active": true}, {"name": "Hotel", "uuid": "u3", "active": false}]}),
        );
        st.topics.insert(
            "vpn",
            json!({"busy": null, "error": null, "connections": [{"name": "Trabajo", "uuid": "v1", "type": "vpn", "active": false}, {"name": "wg0", "uuid": "v2", "type": "wireguard", "active": true}]}),
        );
        let hist: Vec<f64> = (0..60).map(|i| ((i * 37) % 23) as f64 * 40_000.0).collect();
        let up: Vec<f64> = (0..60).map(|i| ((i * 11) % 7) as f64 * 9_000.0).collect();
        st.topics.insert("netspeed", json!({"iface": "wlan0", "rx": "820K/s", "tx": "54K/s", "hist_rx": hist, "hist_tx": up}));
        st.topics.insert(
            "bluetooth",
            json!({"available": true, "powered": true, "discovering": true, "busy": null, "error": null,
                   "devices": [{"address": "AA:BB", "name": "WH-1000XM4", "icon": "audio-headset", "paired": true, "connected": true, "battery": 80},
                               {"address": "CC:DD", "name": "MX Master 3", "icon": "input-mouse", "paired": true, "connected": false, "battery": 15},
                               {"address": "12:34", "name": "Keychron K2", "icon": "input-keyboard", "paired": true, "connected": false, "battery": null},
                               {"address": "AA:01", "name": "Phone 5 Pro Max", "icon": "phone", "paired": false, "class": "known", "trusted": true, "connected": false, "battery": null},
                               {"address": "EE:FF", "name": "JBL Flip 5", "icon": "audio-card", "paired": false, "class": "available", "connected": false, "battery": null},
                               {"address": "4C-11-22-33-44-55", "name": "4C-11-22-33-44-55", "icon": "", "paired": false, "connected": false, "battery": null}]}),
        );
        st.topics.insert("volume", json!({"level": 37, "muted": false}));
        st.topics.insert(
            "audio_devices",
            json!({"available": true, "default_sink": "s1", "default_source": "i1",
                   "sinks": [{"name": "s1", "description": "Bocinas internas", "volume": 37, "muted": false, "bluetooth": false},
                             {"name": "s2", "description": "WH-1000XM4", "volume": 60, "muted": false, "bluetooth": true}],
                   "sources": [{"name": "i1", "description": "Micrófono interno", "volume": 33, "muted": false, "bluetooth": false}],
                   "apps": [{"index": 12, "app": "Firefox", "media": "YouTube", "icon": "firefox", "volume": 80, "muted": false},
                            {"index": 13, "app": "Spotify", "media": "Spotify", "icon": "spotify", "volume": 55, "muted": true}]}),
        );
    }

    #[test]
    #[ignore]
    fn render_phase2_pngs() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-shots");
        let mut app = super::super::ShellApp::new();
        app.st.screen = crate::ui::Screen { width: 1200, height: 760 };
        sample(&mut app.st);
        for (i, sec) in SECTIONS.iter().enumerate().filter(|(_, s)| SECTION_IDS.contains(&s.id)) {
            app.st.ui.insert(SECTION_KEY, i as i64);
            crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join(format!("p2-{}.png", sec.id))).unwrap();
        }
        // Each control alone, full height.
        let s = Settings::builtin();
        let controls: [(&str, fn(&State, &Settings) -> Element<Msg>); 12] = [
            ("outputs", outputs_control), ("arrange", arrange_control), ("wifi", wifi_control), ("saved", saved_control),
            ("speed", speed_control), ("vpn", vpn_control), ("bt-adapter", bt_adapter_control), ("bt-paired", bt_paired_control),
            ("bt-available", bt_available_control), ("out", sound_output_control), ("in", sound_input_control), ("apps", sound_apps_control),
        ];
        for (name, f) in controls {
            let el = ui::column(vec![f(&app.st, &s)]).style(t::floating_widget(true, 16.0)).with(|s| s.width = Some(640.0));
            crate::ui::render_to_png(&el, 680, 640, &out.join(format!("p2-ctl-{name}.png"))).unwrap();
        }
        // Modals.
        app.st.ui.insert(SECTION_KEY, SECTIONS.iter().position(|s| s.id == "display").unwrap() as i64);
        app.st.topics.get_mut("outputs").unwrap()["pending"] = json!({"seconds": 7});
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-modal-confirm.png")).unwrap();
        app.st.topics.get_mut("outputs").unwrap()["pending"] = Value::Null;
        app.st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Vecino 5G");
        set_password("secreto123".into());
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-modal-password.png")).unwrap();
        // Dragging HDMI over to the left.
        app.st.topics.get_mut("wifi").unwrap()["need_password"] = Value::Null;
        let outs = enabled_outputs(&app.st);
        let map = CanvasMap::new(&outs).unwrap();
        let (cx, cy) = map.to_canvas(3000.0, 600.0);
        drag(&app.st, Drag { phase: DragPhase::Start, x: cx / CANVAS_W, y: cy / CANVAS_H, at: (cx, cy) });
        let (cx, cy) = map.to_canvas(-800.0, 300.0);
        drag(&app.st, Drag { phase: DragPhase::Move, x: cx / CANVAS_W, y: cy / CANVAS_H, at: (cx, cy) });
        let el = ui::column(vec![arrange_control(&app.st, &s)]).style(t::floating_widget(true, 16.0)).with(|s| s.width = Some(640.0));
        crate::ui::render_to_png(&el, 680, 320, &out.join("p2-ctl-arrange-drag.png")).unwrap();
        let fx = drag(&app.st, Drag { phase: DragPhase::End, x: cx / CANVAS_W, y: cy / CANVAS_H, at: (cx, cy) });
        assert!(matches!(&fx[..], [Msg::Run(a)] if a[0] == "outputs" && a[1] == "arrange"), "{}", fx.len());
        set_query("wifi".into());
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-search-wifi.png")).unwrap();
        set_query(String::new());
        // Bluetooth: empty states (no adapter, off, nothing found) and busy.
        let bt = app.st.topics.get("bluetooth").cloned().unwrap();
        let bt_page = SECTIONS.iter().position(|s| s.id == "bluetooth").unwrap() as i64;
        app.st.ui.insert(SECTION_KEY, bt_page);
        for (name, v) in [
            ("none", json!({"available": false, "powered": false, "discovering": false, "devices": [], "busy": null, "error": null})),
            ("off", json!({"available": true, "powered": false, "discovering": false, "devices": [], "busy": null, "error": null})),
            ("empty", json!({"available": true, "powered": true, "discovering": false, "devices": [], "busy": null, "error": null})),
            ("busy", {
                let mut b = bt.clone();
                b["busy"] = json!("CC:DD");
                b["discovering"] = json!(false);
                b["error"] = json!({"code": "auth_failed", "address": "CC:DD", "name": "MX Master 3"});
                b
            }),
        ] {
            app.st.topics.insert("bluetooth", v);
            crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join(format!("p2-bluetooth-{name}.png"))).unwrap();
        }
        // Before any scan: only what BlueZ remembers, plus the friendly error
        // with Pair for the phone that lost its pairing.
        let mut known = bt.clone();
        known["discovering"] = json!(false);
        known["devices"] = json!(bt["devices"].as_array().unwrap().iter().filter(|d| d["class"] != "available" && d["name"] != "4C-11-22-33-44-55").cloned().collect::<Vec<_>>());
        known["error"] = json!({"code": "key_missing", "address": "AA:01", "name": "Phone 5 Pro Max"});
        app.st.topics.insert("bluetooth", known.clone());
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-bluetooth-known.png")).unwrap();
        let mut en = Settings::builtin();
        en.set("general.language", Val::Str("en".into())).unwrap();
        crate::settings::install(en);
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-bluetooth-known-en.png")).unwrap();
        crate::settings::install(Settings::builtin());
        // Pairing questions of the agent.
        for (kind, code, entered) in [("confirm", "042917", 0), ("passkey", "", 0), ("pin", "", 0), ("show_passkey", "318204", 2), ("authorize", "", 0), ("service", "", 0)] {
            let mut b = known.clone();
            b["error"] = Value::Null;
            b["busy"] = json!("AA:01");
            b["request"] = json!({"id": 3, "kind": kind, "address": "AA:01", "name": "Phone 5 Pro Max", "code": code, "entered": entered, "service": "HFP"});
            app.st.topics.insert("bluetooth", b);
            if kind == "passkey" {
                set_bt_code("0429".into());
            }
            crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join(format!("p2-bluetooth-dialog-{kind}.png"))).unwrap();
        }
        let mut en = Settings::builtin();
        en.set("general.language", Val::Str("en".into())).unwrap();
        crate::settings::install(en);
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-bluetooth-dialog-service-en.png")).unwrap();
        let mut b = known.clone();
        b["request"] = json!({"id": 4, "kind": "confirm", "address": "AA:01", "name": "Phone 5 Pro Max", "code": "042917", "entered": null, "service": null});
        app.st.topics.insert("bluetooth", b);
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-bluetooth-dialog-confirm-en.png")).unwrap();
        crate::settings::install(Settings::builtin());
        app.st.topics.remove("bluetooth");
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-bluetooth-loading.png")).unwrap();
        app.st.topics.insert("bluetooth", bt);
        set_query("bluetooth".into());
        crate::ui::render_to_png(&view(&app.st), 1200, 760, &out.join("p2-search-bluetooth.png")).unwrap();
        set_query(String::new());
        reset_ui();
        sleep();
    }
}
