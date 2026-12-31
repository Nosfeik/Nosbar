//! Pildora: power menu. A centered card with five round buttons; with
//! Ajustes → Energía → «Confirmar al apagar», restart, log out and shut
//! down slide to a question in the same card (`popup_motion::POWER_PAGE`).

use super::super::{Msg, State};
use super::kit;
use super::tokens as t;
use super::widgets as w;
use crate::services::leave;
use crate::settings::tr;
use crate::ui::{self, icons as ic, Align, Element, FontWeight, Screen};

const BUTTON: f32 = 64.0;
const SLOT: f32 = 88.0;
const PAGE_H: f32 = BUTTON + 8.0 + 20.0;

/// The session's lock (`services::idle::lock_shell`: the lockscreen on
/// Wayland, hyprlock if it fails; Super+L's script on i3), after the
/// popup is gone so the locker can grab the screen.
fn lock_command() -> String {
    format!("sleep 0.3; {}", crate::services::idle::lock_shell())
}

/// Close `window` and lock: this menu's button and the quick settings'
/// padlock send the same.
pub fn lock(window: &'static str) -> Msg {
    Msg::Many(vec![Msg::Close(window), Msg::Spawn(lock_command())])
}

/// (command, key, glyph, Spanish, English).
fn actions() -> [(String, &'static str, &'static str, &'static str, &'static str); 5] {
    let lock = lock_command();
    [
        (lock, "lock", ic::LOCK, "Bloquear", "Lock"),
        (leave::line("suspend"), "suspend", ic::SUSPEND, "Suspender", "Suspend"),
        (leave::line("reboot"), "reboot", ic::RESTART, "Reiniciar", "Restart"),
        (leave::line("logout"), "logout", ic::LOG_OUT, "Cerrar sesión", "Log out"),
        (leave::line("poweroff"), "shutdown", ic::SHUT_DOWN, "Apagar", "Shut down"),
    ]
}

fn act(cmd: &str) -> Msg {
    Msg::Many(vec![Msg::Close("powermenu"), Msg::Spawn(cmd.to_owned())])
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let confirm = crate::settings::with(|s| s.get("power.confirm").as_bool().unwrap_or(false));
    let pending = st.ui("powermenu_confirm");
    let list = actions();
    let page = if (3..=5).contains(&pending) {
        question(&list[pending as usize - 1])
    } else {
        let buttons = list
            .iter()
            .enumerate()
            .map(|(i, (cmd, key, glyph, es, en))| {
                let asks = confirm && i >= 2;
                let msg = if asks { Msg::SetUi("powermenu_confirm", i as i64 + 1) } else { act(cmd) };
                let button = ui::column(vec![
                    w::circle_button(format!("powermenu_{key}"), glyph, BUTTON, 24.0, Some(t::surface()), msg.clone())
                        .halign(Align::Center),
                    w::label(tr(es, en), t::BODY, FontWeight::Medium).halign(Align::Center),
                ])
                .spacing(8.0)
                .with(|s| s.width = Some(SLOT))
                .on_click(msg);
                if asks { button } else { button.on_release() }
            })
            .collect();
        ui::row(buttons).spacing(8.0).halign(Align::Center)
    };
    let width = 5.0 * SLOT + 4.0 * 8.0 + 2.0 * t::PANEL_PAD;
    let body = ui::column(vec![page.valign(Align::Center).expand(true)])
        .with(|s| s.height = Some(PAGE_H))
        .transition(super::super::popup_motion::POWER_PAGE);
    // Clicks on the card itself do nothing; outside it, the menu closes.
    let card = kit::panel(vec![body], width).on_click(Msg::SetUi("powermenu_panel", 0));
    ui::overlay(vec![
        ui::spacer().on_click(Msg::Toggle("powermenu")),
        card.halign(Align::Center).valign(Align::Center),
    ])
}

/// "¿Apagar el equipo?" with Cancelar and the action.
fn question(action: &(String, &'static str, &'static str, &'static str, &'static str)) -> Element<Msg> {
    let (cmd, key, glyph, _, _) = action;
    let (q, verb) = match *key {
        "reboot" => (tr("¿Reiniciar el equipo?", "Restart the computer?"), tr("Reiniciar", "Restart")),
        "logout" => (tr("¿Cerrar la sesión?", "Log out?"), tr("Cerrar sesión", "Log out")),
        _ => (tr("¿Apagar el equipo?", "Shut down the computer?"), tr("Apagar", "Shut down")),
    };
    ui::row(vec![
        w::icon(glyph, 24.0).valign(Align::Center).with(|s| s.margin.right = 12.0),
        w::label(q, t::TITLE, FontWeight::Medium).valign(Align::Center),
        ui::spacer().expand(true),
        kit::pill_button("powermenu_cancel", None, tr("Cancelar", "Cancel"), false, Msg::SetUi("powermenu_confirm", 0))
            .valign(Align::Center),
        kit::pill_button("powermenu_ok", None, verb, true, act(cmd)).on_release().valign(Align::Center),
    ])
    .spacing(8.0)
    .with(|s| s.padding.left = 8.0)
}
