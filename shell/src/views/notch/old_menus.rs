//! With the notch no menu of Aylur opens, whoever asks for it: every name of
//! `POPUPS` is asked for in every way there is.

use serde_json::json;

use super::super::{settings, wifi_menu, Msg, ShellApp, POPUPS};
use super::widgets::nets::{self, List};
use super::widgets::Detail;
use super::{instead, Page, Place, Pop, NOTCH, NOTE, POP};
use crate::settings::{self as cfg, Settings, Val};
use crate::ui::App;

/// Each old menu and what opens instead.
fn menus() -> Vec<(&'static str, Place)> {
    let old = POPUPS.iter().copied().filter(|n| ![settings::WINDOW, NOTCH, POP, "welcome"].contains(n));
    old.chain([wifi_menu::NAME]).map(|n| (n, instead(n).unwrap_or_else(|| panic!("{n} still opens as it was")))).collect()
}

#[test]
fn each_one_has_its_place() {
    let menus = menus();
    let place = |name: &str| menus.iter().find(|(n, _)| *n == name).map(|(_, p)| *p);
    assert_eq!(place("quicksettings"), Some(Place::Page(Page::Widgets)));
    assert_eq!(place("media"), Some(Place::Page(Page::Widgets)));
    assert_eq!(place("wifi_menu"), Some(Place::Pop(Pop::Wifi)));
    assert_eq!(place("calendar"), Some(Place::Pop(Pop::Clock)));
    assert_eq!(place("rog"), Some(Place::Page(Page::Rog)));
}

fn app(position: &str) -> ShellApp {
    let mut s = Settings::builtin();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    s.set("bar.position", Val::Str(position.into())).unwrap();
    cfg::install(s);
    let mut app = ShellApp::new();
    app.bar_open = true;
    app.st.topics.insert("rog", json!({"available": true}));
    app.st.topics.insert("tray", json!({"items": [{"service": ":1.5", "path": "/a", "title": "App", "status": "Active"}]}));
    app
}

/// Only `place` is on screen, with the bar.
fn check(app: &ShellApp, place: Place, how: &str) {
    assert!(place.shows(&app.st), "{how}: {:?}", app.st.open);
    let window = if matches!(place, Place::Pop(_) | Place::Controls(_)) { POP } else { NOTCH };
    assert_eq!(app.st.open.iter().copied().collect::<Vec<_>>(), [window], "{how}");
    let names: Vec<String> = app.windows().into_iter().map(|w| w.name).filter(|n| !n.contains("bar") && n != NOTE).collect();
    assert_eq!(names, [window], "{how}");
}

#[test]
fn the_notch_opens_instead_of_every_old_menu() {
    for position in ["top", "left", "right"] {
        for (name, place) in menus() {
            let words = |verb: &str| vec![verb.to_owned(), name.to_owned()];
            type Way = (&'static str, fn(&mut ShellApp, &'static str, Vec<Vec<String>>));
            let ways: [Way; 5] = [
                ("Toggle", |a, n, _| drop(a.update_msg(Msg::Toggle(n)))),
                ("Show", |a, n, _| drop(a.update_msg(Msg::Show(n)))),
                ("set_open", |a, n, _| drop(a.set_open(n, true))),
                ("toggle", |a, _, w| a.command(&w[0]).0.unwrap()),
                ("open", |a, _, w| a.command(&w[1]).0.unwrap()),
            ];
            for (way, go) in ways {
                let mut a = app(position);
                let how = format!("{position}: {way} {name}");
                go(&mut a, name, vec![words("toggle"), words("open")]);
                check(&a, place, &how);
                // Asked again it stays, and `close` closes it.
                a.update_msg(Msg::Show(name));
                check(&a, place, &how);
                a.command(&words("close")).0.unwrap();
                assert!(a.st.open.is_empty(), "{how}: {:?}", a.st.open);
            }
        }
    }
    cfg::install(Settings::builtin());
}

/// Super+A does not go back to the tab it had: only who names one goes to it.
#[test]
fn the_dashboard_opens_at_home() {
    let run = |a: &mut ShellApp, line: &str| a.command(&line.split(' ').map(str::to_owned).collect::<Vec<_>>()).0.unwrap();
    for position in ["top", "left", "right"] {
        let mut a = app(position);
        for p in Page::DASH {
            run(&mut a, &format!("notch open {}", p.name()));
            check(&a, Place::Page(*p), p.name());
            // Open on any tab, the same keys close it.
            run(&mut a, "notch dash");
            assert!(a.st.open.is_empty(), "{position} {}", p.name());
            run(&mut a, "notch dash");
            check(&a, Place::Page(Page::Widgets), p.name());
            // From a tab it walked to, not only from one it was asked for.
            let walk = super::update(&mut a.st, super::Act::Open(*p));
            a.update_all(walk);
            run(&mut a, "notch close");
            run(&mut a, "notch dash");
            check(&a, Place::Page(Page::Widgets), p.name());
            run(&mut a, "notch close");
        }
    }
    cfg::install(Settings::builtin());
}

