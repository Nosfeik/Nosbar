//! Every surface at the scales GNOME gives a panel, next to itself at 1x:
//! no text is cut that is whole there, nothing leaves its box, and what is of
//! one size or touches still does (`ui::fit`).

use serde_json::json;

use super::super::{left_dock, settings, BarPos, Msg, ShellApp};
use super::{garbage, Act, Page, Pop, BAR, LIVE, NOTCH, NOTE, OSD, POP, REC, ZONE};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, fit, tween, App, Screen};

/// The laptop's at 4/3.
const SCREEN: Screen = Screen { width: 1920, height: 1200 };

fn set(lang: &str, pos: BarPos) {
    let mut s = Settings::builtin();
    s.set("general.language", Val::Str(lang.into())).unwrap();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
    s.set("notch.tuck", Val::Bool(false)).unwrap();
    s.set_cli("notch.bar_position", if pos == BarPos::Left { "left" } else { "top" }).unwrap();
    cfg::install(s);
    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
}

fn tuck(on: bool) {
    let mut s = cfg::with(|s| s.clone());
    s.set("notch.tuck", Val::Bool(on)).unwrap();
    cfg::install(s);
}

fn app(pos: BarPos, screen: Screen) -> ShellApp {
    let mut app = ShellApp::new();
    app.bar_open = true;
    app.st.pos = pos;
    app.st.screen = screen;
    for (k, v) in &garbage::normal() {
        App::on_topic(&mut app, k, v);
    }
    app
}

/// The shell with everything it can have, for the tests of other things. After
/// it, `done`.
pub fn sample(pos: BarPos) -> ShellApp {
    set("en", pos);
    app(pos, SCREEN)
}
pub fn done() {
    theme::scoped(None);
    cfg::install(Settings::builtin());
}

/// A bar on a longer monitor than `SCREEN`.
const ROOMY: &str = "bar, workspace 10";

/// Each surface with its name (`<language> <window of the bar> <what>`) and
/// size, in both bars and both languages.
pub fn each(see: impl FnMut(&str, &ShellApp, &str, (f32, f32))) {
    each_on(SCREEN, see);
}

/// The same on another monitor.
pub fn each_on(screen: Screen, mut see: impl FnMut(&str, &ShellApp, &str, (f32, f32))) {
    ui::transition::set_motion(ui::transition::Motion::Off);
    let all = (screen.width as f32, screen.height as f32);
    for (lang, pos) in [("en", BarPos::Left), ("es", BarPos::Left), ("en", BarPos::Top), ("es", BarPos::Top)] {
        set(lang, pos);
        let tag = |what: &str| format!("{lang} {} {what}", pos.window());
        let mut a = app(pos, screen);
        let bar = if pos == BarPos::Top { (BAR, (all.0, ZONE + super::below())) } else { (pos.window(), (left_dock(), all.1)) };
        see(&tag("bar"), &a, bar.0, bar.1);
        // On the last one of a full page: what a step is off adds up there.
        let was = a.st.topic("wm").clone();
        let spaces: Vec<_> = (1..=10).map(|n| json!({"id": n, "windows": 0, "apps": [], "urgent": false})).collect();
        App::on_topic(&mut a, "wm", &json!({"workspaces": spaces, "active": 10}));
        // Full, what gives way is not the same at every scale, and what takes
        // its place can't be compared (`fit::worse`): with room for all.
        see(&tag(ROOMY), &a, bar.0, if pos == BarPos::Top { (3200.0, bar.1.1) } else { (bar.1.0, 1800.0) });
        App::on_topic(&mut a, "wm", &was);
        // And with what the longer side keeps tucked in. (Without the seconds
        // before a capture, which are as long as Claude's by chance.)
        let rec = a.st.topic("recording").clone();
        App::on_topic(&mut a, "recording", &json!({"active": true, "elapsed": 61}));
        tuck(true);
        see(&tag("tucked bar"), &a, bar.0, bar.1);
        tuck(false);
        App::on_topic(&mut a, "recording", &rec);
        see(&tag("live"), &a, LIVE, (all.0, ZONE + super::below()));
        for (name, v) in [("controls", json!({"active": true, "elapsed": 61, "marks": 2, "project": true})), ("saving", json!({"saving": true, "project": true}))] {
            App::on_topic(&mut a, "recording", &v);
            see(&tag(name), &a, REC, all);
        }
        App::on_topic(&mut a, "recording", &rec);
        for page in Page::ALL {
            a.st.open = [NOTCH].into();
            a.st.notch.page = Some(*page);
            see(&tag(page.name()), &a, NOTCH, all);
        }
        for pop in Pop::ALL {
            a.st.open.clear();
            let _ = a.update(Msg::Notch(Act::Pop(*pop)));
            a.st.open = [POP].into();
            a.st.notch.pop = Some(*pop);
            see(&tag(pop.name()), &a, POP, all);
        }
        a.st.open.clear();
        for topic in ["osd", "lock_osd"] {
            let _ = App::on_topic(&mut a, topic, &json!({"kind": if topic == "osd" { "brightness" } else { "num" }, "on": true, "seq": 9}));
            see(&tag(topic), &a, OSD, all);
        }
        see(&tag("note"), &a, NOTE, all);
        a.st.open = [settings::WINDOW].into();
        for (i, s) in settings::SECTIONS.iter().enumerate() {
            a.st.ui.insert(settings::SECTION_KEY, i as i64);
            see(&tag(&format!("settings {}", s.id)), &a, settings::WINDOW, all);
        }
    }
    theme::scoped(None);
    cfg::install(Settings::builtin());
}

