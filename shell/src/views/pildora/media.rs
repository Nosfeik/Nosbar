//! Pildora music card (12a): the cover inside its progress ring, title,
//! artist, the position slider, the time and prev / play-pause / next.
//! One card per player, lined up with the bar's mini cover.

use serde_json::Value;

use super::super::bar::{json_bool, json_f64, json_list, json_str};
use super::super::{Msg, State};
use super::tokens as t;
use super::widgets::{self as w, card, icon, label, line, ringed_cover, slider};
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius, Screen, ScrollDir, Style};

/// The player's own volume (MPRIS `Volume`), like the quick settings row.
/// Only when the player takes a new value.
fn volume_row(p: &Value, name: &str) -> Option<Element<Msg>> {
    let level = p["volume"].as_f64().filter(|v| *v >= 0.0 && json_bool(p, "volumeWritable"))?.min(100.0);
    let set = {
        let name = name.to_owned();
        move |v: f64| Msg::Run(vec!["player".into(), name.clone(), "volume".into(), format!("{:.0}", v.clamp(0.0, 100.0))])
    };
    let glyph = if level <= 0.0 {
        w::SPEAKER_X
    } else if level < 50.0 {
        w::SPEAKER_LOW
    } else {
        w::SPEAKER
    };
    let drag = set.clone();
    let row = ui::row(vec![
        icon(glyph, t::ICON).with(|s| s.color = Some(t::text2())).valign(Align::Center),
        slider(format!("media/volume-{name}"), (level / 100.0) as f32, 32.0, move |v| drag(v as f64 * 100.0)).expand(true),
        ui::row(vec![ui::spacer().expand(true), label(crate::i18n::percent(level), t::BODY, FontWeight::Normal)])
            .with(|s| s.width = Some(44.0))
            .valign(Align::Center),
    ])
    .spacing(16.0)
    .with(|s| s.height = Some(32.0))
    // The wheel over the icon or the number too (the slider has its own).
    .on_scroll(move |d| set(level + if d == ScrollDir::Up { 5.0 } else { -5.0 }))
    // Apart from the card: it moves with it instead of stretching.
    .transition(format!("media-volume-{name}"));
    Some(row)
}