#[test]
fn the_network_opens_its_menu() {
    let wifi = Place::Pop(Pop::Wifi);
    let mut a = app("left");
    // The network icon of the side bar, and again.
    a.update_msg(Msg::WifiList);
    check(&a, wifi, "WifiList");
    a.update_msg(Msg::WifiList);
    assert!(a.st.open.is_empty());
    a.update_msg(Msg::WifiMenu(true));
    check(&a, wifi, "WifiMenu");
    // From another menu or a page it changes.
    a.command(&["notch".into(), "bluetooth".into()]).0.unwrap();
    check(&a, Place::Pop(Pop::Bluetooth), "notch bluetooth");
    assert_eq!(nets::shown(&a.st), Some(List::Bluetooth));
    a.command(&["notch".into(), "sound".into()]).0.unwrap();
    check(&a, Place::Pop(Pop::Sound), "notch sound");
    assert_eq!(nets::shown(&a.st), None);
    a.command(&["notch".into(), "metrics".into()]).0.unwrap();
    a.update_msg(Msg::WifiList);
    check(&a, wifi, "from the metrics");
    // The same list in the dashboard takes it from the menu, and back.
    let detail = Place::Detail(Detail::Wifi);
    let msgs = detail.open(&mut a.st);
    a.update_all(msgs);
    check(&a, detail, "the dashboard's");
    assert_eq!(nets::shown(&a.st), Some(List::Wifi));
    a.update_msg(Msg::WifiList);
    check(&a, wifi, "from the dashboard");
    assert_eq!(nets::shown(&a.st), Some(List::Wifi));
    // The dashboard itself opens on its notifications.
    a.update_msg(Msg::Close(POP));
    a.update_msg(Msg::Toggle("quicksettings"));
    assert_eq!(super::widgets::detail(&a.st), None);
    // `close-all` too lets go of the list.
    a.update_msg(Msg::WifiList);
    a.command(&["close-all".into()]).0.unwrap();
    assert!(a.st.open.is_empty() && nets::shown(&a.st).is_none());
    // Under the lock screen, nothing.
    a.on_topic("locked", &true.into());
    a.update_msg(Msg::WifiList);
    assert!(a.st.open.is_empty() && nets::shown(&a.st).is_none());
    cfg::install(Settings::builtin());
}

#[test]
fn a_device_that_pairs_asks_in_its_menu() {
    let mut a = app("top");
    let ask = json!({"available": true, "powered": true, "devices": [], "request": {"id": 7001, "kind": "confirm", "name": "Phone", "code": "123456"}});
    a.on_topic("bluetooth", &ask);
    check(&a, Place::Pop(Pop::Bluetooth), "request");
    // The same question does not open it twice.
    a.update_msg(Msg::Close(POP));
    a.on_topic("bluetooth", &ask);
    assert!(a.st.open.is_empty());
    cfg::install(Settings::builtin());
}

#[test]
fn without_the_notch_they_are_aylurs() {
    cfg::install(Settings::builtin());
    let mut a = ShellApp::new();
    a.bar_open = true;
    a.update_msg(Msg::WifiList);
    assert!(a.st.open.contains("quicksettings") && wifi_menu::is_open(&a.st));
    a.update_msg(Msg::Show("calendar"));
    assert_eq!(a.st.open.iter().copied().collect::<Vec<_>>(), ["calendar"]);
}

/// A shortcut made for another machine opens what this one has, and never a
/// page about something it hasn't.
#[test]
fn what_the_machine_lacks_does_not_open() {
    use super::Act;
    use crate::services::machine;
    let mut app = ShellApp::new();
    let open = |app: &mut ShellApp| super::update(&mut app.st, Act::Open(Page::Rog));
    let battery = |app: &mut ShellApp| super::update(&mut app.st, Act::Pop(Pop::Battery));
    // Nobody has said what there is.
    open(&mut app);
    assert_eq!(app.st.notch.page, Some(Page::Rog));
    assert!(!battery(&mut app).is_empty());
    machine::heard("rog", &json!({"available": false}));
    machine::heard("sys", &json!({"battery": null}));
    app.st.notch.pop = None;
    open(&mut app);
    assert_eq!(app.st.notch.page, Some(Page::Widgets));
    assert!(battery(&mut app).is_empty() && app.st.notch.pop.is_none());
    // It comes with one.
    machine::heard("sys", &json!({"battery": {"percent": 50}}));
    assert!(!battery(&mut app).is_empty());
}
