//! Volume osd, caps lock osd and notification popups:
//! eww/yuck/windows/{osd,notifications}.yuck, eww/yuck/widgets/notification.yuck,
//! the `lock_osd` widget of eww/yuck/windows/tools.yuck, and
//! eww/scss/windows/{osd,notifications}.scss, eww/scss/widgets/notification.scss.

use serde_json::Value;

use super::bar::{gtrbl, gvh, json_bool, json_f64, json_list, json_str, px};
use super::{BarPos, Msg, State};
use crate::theme::{self, accent_fg, bg, fg, yellow};
use crate::ui::{
    column, overlay, row, spacer, text, Align, Color, Edges, Element,
    FontWeight, Radius,
};

const EM: f32 = theme::FONT_SIZE;
const CAPS: &str = "\u{f0632}";

/// What the osd shows. GNOME's events bring their own level, name and icon;
/// ours leave them to the topic they are about.
pub(super) struct Shown<'a> {
    /// volume | mic | brightness | keyboard | profile | other | none.
    pub kind: &'a str,
    /// Percent. None: a state with no level (airplane mode on).
    pub level: Option<f64>,
    pub muted: bool,
    pub label: &'a str,
    pub icon: &'a str,
}

pub(super) fn shown(st: &State) -> Shown<'_> {
    let osd = st.topic("osd");
    let kind = match json_str(osd, "kind") {
        "" => "volume",
        k => k,
    };
    let own = osd.get("level").and_then(Value::as_f64);
    let (level, muted) = match kind {
        "volume" if own.is_none() => {
            let v = st.topic("volume");
            (Some(json_f64(v, "level")), json_bool(v, "muted"))
        }
        "brightness" => (Some(own.unwrap_or_else(|| json_f64(st.topic("brightness"), "level"))), false),
        _ => (own, json_bool(osd, "muted")),
    };
    Shown { kind, level, muted, label: json_str(osd, "label"), icon: json_str(osd, "icon") }
}

/// Volume osd, a grey pill centered on the right edge: icon on top, a thin
/// vertical trough in the middle and the level (or "Mute") at the bottom.
/// Brightness uses the same pill when the last osd event was a brightness one.
pub fn volume(st: &State) -> Element<Msg> {
    let now = shown(st);
    if now.kind == "profile" {
        return profile(st);
    }
    let icon = match (now.kind, now.level.unwrap_or(0.0) as i64) {
        ("brightness", 67..) => "\u{f00e0}",
        ("brightness", 34..=66) => "\u{f00df}",
        ("brightness", _) => "\u{f00de}",
        ("volume", _) => match json_str(st.topic("volume"), "icon") {
            "" => "\u{f057e}",
            i => i,
        },
        ("mic", _) => if now.muted { "\u{f036d}" } else { "\u{f036c}" },
        ("keyboard", _) => "\u{f030c}",
        _ => "\u{f02fd}",
    };
    let Some(raw) = now.level else {
        let label = (!now.label.is_empty()).then_some(now.label);
        return overlay(vec![room(state_card(icon, false, label)).halign(Align::Center).valign(Align::Center)]);
    };
    let muted = now.muted;
    // The bar glides to a new level (`osd_motion`); the number is the level.
    let shown = crate::ui::tween::value(super::osd_motion::LEVEL, raw as f32, crate::ui::tween::DEFAULT_MS);
    pill(icon, raw, shown as f64, muted, st.pos)
}