/// What opens inside of the menus: `see` is told what, and the window.
pub fn inside(see: impl FnMut(&str, &ShellApp, &str)) {
    inside_in("es", see);
}
fn inside_in(lang: &str, mut see: impl FnMut(&str, &ShellApp, &str)) {
    use super::{pop_controls, pop_tray, widgets};
    ui::transition::set_motion(ui::transition::Motion::Off);
    for pos in [BarPos::Left, BarPos::Top] {
        set(lang, pos);
        for d in [widgets::Detail::Wifi, widgets::Detail::Bluetooth, widgets::Detail::Night, widgets::Detail::Output, widgets::Detail::Players] {
            let mut a = widgets::shots::full(Some(d));
            (a.st.pos, a.st.screen) = (pos, SCREEN);
            see(&format!("widgets/{d:?}"), &a, NOTCH);
        }
        let mut open = |pop: Pop, act: Act, what: &str| {
            let mut a = app(pos, SCREEN);
            super::pop_shots::laptop(&mut a);
            let _ = a.update(Msg::Notch(Act::Pop(pop)));
            a.st.open = [POP].into();
            a.st.notch.pop = Some(pop);
            let _ = a.update(Msg::Notch(act));
            see(&format!("{}/{what}", pop.name()), &a, POP);
        };
        for d in [pop_controls::Detail::Display, pop_controls::Detail::Keyboard] {
            open(Pop::Controls, Act::PopControls(pop_controls::Act::Detail(Some(d))), &format!("{d:?}"));
        }
        open(Pop::Tray, Act::PopTray(pop_tray::Act::Edit), "Edit");
        // The menu of an icon.
        let mut a = app(pos, SCREEN);
        super::pop_shots::sample(&mut a);
        let _ = a.update(Msg::Notch(Act::PopTray(pop_tray::Act::Menu(":1.Vesktop/x".into()))));
        super::topic(&mut a.st, "tray_tree");
        a.st.open = [POP].into();
        a.st.notch.pop = Some(Pop::Tray);
        see("tray/Menu", &a, POP);
        // A notification that comes, and all the ones of an app in the list.
        let one = |id: i64| json!({"id": id, "app_name": "Reloj", "summary": "Pagar la renta", "body": "Hoy a las 9:00", "urgency": "normal", "timestamp": 0,
            "actions": [{"label": "Posponer", "index": 0}, {"label": "Descartar", "index": 1}]});
        let _ = App::on_topic(&mut a, "notifications", &json!({"notifications": [one(1), one(2)], "popups": [one(2)]}));
        a.st.open = [NOTE].into();
        see("toast", &a, NOTE);
        a.st.open = [NOTCH].into();
        a.st.notch.page = Some(Page::Widgets);
        a.st.notch.note.list.unfold("Reloj");
        see("widgets/Group", &a, NOTCH);
    }
    theme::scoped(None);
    cfg::install(Settings::builtin());
}

#[test]
fn every_surface_is_as_good_at_any_scale() {
    let mut found = Vec::new();
    each(|name, app, window, size| {
        let roomy = name.ends_with(ROOMY);
        let screen = if roomy { Screen { width: size.0 as u32, height: size.1 as u32 } } else { SCREEN };
        let view = || tween::at_rest(|| App::view(app, window, screen));
        for scale in [1.0].into_iter().chain(fit::SCALES).filter(|_| roomy) {
            for piece in ["presets", "tools", "countdown", "privacy", "claude", "vpn", "updates", "controls", "battery", "clock", "power"] {
                let key = format!("{}{piece}", if window == BAR { "notch-pill-" } else { "side/" });
                assert!(fit::place(view, size, scale, &key).is_some(), "{scale:.2} {name}: no {piece}");
            }
        }
        for scale in fit::SCALES {
            let all = fit::worse(view, size, scale);
            // It just fits at 1x, and its letters are 3 % wider at 1.25: 14 px are 18 there.
            for what in all.into_iter().filter(|w| !(w.starts_with("cut: 'Un título de verdad larg") && scale == 1.25)) {
                found.push(format!("{scale:.2} {name}: {what}"));
            }
        }
    });
    assert!(found.is_empty(), "{} things:\n{}", found.len(), found.join("\n"));
}