fn player(p: &Value, pos: &Value) -> Element<Msg> {
    let name = json_str(p, "name").to_owned();
    let length = json_f64(pos, "length").max(json_f64(p, "length"));
    let position = json_f64(pos, "position");
    let progress = if length > 0.0 { (position / length) as f32 } else { 0.0 };
    let cover = Some(json_str(p, "cover")).filter(|c| !c.is_empty()).map(std::path::PathBuf::from);
    let cmd = |c: &str| Msg::Run(vec!["player".into(), name.clone(), c.into()]);

    let mut title_row = vec![ui::text_with(json_str(p, "title"), ui::Ellipsize::None, true, None)
        .halign(Align::Start)
        .valign(Align::Start)
        .expand(true)
        .with(|s| {
            s.font_size = Some(t::BODY_L);
            s.font_weight = Some(FontWeight::Medium);
            s.max_height = Some(40.0);
        })];
    // The player's own icon (freedesktop name = MPRIS name).
    if !name.is_empty() {
        title_row.push(
            ui::icon(name.clone(), 16.0)
                .valign(Align::Start)
                .with(|s| s.margin.top = 2.0)
                .tooltip(json_str(p, "identity")),
        );
    }
    // Only the title and the artist slide on a track change; the slider
    // and the controls move along with the card on their own.
    let track = ui::column(vec![
        ui::row(title_row).spacing(8.0),
        line(json_str(p, "artist"), t::BODY, FontWeight::Normal).with(|s| {
            s.margin.top = 4.0;
            s.color = Some(t::text2());
        }),
    ])
    .transition(super::super::popup_motion::media_info(&name));
    let mut info = vec![track];
    if length > 0.0 {
        let owned = name.clone();
        info.push(
            slider(format!("media/position-{name}"), progress, 20.0, move |v| {
                Msg::Run(vec!["player".into(), owned.clone(), "position".into(), format!("{:.0}", v as f64 * length)])
            })
            .with(|s| s.margin.top = 8.0)
            .transition(format!("media-seek-{name}")),
        );
    }
    let playing = json_str(p, "status") == "Playing";
    let skip = |glyph: w::MediaGlyph, enabled: bool, c: &str| {
        let ink = if enabled { t::text() } else { t::text2() };
        let mut b = ui::row(vec![w::media_glyph(glyph, t::ICON, ink).expand(true)])
            .with(|s| {
                s.width = Some(36.0);
                s.height = Some(36.0);
                s.radius = Radius::all(18.0);
            })
            .key(format!("media_{c}_{name}"));
        if enabled {
            b = w::flat_states(b).on_click(cmd(c));
        }
        b
    };
    let play_glyph = if playing {
        w::media_glyph(w::MediaGlyph::Pause, t::ICON, t::on_accent())
    } else {
        icon(w::PLAY, t::ICON)
    };
    let play = ui::row(vec![play_glyph.expand(true)])
        .with(|s| {
            s.width = Some(56.0);
            s.height = Some(36.0);
            s.radius = Radius::all(18.0);
            s.background = Some(t::accent());
            s.color = Some(t::on_accent());
        })
        .hover(Style { background: Some(t::accent().mix(t::text(), 0.9)), ..Style::new() })
        .pressed(Style { background: Some(t::accent().mix(t::text(), 0.8)), ..Style::new() })
        .key(format!("media_play-pause_{name}"));
    let play = if json_bool(p, "canPlay") { play.on_click(cmd("play-pause")) } else { play };
    let controls = ui::row(vec![
        skip(w::MediaGlyph::Prev, json_bool(p, "canPrev"), "prev"),
        play,
        skip(w::MediaGlyph::Next, json_bool(p, "canNext"), "next"),
    ])
    .spacing(4.0)
    .valign(Align::Center);
    let time = if length > 0.0 {
        format!("{} / {}", json_str(pos, "positionStr"), json_str(p, "lengthStr"))
    } else {
        String::new()
    };
    info.push(
        ui::row(vec![
            label(time, t::SMALL, FontWeight::Normal).with(|s| s.color = Some(t::text2())),
            ui::spacer(),
            controls,
        ])
        .with(|s| s.margin.top = 4.0)
        .transition(format!("media-controls-{name}")),
    );
    let body = ui::row(vec![
        // Named: when the card changes height the cover moves as one
        // picture instead of crossfading into a second ring.
        ringed_cover(cover, progress, 104.0, 3.0, 8.0).valign(Align::Center).transition(format!("media-cover-{name}")),
        ui::column(info).expand(true).valign(Align::Center),
    ])
    .spacing(20.0);
    let body = match volume_row(p, &name) {
        Some(volume) => ui::column(vec![body, volume]).spacing(16.0),
        None => body,
    };
    card(body, Edges::trbl(20.0, 24.0, 20.0, 20.0), 0.0)
        .with(|s| {
            s.width = Some(t::PANEL_WIDTH);
            s.radius = Radius::all(t::PANEL_RADIUS);
        })
        .transition(super::super::popup_motion::media_card(&name))
}

/// The music cards of every player, newest first like the bar.
pub fn cards(st: &State) -> Element<Msg> {
    let media = st.topic("media");
    let positions = st.topic("media_positions");
    let cards = json_list(media, "players")
        .iter()
        .map(|p| player(p, &positions[json_str(p, "name")]))
        .collect();
    ui::column(cards).spacing(12.0).key("pl_media_cards")
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    // Centered on the bar's mini cover when it is there.
    let probe = ui::row(vec![cards(st).halign(Align::Start).valign(Align::Start)]);
    let size = ui::locate(&probe, 2000.0, 4000.0, "pl_media_cards").map(|r| (r.2, r.3));
    let cards = cards(st);
    let offset = match (w::bar_anchor(st, screen, "pl_bar_media"), size) {
        (Some((start, len)), Some((cw, ch))) => {
            let (across, room) = if st.pos.horizontal() {
                (cw, screen.width as f32)
            } else {
                (ch, screen.height as f32)
            };
            let g = w::popup_gap();
            (start + len / 2.0 - across / 2.0 - g).clamp(0.0, (room - across - 2.0 * g).max(0.0))
        }
        _ => 0.0,
    };
    w::place(st, Align::Start, offset, cards.halign(Align::Start).valign(Align::Start))
}