/// Profile osd (Fn+F5): Quiet / Balanced / Performance in a capsule at the
/// bottom center, the active one filled. The fill is a box of its own
/// behind them that slides to a new profile (`osd_motion::PROFILE_GLIDE`).
fn profile(st: &State) -> Element<Msg> {
    let rog = st.topic("rog");
    let active = rog.get("profile").and_then(Value::as_u64);
    let seg_h = px(2.7 * EM);
    let gap = px(0.15 * EM);
    let glyphs = ["\u{f032a}", "\u{f05d1}", "\u{f140b}"];
    let seg = |id: u64, glyph: &str, bold: bool| {
        let content = row(vec![
            text(glyph).with(|s| {
                s.font_size = Some(px(1.15 * EM));
                s.margin = Edges::trbl(0.0, px(0.45 * EM), 0.0, 0.0);
            }),
            text(super::rog::short_profile(id)).with(|s| {
                s.font_size = Some(px(0.95 * EM));
                if bold {
                    s.font_weight = Some(FontWeight::Bold);
                }
            }),
        ]);
        row(vec![content.halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
            s.height = Some(seg_h);
            s.padding = Edges::trbl(0.0, px(1.0 * EM), 0.0, px(1.0 * EM));
        })
    };
    // Each as wide as with its name in bold: nothing moves with the choice.
    let ids = super::osd_motion::PROFILES;
    let widths: Vec<f32> = ids.iter().zip(glyphs).map(|(id, g)| super::settings::natural_width(seg(*id, g, true)).0.ceil()).collect();
    let at = active
        .and_then(super::osd_motion::profile_slot)
        .map(|slot| crate::ui::tween::value(super::osd_motion::PROFILE_GLIDE, slot, crate::ui::tween::DEFAULT_MS));
    let segs = ids
        .iter()
        .zip(glyphs)
        .zip(&widths)
        .enumerate()
        .map(|(i, ((&id, glyph), &width))| {
            // A name turns when the fill is halfway over it: the theme's
            // background as ink exactly, which light themes keep as it is
            // (an inverse control) where a blend would be darkened.
            let on = at.is_some_and(|at| super::pildora::widgets::slide_cover(at, i) >= 0.5);
            seg(id, glyph, on)
                .with(|s| {
                    s.width = Some(width);
                    s.color = Some(if on { bg() } else { fg().transparentize(0.35) });
                    s.margin = Edges::trbl(0.0, gap, 0.0, gap);
                })
                .valign(Align::Center)
        })
        .collect::<Vec<_>>();
    let mut layers = Vec::new();
    if let Some(at) = at {
        let (x, width) = super::pildora::widgets::slide_box(&widths, 2.0 * gap, at);
        layers.push(
            row(vec![])
                .with(|s| {
                    s.width = Some(width);
                    s.height = Some(seg_h);
                    s.radius = Radius::all(seg_h / 2.0);
                    s.background = Some(fg());
                    s.margin.left = gap + x;
                })
                .halign(Align::Start)
                .valign(Align::Center)
                // Under the names even while the osd's transition moves it.
                .transition_under("osd-profile-pill"),
        );
    }
    // Named after the fill: drawn over it even while a view transition
    // moves the fill.
    layers.push(row(segs).transition("osd-profile-names"));
    let mut style = theme::floating_widget(true, px(0.35 * EM));
    style.radius = Radius::all(seg_h / 2.0 + px(0.35 * EM));
    style.shadows.push(theme::inset_border_pub(fg().transparentize(0.88)));
    style.margin = Edges::trbl(0.0, 0.0, px(3.0 * EM), 0.0);
    let widget = room(overlay(layers).style(style)).halign(Align::Center).valign(Align::End);
    overlay(vec![widget])
}

fn pill(icon_glyph: &str, raw: f64, shown: f64, muted: bool, pos: BarPos) -> Element<Msg> {
    let level = (shown / 100.0).clamp(0.0, 1.0) as f32;
    let (w, h) = (px(3.0 * EM), px(14.0 * EM));
    let pad = px(0.7 * EM);
    let (icon_h, label_h, gap) = (px(1.6 * EM), px(1.3 * EM), px(0.6 * EM));
    let trough_w = px(0.6 * EM);
    let trough_h = h - 2.0 * pad - icon_h - label_h - 2.0 * gap;
    let fill_color = if muted { fg().transparentize(0.65) } else { fg() };
    let fill_h = if level > 0.0 { (trough_w + (trough_h - trough_w) * level).round() } else { 0.0 };
    let trough = column(vec![
        spacer(),
        row(vec![]).with(|s| {
            s.width = Some(trough_w);
            s.height = Some(fill_h);
            s.radius = Radius::all(trough_w / 2.0);
            s.background = Some(fill_color);
        }),
    ])
    .with(|s| {
        s.width = Some(trough_w);
        s.height = Some(trough_h);
        s.radius = Radius::all(trough_w / 2.0);
        s.background = Some(fg().transparentize(0.86));
        s.margin = Edges::trbl(gap, 0.0, gap, 0.0);
    })
    .halign(Align::Center);
    let icon = text(icon_glyph)
        .with(|s| {
            s.font_size = Some(px(1.3 * EM));
            s.height = Some(icon_h);
            s.color = Some(fg());
        })
        .halign(Align::Center);
    let label = text(if muted { "Mute".to_string() } else { format!("{}%", raw.round() as i64) })
        .with(|s| {
            s.font_size = Some(px(0.85 * EM));
            s.font_weight = Some(FontWeight::Bold);
            s.height = Some(label_h);
            s.color = Some(fg());
        })
        .halign(Align::Center);
    let mut style = theme::floating_widget(true, 0.0);
    style.padding = Edges::trbl(pad, 0.0, pad, 0.0);
    style.radius = Radius::all(w / 2.0);
    style.fill(theme::surface());
    style.shadows.push(theme::inset_border_pub(fg().transparentize(0.88)));
    let widget = column(vec![icon, trough, label]).style(style).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
    });
    // Ajustes → Notificaciones → Posición del OSD.
    match super::osd_align() {
        Some((h, v)) => {
            let room_e = super::edge_room(pos, theme::gaps());
            overlay(vec![room(widget).halign(h).valign(v).with(|s| s.padding = room_e)])
        }
        None => {
            let bar = if pos == BarPos::Right { super::popup_spacer_left() } else { 0.0 };
            overlay(vec![room(widget).halign(Align::End).valign(Align::Center)]).with(|s| s.padding.right = bar)
        }
    }
}

