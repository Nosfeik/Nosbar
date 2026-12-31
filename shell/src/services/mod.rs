//! Backend services. Window state and transient-window timers belong to views.

pub mod access;
pub mod activity;
pub mod agenda;
pub mod appearance;
pub mod apps;
pub mod avatars;
pub mod backdrop;
pub mod behind;
pub mod bluetooth;
pub mod brightness;
pub mod caffeine;
pub mod calc;
pub mod claude;
pub mod clipboard;
pub mod disk;
pub mod display;
pub mod dock;
pub mod defaults;
pub mod dominant;
pub mod drawn;
pub mod emoji;
pub mod game;
pub mod gestures;
pub mod gnome;
pub(crate) mod gnome_wm;
pub mod guard;
pub mod hypr;
pub(crate) mod hyprland;
pub mod i3;
pub mod input;
pub(crate) mod input_gnome;
mod input_hypr;
pub mod idle;
pub mod kanban;
pub mod keyboard;
pub mod leave;
pub mod machine;
pub mod media;
pub mod memory;
pub mod metrics;
pub mod network;
pub mod nightlight;
pub mod notes;
pub mod notifications;
pub mod notify_policy;
pub mod osd;
pub mod power;
pub mod presets;
pub mod outputs;
pub mod places;
pub mod prefs;
pub mod pulse;
pub mod pulse_ffi;
pub mod recorder;
pub mod rog;
pub mod screens;
pub mod screenshot;
pub mod shutdown;
pub mod sound;
pub mod sys;
pub mod timer;
pub mod terminal;
pub mod tiling;
pub mod tray;
pub mod tray_icon;
pub mod tunnel;
pub mod rules;
mod unsaved;
pub mod updates;
pub mod usage;
pub mod util;
pub mod wallpaper;
mod wallpaper_wl;
pub mod glass_wall;
pub mod welcome;
pub mod weather;
pub mod windows;
pub(crate) mod wl;
pub mod wm;
pub mod workspace;
pub mod wsicons;

/// Ajustes → Animaciones y efectos in Hyprland.
pub(crate) use hyprland::notice as hyprland_notice;

/// `general.language` is another: what they keep said is said again. The rest
/// is said when it is shown.
pub(crate) fn language_changed() {
    if !crate::settings::live() {
        return;
    }
    std::thread::spawn(|| {
        pulse::again();
        sound::again();
        keyboard::again();
        clipboard::again();
        if crate::session::is_hyprland() {
            hypr::atajos::again();
            apps::again();
        }
    });
}

/// Start each long-lived service; wallpaper scanning is requested on demand.
pub fn start_all() {
    let x11 = crate::session::backend() == crate::session::Backend::X11;
    // Who answers what the extension does on GNOME: before anyone asks.
    if crate::session::is_hyprland() {
        hypr::init();
    }
    behind::init();
    tray::start();
    machine::start();
    rog::start();
    sys::start();
    if let Ok(wm) = wm::current() {
        wm.start();
    }
    if x11 {
        gestures::start();
    }
    pulse::start();
    notifications::start();
    media::start();
    apps::start();
    clipboard::start();
    if x11 {
        display::start();
    }
    if x11 || crate::session::is_gnome() {
        keyboard::start();
    }
    input::start();
    power::start();
    leave::start();
    caffeine::start();
    game::start();
    weather::start();
    timer::start();
    presets::start();
    updates::start();
    claude::start();
    if gnome::bridged() {
        agenda::start();
    }
    recorder::take::rescue();
    wallpaper::start();
    if wm::current().is_ok() {
        wsicons::start();
    }
    appearance::start();
    access::start();
    // Ajustes: Pantalla / Sonido.
    brightness::start();
    osd::start();
    let monitors = wm::current().is_ok() || crate::session::is_gnome();
    if monitors {
        outputs::start();
    }
    nightlight::start();
    dock::start();
    rules::start();
    idle::start();
    // Pairing agent and BlueZ signals, and NetworkManager's (the lists
    // themselves are only read while a menu or their page is open).
    bluetooth::start();
    network::start();
    tunnel::start();
    // An unconfirmed monitor change is reverted first (Ajustes → Pantalla).
    if monitors {
        shutdown::on_exit(outputs::revert_now);
    }
    shutdown::on_exit(nightlight::restore_now);
    shutdown::on_exit(idle::restore_now);
}
