//! Ajustes → Pantalla, with several monitors: which ones have the bar and
//! which ones the dock (`services/places.rs`), as pictures of two of them.

use super::notch::{dock, kit as k};
use super::settings::{row_width, select};
use super::settings_dock as sd;
use super::settings_look as look;
use super::{Msg, State};
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::ui::{self, Align, Element};

const NAMES: [(&str, &str); 2] = [("En todos", "On all"), ("En el principal", "On the main one")];
/// Between the two monitors of a picture, and how wide each may be.
const APART: f32 = 8.0;
const WIDEST: f32 = 112.0;

/// They do nothing here, also with several monitors: on X11 the bar is always
/// on the main one, and there may be no dock.
pub fn missing(id: &str) -> bool {
    match id {
        "disp_bar" => !crate::session::is_wayland(),
        _ => !crate::services::dock::known() || !cfg::with(|s| s.b("dock.enabled")),
    }
}

pub fn bar(st: &State, s: &Settings) -> Element<Msg> {
    let set = |all: bool| Msg::Setting("bar.outputs", Val::Str(if all { "all" } else { "main" }.into()));
    let now = s.s("bar.outputs") != "main";
    both(st, "bar.outputs", now, set, |on, _, there, width| {
        let ink = if on { k::text() } else { k::text2() };
        if there { look::hanging(st.pos, ink, width) } else { look::bare(width) }
    })
}

pub fn dock(st: &State, s: &Settings) -> Element<Msg> {
    let set = |all: bool| Msg::Setting("dock.outputs", Val::Bool(all));
    let edge = dock::side(st.pos, &s.s("dock.position"));
    let bars = s.s("bar.outputs") != "main";
    both(st, "dock.outputs", s.b("dock.outputs"), set, |on, main, there, width| {
        let back = if main || bars { look::hanging(st.pos, k::common_hover(), width) } else { look::bare(width) };
        if there { sd::screen(back, edge, on, width) } else { back }
    })
}

/// On all of them or on the main one, which is the first of the two in each
/// picture. `one` draws a monitor: in the picture that is in use or not, the
/// main one or the other, with what the row is about or not, and how wide.
fn both(st: &State, key: &'static str, now: bool, set: impl Fn(bool) -> Msg, one: impl Fn(bool, bool, bool, f32) -> Element<Msg>) -> Element<Msg> {
    let cells = || [(true, "all"), (false, "main")].into_iter().zip(NAMES);
    if !look::on() {
        let options: Vec<_> = cells().map(|((_, to), (es, en))| (to, es, en)).collect();
        return select(key, if now { "all" } else { "main" }, &options);
    }
    let cell = ((row_width(st) - k::GAP) / 2.0).floor() - 24.0;
    let width = ((cell - APART) / 2.0).floor().min(WIDEST);
    let pictures = cells().map(|((all, to), (es, en))| {
        let on = all == now;
        let two = ui::row(vec![one(on, true, true, width), one(on, false, all, width)]).spacing(APART).halign(Align::Center);
        (to, tr(es, en), on, set(all), two)
    });
    look::pictures(key, pictures.collect())
}

#[cfg(test)]
mod tests {
    use super::super::settings as page;
    use super::super::ShellApp;
    use super::*;
    use crate::services::{dock as service, machine};
    use serde_json::json;

    /// Each picture is one thing to click, whatever the scale of the monitor
    /// it is on, and the two fill the row on a small one too.
    #[test]
    fn they_are_easy_to_click_at_every_scale() {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s.clone());
        for (screen, factor) in [((2048, 1280), 1.25), ((1920, 1200), 4.0 / 3.0), ((1920, 1080), 1.0), ((1280, 720), 1.5), ((960, 540), 2.0), ((1080, 1920), 1.0)] {
            let mut app = ShellApp::new();
            app.st.screen = ui::Screen { width: screen.0, height: screen.1 };
            let worn = |check: &dyn Fn()| crate::theme::in_notch_look(true, || ui::scale::viewing(ui::scale::Scale::output(factor), check));
            worn(&|| {
                for (row, key) in [(bar(&app.st, &s), "bar.outputs"), (dock(&app.st, &s), "dock.outputs")] {
                    let wide = row_width(&app.st);
                    let at = |to: &str| ui::locate(&row, wide, 400.0, &format!("settings_seg_{key}_{to}")).unwrap_or_else(|| panic!("{key} {to}"));
                    let (all, main) = (at("all"), at("main"));
                    for (x, _, w, h) in [all, main] {
                        assert!(w >= 48.0 && h >= 48.0 && x >= 0.0 && x + w <= wide + 1.0, "{key} on {screen:?} at {factor}: {w}x{h} at {x} of {wide}");
                    }
                    assert!(main.0 >= all.0 + all.2, "{key} on {screen:?}: one over the other");
                }
            });
        }
        cfg::install(Settings::builtin());
    }

    fn told(names: &[(&str, bool, bool)]) {
        let all: Vec<_> = names.iter().map(|(n, on, twin)| json!({"name": n, "enabled": on, "mirrored": twin})).collect();
        machine::heard("outputs", &json!({"outputs": all}));
    }

    /// They come with the second monitor and go with it; one that is off, or
    /// shows what another does, is no place for a bar.
    #[test]
    fn the_rows_are_there_with_several_monitors() {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s);
        service::PRETEND.set(true);
        let app = ShellApp::new();
        let there = || page::rows(&app.st, 3).contains(&"disp_dock");
        assert!(!there(), "nobody has said how many there are");
        told(&[("eDP-1", true, false)]);
        assert!(!there());
        told(&[("eDP-1", true, false), ("HDMI-A-1", true, false)]);
        assert!(there());
        told(&[("eDP-1", true, false), ("HDMI-A-1", false, false)]);
        assert!(!there(), "off");
        told(&[("eDP-1", true, true), ("HDMI-A-1", true, true)]);
        assert!(!there(), "mirrored");
        service::PRETEND.set(false);
        cfg::install(Settings::builtin());
    }
}