/// What the bar says fits where it is said, in English and in Spanish, which
/// are not as long: the bars, every page of the notch, every menu and every
/// page of Ajustes, their lists too, at 1x and at 1.25. The names of the
/// user's things may be cut.
#[test]
fn what_is_said_fits_in_both_languages() {
    let ours = crate::i18n::tests::ours();
    let mut found = std::collections::BTreeMap::new();
    let mut see = |name: &str, app: &ShellApp, window: &str, size: (f32, f32)| {
        for scale in [1.0, 1.25] {
            for (text, by) in fit::tight(|| tween::at_rest(|| App::view(app, window, SCREEN)), size, scale) {
                if ours(&text) {
                    found.entry((name[..2].to_owned(), text)).or_insert_with(|| format!("{by:.0} px, {name} at {scale}"));
                }
            }
        }
    };
    each(|name, app, window, size| {
        if !name.ends_with(ROOMY) {
            see(name, app, window, size);
        }
    });
    for lang in ["en", "es"] {
        inside_in(lang, |what, app, window| see(&format!("{lang} {what}"), app, window, (SCREEN.width as f32, SCREEN.height as f32)));
    }
    let found: Vec<_> = found.into_iter().map(|((_, text), at)| format!("{text:?}: {at}")).collect();
    assert!(found.is_empty(), "{} texts:\n{}", found.len(), found.join("\n"));
}

/// Bigger text (Ajustes → Accesibilidad): each surface on what is left of the
/// monitor at each size, next to itself at 100 %. All that is read there is whole,
/// inside of its box and of the screen, or a list goes to it.
#[test]
fn every_surface_holds_its_text_bigger() {
    use crate::ui::scale::{Scale, LEAST};
    let mut found = Vec::new();
    // The laptop's at 4/3 and at 1.6, a full HD one, and the smallest there are.
    for (w, h, own) in [(2560, 1600, 4.0 / 3.0), (2560, 1600, 1.6), (1920, 1080, 1.0), (1366, 768, 1.0)] {
        let monitor = ui::Rect { x: 0, y: 0, w, h };
        let usual = Scale::output(own);
        let whole = usual.screen(Screen { width: w, height: h });
        let mut before = std::collections::HashMap::new();
        each_on(whole, |name, app, window, size| {
            if !name.ends_with(ROOMY) {
                before.insert(name.to_owned(), fit::lost(|| tween::at_rest(|| App::view(app, window, whole)), size, usual));
            }
        });
        let mut last = usual;
        for percent in [112, 125, 150] {
            ui::scale::set_text(percent);
            let scale = usual.reading(monitor);
            if scale == last {
                // The monitor has no more to give.
                continue;
            }
            last = scale;
            let screen = scale.screen(Screen { width: w, height: h });
            assert!(screen.width >= LEAST.width - 1 && screen.height >= LEAST.height - 1, "{w}x{h} {own} {percent}: {screen:?}");
            each_on(screen, |name, app, window, size| {
                let Some(was) = before.get(name) else { return };
                for what in fit::lost(|| tween::at_rest(|| App::view(app, window, screen)), size, scale) {
                    if !was.contains(&what) {
                        found.push(format!("{w}x{h} at {own:.2}, {percent} % {name}: {what}"));
                    }
                }
            });
        }
        ui::scale::set_text(100);
    }
    assert!(found.is_empty(), "{} things:\n{}", found.len(), found.join("\n"));
}

/// Both are measured as they are drawn: with the bar measured at 1x the popups
/// were 3 px to a side of their pill at 4/3.
#[test]
fn a_popup_is_in_the_middle_of_its_pill() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    let all = (SCREEN.width as f32, SCREEN.height as f32);
    for pos in [BarPos::Left, BarPos::Top] {
        set("en", pos);
        let mut seen = 0;
        for pop in Pop::ALL {
            let mut a = app(pos, SCREEN);
            let _ = a.update(Msg::Notch(Act::Pop(*pop)));
            a.st.open = [POP].into();
            a.st.notch.pop = Some(*pop);
            let top = pos == BarPos::Top;
            let (bar, size) = if top { (BAR, (all.0, ZONE + super::below())) } else { (pos.window(), (left_dock(), all.1)) };
            let key = format!("{}{}", if top { "notch-pill-" } else { "side/" }, pop.name());
            for scale in [1.0].into_iter().chain(fit::SCALES) {
                let find = |window: &'static str, size, name: &str| {
                    fit::place(|| tween::at_rest(|| App::view(&a, window, SCREEN)), size, scale, name)
                };
                let (Some(pill), Some(card)) = (find(bar, size, &key), find(POP, all, "~notch-pop-card")) else { continue };
                let along = |r: (f32, f32, f32, f32)| if top { (r.0, r.2) } else { (r.1, r.3) };
                let ((at, long), (from, own), end) = (along(pill), along(card), if top { all.0 } else { all.1 } * scale);
                // Near a corner it stops where the bar has room for its joints.
                let corner = super::union::CORNER * scale + 1.0;
                if from <= corner || from + own >= end - corner {
                    continue;
                }
                let off = from + own / 2.0 - at - long / 2.0;
                assert!(off.abs() <= 1.0, "{key} at {scale}: {off} px, {pill:?} {card:?}");
                seen += 1;
            }
        }
        assert!(seen >= 10, "{seen} in {pos:?}");
    }
    theme::scoped(None);
    cfg::install(Settings::builtin());
}