/// Caps Lock is on, as the `lock_osd` shows it.
pub(super) fn caps(st: &State) -> bool {
    match st.topic("lock_osd").get("caps").and_then(Value::as_bool) {
        Some(c) => c,
        None => json_bool(st.topic("keyboard"), "caps"),
    }
}

/// `lock_osd` (tools.yuck): Caps Lock state, screen center.
pub fn lock(st: &State) -> Element<Msg> {
    let caps = caps(st);
    let label = if caps {
        crate::settings::tr("Bloq Mayús activado", "Caps Lock is on")
    } else {
        crate::settings::tr("Bloq Mayús desactivado", "Caps Lock is off")
    };
    overlay(vec![room(state_card(CAPS, caps, Some(label))).halign(Align::Center).valign(Align::Center)])
}

/// An icon, lit when `on`, and what it says.
fn state_card(icon: &str, on: bool, label: Option<&str>) -> Element<Msg> {
    let badge_font = 1.6 * EM;
    let gap = if label.is_some() { badge_font } else { 0.0 };
    let badge = text(icon).with(|s| {
        s.font_size = Some(badge_font);
        s.min_width = Some(px(1.8 * badge_font));
        s.min_height = Some(px(1.8 * badge_font));
        s.margin = gtrbl(0.0, gap, 0.0, 0.0);
        s.radius = Radius::all(theme::RADII);
        s.background = Some(if on { yellow() } else { theme::button_bg() });
        if on {
            s.color = Some(accent_fg());
        }
    });
    // Named: when the state flips they move with the card's new width.
    let mut parts = vec![badge.transition("lock-badge")];
    parts.extend(label.map(|l| text(l).with(|s| s.font_size = Some(1.15 * EM)).transition("lock-label")));
    row(parts).style(theme::floating_widget(true, 0.0)).with(|s| s.padding = gvh(EM, 1.4 * EM))
}

/// `widget` and its margin in a transparent box, so the window takes the
/// margin too: the osd comes out of the screen edge (or rises in the room
/// around it) instead of being cut in mid-air while it moves (`osd_motion`).
fn room(widget: Element<Msg>) -> Element<Msg> {
    row(vec![widget]).with(|s| s.background = Some(Color::TRANSPARENT))
}

/// `notifications_popup`: popups stacked at the top center, below the top bar.
pub fn notifications(st: &State) -> Element<Msg> {
    let hovered = st.ui("notifications_popup_hover");
    let cards: Vec<Element<Msg>> = json_list(st.topic("notifications"), "popups")
        .iter()
        .map(|n| {
            let id = json_f64(n, "id") as i64;
            // Named: the others move to their place when one comes or goes.
            super::notification::card(n, true, hovered != 0 && id == hovered).transition(format!("note-{id}"))
        })
        .collect();
    // Top bar: centered under it. Left bar: top-left, next to the bar, so
    // the toasts slide out of it (picom animates them from the left).
    // Beside the notch the cards line up with the bar and its popups.
    let (gap, side) = if super::notch::on() {
        (0.0, super::popup_spacer_left())
    } else {
        (theme::WM_GAPS * 0.5, super::left_dock())
    };
    let (margin, halign, valign) = match super::note_align() {
        // Ajustes → Notificaciones → Posición.
        Some((h, v)) => (super::edge_room(st.pos, gap), h, v),
        None if st.pos == BarPos::Top => (Edges::trbl(super::top_reserved(), 0.0, 0.0, 0.0), Align::Center, Align::Start),
        None if st.pos == BarPos::Bottom => (Edges::ZERO, Align::Center, Align::Start),
        None if st.pos == BarPos::Right => (Edges::trbl(gap, side, 0.0, 0.0), Align::End, Align::Start),
        None => (Edges::trbl(gap, 0.0, 0.0, side), Align::Start, Align::Start),
    };
    let list = column(cards)
        .with(|s| {
            s.margin = margin;
            s.color = Some(fg());
        })
        .halign(halign)
        .valign(valign);
    overlay(vec![list])
}
