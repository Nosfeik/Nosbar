//! Pildora: the volume / brightness OSD (a capsule like the bar on the
//! right edge, where `osd_motion` slides it from), the ROG profile OSD (a
//! segmented row at the bottom) and the Caps Lock OSD.

use serde_json::Value;

use super::super::{Msg, State};
use crate::i18n::tr;
use super::kit;
use super::tokens as t;
use super::widgets as w;
use crate::ui::{self, icons as ic, Align, Direction, Edges, Element, FontWeight, Radius};

const TRACK_H: f32 = 140.0;

pub fn volume(st: &State) -> Element<Msg> {
    let now = super::super::osd::shown(st);
    if now.kind == "profile" {
        return profile(st);
    }
    let glyph = glyph(&now);
    let muted = now.muted;
    let Some(raw) = now.level else {
        let label = (!now.label.is_empty()).then_some(now.label);
        return ui::overlay(vec![room(state_card(glyph, false, label)).halign(Align::Center).valign(Align::Center)]);
    };
    let shown = ui::tween::value(super::super::osd_motion::LEVEL, raw as f32, ui::tween::DEFAULT_MS);
    let level = (shown / 100.0).clamp(0.0, 1.0);
    let fill = if muted { t::text2() } else { t::accent() };
    let track = ui::progress(level, Direction::Column, t::surface2(), fill, t::TRACK)
        .with(|s| {
            s.width = Some(t::TRACK);
            s.height = Some(TRACK_H);
        })
        .halign(Align::Center);
    let pill = w::capsule(
        ui::column(vec![
            w::icon(glyph, t::ICON).halign(Align::Center),
            track,
            w::label(format!("{}", raw.round() as i64), t::SMALL, FontWeight::Medium).halign(Align::Center),
        ])
        .spacing(12.0)
        .with(|s| {
            s.width = Some(t::BAR);
            s.padding = Edges::vh(18.0, 0.0);
        }),
    );
    // Ajustes → Notificaciones → Posición del OSD.
    match super::super::osd_align() {
        Some((h, v)) => {
            let pad = super::super::edge_room(st.pos, 0.0);
            ui::overlay(vec![room(pill).halign(h).valign(v)]).with(|s| s.padding = pad)
        }
        None => {
            let bar = if st.pos == super::super::BarPos::Right { super::super::popup_spacer_left() } else { 0.0 };
            ui::overlay(vec![room(pill).halign(Align::End).valign(Align::Center)]).with(|s| s.padding.right = bar)
        }
    }
}

/// The Phosphor glyph of what the osd shows.
pub(in crate::views) fn glyph(now: &super::super::osd::Shown) -> &'static str {
    let level = now.level.unwrap_or(0.0) as i64;
    match now.kind {
        "volume" if now.icon.starts_with("audio-head") && !now.muted => kit::HEADPHONES,
        "volume" => match level {
            _ if now.muted => w::SPEAKER_X,
            0 => w::SPEAKER_NONE,
            1..=50 => w::SPEAKER_LOW,
            _ => w::SPEAKER,
        },
        "mic" if now.muted => w::MIC_SLASH,
        "mic" => w::MIC,
        "brightness" if level < 34 => kit::SUN_DIM,
        "brightness" => w::SUN,
        // With a level it is its light; without one, its layout.
        "keyboard" if now.level.is_some() => ic::KEY_LIGHT,
        "keyboard" => kit::KEYBOARD,
        _ => named_glyph(now.icon).unwrap_or(kit::INFO),
    }
}

/// The glyph closest to a symbolic icon of the system.
pub(in crate::views) fn named_glyph(icon: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 26] = [
        (crate::services::screenshot::record::CUT, crate::ui::icons::RECORDING_CUT),
        ("touchpad", MOUSE),
        ("input-touchpad", MOUSE),
        ("input-mouse", MOUSE),
        ("input-keyboard", kit::KEYBOARD),
        ("airplane", AIRPLANE),
        ("bluetooth-disabled", w::BLUETOOTH_SLASH),
        ("bluetooth", w::BLUETOOTH),
        ("network-wireless-disabled", w::WIFI_SLASH),
        ("network-", w::WIFI),
        ("media-eject", EJECT),
        ("media-removable", kit::HARD_DRIVES),
        ("drive-", kit::HARD_DRIVES),
        ("rotation", ROTATE),
        ("battery", kit::BATTERY_FULL),
        ("display", w::MONITOR),
        ("video-display", w::MONITOR),
        ("dialog-warning", kit::WARNING),
        ("dialog-error", kit::WARNING),
        ("dialog-information", kit::INFO),
        ("power-profile", ic::PROFILE_BALANCED),
        ("camera", kit::CAMERA),
        ("software-update", kit::ARROW_CLOCKWISE),
        ("system-lock", kit::LOCK_SIMPLE),
        ("audio-input-microphone", w::MIC),
        ("audio-", w::SPEAKER),
    ];
    NAMES.iter().find(|(name, _)| icon.starts_with(name)).map(|(_, g)| *g)
}
const MOUSE: &str = "\u{e33a}";
const AIRPLANE: &str = "\u{e5d6}";
const EJECT: &str = "\u{e212}";
const ROTATE: &str = "\u{edf2}";

