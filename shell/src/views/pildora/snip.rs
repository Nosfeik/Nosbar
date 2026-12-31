//! Pildora: the capture bar (recorte). A capsule like the bar, top center:
//! photo/video as a segmented pair whose accent pill slides, the capture
//! mode with its menu under it, the audio switches while recording video
//! (on = accent pill, off = surface circle) and close. Same messages and
//! transition names as the other styles.

use super::super::snip::{self as old, Act};
use super::super::{BarPos, Msg, State};
use super::kit;
use super::tokens as t;
use super::widgets as w;
use crate::services::screenshot::snip::{Kind, Mode};
use crate::settings::tr;
use crate::ui::{self, icons as ic, Align, Edges, Element, FontWeight, Radius, Screen};

const H: f32 = 40.0;
const PAD: f32 = 8.0;
const SEG_W: f32 = 48.0;
const MODE_W: f32 = 200.0;
const MENU_W: f32 = 232.0;

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let k = old::kind(st);
    let mode = old::saved_mode();
    let open = st.ui(old::MENU) != 0;
    let mut items = vec![kind_toggle(k), mode_button(mode, open)];
    if k == Kind::Video {
        let a = old::saved_audio();
        items.push(
            kit::switch("snip_system", if a.system { w::SPEAKER } else { w::SPEAKER_X }, a.system, H, Some(Msg::Snip(Act::System)))
                .tooltip(tr("Audio del sistema", "System audio")),
        );
        items.push(
            kit::switch("snip_mic", if a.mic { w::MIC } else { w::MIC_SLASH }, a.mic, H, Some(Msg::Snip(Act::Mic)))
                .tooltip(tr("Micrófono", "Microphone")),
        );
    }
    items.push(
        w::circle_button("snip_close", w::X, H, t::ICON_SMALL, None, Msg::Snip(Act::Close))
            .transition("snip_close")
            .tooltip(tr("Cerrar", "Close")),
    );
    // Everything inside is named: the capsule only carries its background,
    // which stretches when video adds the audio switches.
    let bar = w::capsule(ui::row(items).spacing(8.0).with(|s| s.padding = Edges::all(PAD)))
        .halign(Align::Start)
        .transition(old::BAR_NAME);
    let mut parts = vec![bar];
    if open {
        parts.push(menu(mode));
    }
    let top = if st.pos == BarPos::Top { super::super::popup_spacer_top() } else { 0.0 };
    ui::column(parts)
        .spacing(8.0)
        .with(|s| s.margin.top = top + t::GAP)
        .halign(Align::Center)
        .valign(Align::Start)
}

/// Photo / video: the accent pill is a box of its own behind the two icons.
fn kind_toggle(k: Kind) -> Element<Msg> {
    let seg = |glyph: &str, this: Kind, tip: &str, key: &str| {
        let on = k == this;
        let b = ui::row(vec![w::icon(glyph, t::ICON).expand(true)])
            .with(|s| {
                s.width = Some(SEG_W);
                s.height = Some(H - 8.0);
                s.color = Some(if on { t::on_accent() } else { t::text2() });
            })
            .on_click(Msg::Snip(Act::Kind(this)))
            .key(key.to_owned())
            .transition(key.to_owned())
            .tooltip(tip);
        if on {
            b
        } else {
            b.hover(ui::Style { color: Some(t::text()), ..ui::Style::new() })
        }
    };
    let pill = ui::row(vec![])
        .with(|s| {
            s.width = Some(SEG_W);
            s.height = Some(H - 8.0);
            s.radius = Radius::all((H - 8.0) / 2.0);
            s.background = Some(t::accent());
            s.margin.left = if k == Kind::Video { SEG_W } else { 0.0 };
        })
        .halign(Align::Start)
        .valign(Align::Center)
        .transition("snip_kind_pill");
    let segments = ui::row(vec![
        seg(ic::PHOTO, Kind::Photo, tr("Foto", "Photo"), "snip_photo"),
        seg(ic::VIDEO, Kind::Video, tr("Video", "Video"), "snip_video"),
    ]);
    ui::overlay(vec![pill, segments])
        .with(|s| {
            s.background = Some(t::surface());
            s.radius = Radius::all(H / 2.0);
            s.padding = Edges::all(4.0);
        })
        .valign(Align::Center)
        .transition("snip_kind")
}

fn mode_button(m: Mode, open: bool) -> Element<Msg> {
    let b = ui::row(vec![
        w::icon(old::mode_icon(m), t::ICON).valign(Align::Center),
        w::line(old::mode_name(m), t::BODY, FontWeight::Medium).valign(Align::Center).expand(true),
        kit::dim(w::icon(if open { kit::CARET_UP } else { kit::CARET_DOWN }, t::ICON_SMALL)).valign(Align::Center),
    ])
    .spacing(10.0)
    .with(|s| {
        s.width = Some(MODE_W);
        s.height = Some(H);
        s.padding = Edges::vh(0.0, 16.0);
        s.radius = Radius::all(H / 2.0);
        s.background = Some(if open { t::surface2() } else { t::surface() });
    })
    .valign(Align::Center)
    .on_click(Msg::Snip(Act::Menu))
    .key("snip_mode")
    .transition("snip_mode");
    w::flat_states(b).hover(ui::Style { background: Some(t::surface2()), ..ui::Style::new() })
}

fn menu(current: Mode) -> Element<Msg> {
    let rows = Mode::ALL
        .into_iter()
        .map(|m| {
            let on = m == current;
            let r = ui::row(vec![
                w::icon(old::mode_icon(m), t::ICON).valign(Align::Center),
                w::line(old::mode_name(m), t::BODY, if on { FontWeight::Medium } else { FontWeight::Normal })
                    .valign(Align::Center)
                    .expand(true),
                w::icon(kit::CHECK, t::ICON_SMALL).valign(Align::Center).with(|s| s.opacity = if on { 1.0 } else { 0.0 }),
            ])
            .spacing(12.0)
            .with(|s| {
                s.height = Some(40.0);
                s.padding = Edges::vh(0.0, 12.0);
                s.radius = Radius::all(kit::ROW_RADIUS);
                if on {
                    s.background = Some(t::accent_soft());
                }
            })
            .on_click(Msg::Snip(Act::Mode(m)))
            .key(format!("snip_mode_{}", m.key()))
            .transition(format!("snip_mode_{}", m.key()));
            if on {
                r
            } else {
                kit::row_states(r)
            }
        })
        .collect();
    // Hangs under the mode button: capsule padding + the photo/video pair + gap.
    let left = PAD + 2.0 * SEG_W + 8.0 + 8.0;
    w::card(ui::column(rows).spacing(2.0), Edges::all(8.0), kit::ROW_RADIUS)
        .with(|s| {
            s.width = Some(MENU_W);
            s.margin.left = left;
        })
        .halign(Align::Start)
        .transition("snip_modes")
}
