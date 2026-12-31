//! Pildora: keyboard layouts beside the bar, as a choice list, and the
//! Caps Lock and Num Lock states (on = accent pill, off = surface circle).

use super::super::{Msg, State};
use super::kit::{self, items, vbool, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, Align, Element, FontWeight, Screen};

const WIDTH: f32 = 400.0;

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let data = st.topic("keyboard");
    let layouts = items(&data["layouts"]);
    // The selection is on the row the arrow keys are on (the active one
    // until they move); the check stays on the active layout.
    let cursor = super::super::keyboard_cursor(st);
    let rows = layouts
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let active = vbool(l, "active");
            let i = l["index"].as_i64().unwrap_or(-1);
            kit::choice_at(
                vec![
                    w::badge(vstr(l, "code").to_uppercase(), t::SMALL, 24.0, 10.0)
                        .with(|s| s.min_width = Some(44.0))
                        .valign(Align::Center),
                    w::line(crate::services::input::layout_name(vstr(l, "code")), t::BODY, if active { FontWeight::Medium } else { FontWeight::Normal })
                        .valign(Align::Center)
                        .expand(true),
                ],
                Msg::Run(vec!["keyboard".into(), "set".into(), i.to_string()]),
                active,
                cursor == Some(n),
                format!("keyboard-{i}"),
            )
            .key(format!("keyboard_layout_{i}"))
        })
        .collect();
    let locks = [("caps", CAPS, tr("Bloq Mayús", "Caps Lock")), ("num", NUM, tr("Bloq Num", "Num Lock"))]
        .into_iter()
        .map(|(key, glyph, text)| {
            let on = vbool(data, key);
            ui::row(vec![
                kit::switch(format!("kbd-{key}"), glyph, on, 32.0, None),
                w::label(text, t::BODY, FontWeight::Medium).valign(Align::Center),
            ])
            .spacing(10.0)
            .expand(true)
        })
        .collect();
    let children = vec![
        kit::header(kit::KEYBOARD, tr("Teclado", "Keyboard"), vec![]),
        kit::choices("keyboard-active", cursor, rows),
        kit::strip(locks).homogeneous(true),
    ];
    w::place(st, Align::End, 0.0, kit::panel(children, WIDTH))
}

/// Phosphor "arrow-fat-line-up" and "number-square-one".
const CAPS: &str = "\u{e522}";
const NUM: &str = "\u{e36c}";