/// The pill and its 12 px gap in a transparent box, so the window keeps the
/// gap too while `osd_motion` slides it in from the edge.
fn room(e: Element<Msg>) -> Element<Msg> {
    ui::row(vec![e]).with(|s| s.padding = Edges::all(t::GAP))
}

/// The profiles in `osd_motion::PROFILES` order, with their icons.
pub(in crate::views) const PROFILES: [(u64, &str); 3] = [(2, ic::PROFILE_QUIET), (0, ic::PROFILE_BALANCED), (1, ic::PROFILE_FAST)];
const OPTION_GAP: f32 = 4.0;

/// ROG profile: the three profiles in a segmented row near the bottom
/// edge; the accent pill behind them slides to the active one.
fn profile(st: &State) -> Element<Msg> {
    let active = st.topic("rog").get("profile").and_then(Value::as_u64);
    // Each option as wide as with its name in Medium: nothing moves when
    // the choice does.
    let widths: Vec<f32> = PROFILES
        .iter()
        .map(|(id, _)| {
            let name = super::super::rog::short_profile(*id);
            (16.0 + t::ICON_SMALL + 8.0 + super::super::steady::width(&name, t::BODY, FontWeight::Medium, ui::Font::Sans) + 16.0).ceil()
        })
        .collect();
    let at = active
        .and_then(super::super::osd_motion::profile_slot)
        .map(|slot| ui::tween::value(super::super::osd_motion::PROFILE_GLIDE, slot, ui::tween::DEFAULT_MS));
    let options = PROFILES
        .iter()
        .zip(&widths)
        .enumerate()
        .map(|(i, (&(id, glyph), &width))| {
            // The ink follows the pill: a name turns as the pill reaches it.
            let cover = at.map_or(0.0, |at| w::slide_cover(at, i));
            let content = ui::row(vec![
                w::icon(glyph, t::ICON_SMALL).valign(Align::Center).with(|s| s.margin.right = 8.0),
                w::label(super::super::rog::short_profile(id), t::BODY, if cover >= 0.5 { FontWeight::Medium } else { FontWeight::Normal })
                    .valign(Align::Center),
            ]);
            ui::row(vec![content.halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
                s.width = Some(width);
                s.height = Some(40.0);
                s.color = Some(t::on_accent().mix(t::text2(), cover));
            })
        })
        .collect();
    let mut layers = Vec::new();
    if let Some(at) = at {
        let (x, width) = w::slide_box(&widths, OPTION_GAP, at);
        layers.push(
            ui::row(vec![])
                .with(|s| {
                    s.width = Some(width);
                    s.height = Some(40.0);
                    s.radius = Radius::all(20.0);
                    s.background = Some(t::accent());
                    s.margin.left = x;
                })
                .halign(Align::Start)
                .valign(Align::Center)
                // Under the names even while the osd's transition moves it.
                .transition_under("osd-profile-pill"),
        );
    }
    // Named after the pill: drawn over it even while a view transition
    // moves the pill.
    layers.push(ui::row(options).spacing(OPTION_GAP).transition("osd-profile-names"));
    let card = w::capsule(ui::overlay(layers).with(|s| s.padding = Edges::all(8.0)));
    ui::overlay(vec![room(card).with(|s| s.padding.bottom = 48.0).halign(Align::Center).valign(Align::End)])
}

pub fn lock(st: &State) -> Element<Msg> {
    let caps = super::super::osd::caps(st);
    let text = if caps { tr("Bloq Mayús activado", "Caps Lock is on") } else { tr("Bloq Mayús desactivado", "Caps Lock is off") };
    ui::overlay(vec![room(state_card(CAPS, caps, Some(text))).halign(Align::Center).valign(Align::Center)])
}

/// An icon, lit when `on`, and what it says.
fn state_card(icon: &str, on: bool, text: Option<&str>) -> Element<Msg> {
    let (fill, ink, width) = if on { (t::accent(), t::on_accent(), 64.0) } else { (t::surface(), t::text(), 40.0) };
    let badge = ui::row(vec![w::icon(icon, t::ICON).expand(true)])
        .with(|s| {
            s.width = Some(width);
            s.height = Some(40.0);
            s.radius = Radius::all(20.0);
            s.background = Some(fill);
            s.color = Some(ink);
        })
        .transition("lock-badge");
    let mut parts = vec![badge.valign(Align::Center)];
    parts.extend(text.map(|text| w::label(text, t::BODY_L, FontWeight::Medium).valign(Align::Center).transition("lock-label")));
    w::card(ui::row(parts).spacing(16.0), Edges::vh(12.0, 16.0), 8.0)
}

/// Phosphor "arrow-fat-line-up": Caps Lock.
const CAPS: &str = "\u{e522}";
