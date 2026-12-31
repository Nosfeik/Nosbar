//! `bar.style = "pildora"`: a floating capsule, the design called 12a here.
//! One file per window; `views/mod.rs` calls `view` here, in one place,
//! whenever the style is on. Windows not restyled yet delegate to the
//! view of the other styles, which already paints with the 12a palette
//! (`theme::pl`) and Lexend.

use super::{Msg, State};
use crate::ui::{Element, Screen};

pub mod tokens;
pub mod widgets;

// Pieces shared by the popups below and their review captures
pub mod kit;
#[cfg(test)]
pub(crate) mod popup_shots;
#[cfg(test)]
pub(crate) mod shots;

pub mod bar;
pub mod media;
pub mod notification;
pub mod quicksettings;

pub mod app_launcher;
pub mod calendar;
pub mod clipboard;
pub mod display;
pub mod keyboard;
pub mod osd;
pub mod powermenu;
pub mod rog;
pub mod settings;
pub mod snip;
pub mod tray_menu;
pub mod wallpapers;
pub mod wifi_menu;

/// Content of `window` with the pildora style.
pub fn view(st: &State, window: &str, screen: Screen) -> Element<Msg> {
    match window {
        "bar_left" | "bar_right" => bar::vertical(st, screen),
        "bar_top" | "bar_bottom" => bar::horizontal(st, screen),
        "notifications_popup" => notification::popups(st),
        "osd" => osd::volume(st),
        "lock_osd" => osd::lock(st),
        super::tray::POPUP => tray_menu::popup(st, screen),
        "tray_menu" => tray_menu::menu(st, screen),
        "calendar" => calendar::view(st, screen),
        "media" => media::view(st, screen),
        "quicksettings" => quicksettings::view(st, screen),
        "rog" => rog::view(st, screen),
        "powermenu" => powermenu::view(st, screen),
        "app_launcher" => app_launcher::view(st, screen),
        super::settings::WINDOW => settings::view(st, screen),
        "wallpapers" => wallpapers::view(st, screen),
        "clipboard" => clipboard::view(st, screen),
        "display" => display::view(st, screen),
        "keyboard" => keyboard::view(st, screen),
        super::snip::WINDOW => snip::view(st, screen),
        _ => crate::ui::spacer(),
    }
}
