//! The keyboard in the controls' popup: its layouts, what is locked and, on
//! an ASUS laptop, its light.

use super::super::super::{Msg, State};
use super::super::kit as k;
use super::super::pieces::{self as p, size, Over};
use super::super::rog;
use super::{check, listed, options, slot, step, Card, Slot, GAP, INSET, INSIDE, LEVEL, POP};
use crate::settings::tr;
use crate::ui::{self, Align, Color, Element, FontWeight, Radius};

const CAPS: &str = "\u{e522}";
const NUM: &str = "\u{e36c}";
/// The code of a layout, on its box.
const TAG: (f32, f32) = (48.0, 24.0);

/// What the row that leads here says.
pub fn summary(st: &State) -> Option<String> {
    let d = st.topic("keyboard");
    let code = [k::vstr(d, "short"), k::vstr(d, "layout")].into_iter().find(|c| !c.is_empty())?;
    Some(code.to_uppercase())
}

pub fn slots(st: &State) -> Vec<Slot> {
    let d = st.topic("keyboard");
    let own = |(h, e): (f32, Element<Msg>)| (h, Card::Own(e.into()));
    let layouts = k::items(&d["layouts"]);
    let list = (!layouts.is_empty()).then(|| {
        let on = layouts.iter().position(|l| k::vbool(l, "active"));
        let face = |at: usize, lit: bool| {
            let code = k::vstr(&layouts[at], "code");
            let short = code.split('(').next().unwrap_or(code).to_uppercase();
            let badge = k::label(short, k::SMALL, FontWeight::Bold).halign(Align::Center).valign(Align::Center).expand(true);
            let badge = ui::row(vec![badge]).valign(Align::Center).with(|s| {
                (s.width, s.height) = (Some(TAG.0), Some(TAG.1));
                s.radius = Radius::all(8.0);
                s.background = Some(match lit {
                    true if crate::theme::is_glass() => k::common(),
                    true => k::on_accent().alpha(0.16),
                    false if crate::theme::is_glass() => k::common(),
                    false => p::raised(),
                });
            });
            let weight = if lit { FontWeight::Bold } else { FontWeight::Medium };
            let name = k::label(crate::services::input::layout_name(code), size::NAME, weight).valign(Align::Center).expand(true);
            [badge, name].into_iter().chain((on == Some(at)).then(check)).collect()
        };
        let does = |at: usize| {
            let i = layouts[at]["index"].as_i64().unwrap_or(-1).to_string();
            let msg = if on == Some(at) { Msg::Many(Vec::new()) } else { Msg::Run(vec!["keyboard".into(), "set".into(), i.clone()]) };
            (format!("controls-layout-{i}"), msg)
        };
        let rows = options(&format!("{POP}/mark/layout"), (layouts.len(), on), Over::Card, INSIDE, face, does);
        (super::holds(layouts.len() as f32 * step() - ui::whole(size::ROWS)), k::card(listed(rows), INSET))
    });
    let locks = (!d.is_null()).then(|| {
        let lock = |key: &str, glyph: &str, name: &str| {
            let on = k::open(&format!("{POP}/{key}"), k::vbool(d, key));
            let face = |back: Color, ink: Color, shown: f32| {
                let glyph = k::glyph(glyph, size::ROW_ICON).with(|s| s.color = Some(ink));
                let name = k::label(name, size::NAME, FontWeight::Bold).valign(Align::Center);
                let name = name.with(|s| s.color = Some(if back == k::pane() { ink } else { k::text() }));
                ui::row(vec![ui::row(vec![glyph, name]).spacing(8.0).halign(Align::Center).expand(true)]).with(|s| {
                    s.radius = Radius::all(size::CARD_R);
                    (s.background, s.opacity) = (Some(back), shown);
                })
            };
            // Another ink on another color: one look over the other.
            ui::overlay(vec![face(k::pane(), p::dim(), 1.0).visible(on < 1.0), face(p::on_soft().0, p::on_ink(), on).visible(on > 0.0)])
        };
        let locks = vec![lock("caps", CAPS, tr("Bloq Mayús", "Caps Lock")), lock("num", NUM, tr("Bloq Num", "Num Lock"))];
        (size::MAIN, ui::row(locks).spacing(GAP).homogeneous(true))
    });
    let light = rog::keyboard_light(st).map(|e| (super::holds(ui::whole(LEVEL)), k::card(e, INSET)));
    vec![slot("layouts", list.map(own)), slot("locks", locks.map(own)), slot("light", light.map(own))]
}
