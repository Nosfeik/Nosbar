//! Which icons move, and when, in the real views (`ui::icon_motion`): the
//! pointer going by sets off none but the few that hint, a click one, and a
//! change of what it stands for one.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::json;

use super::notch::{self, scales};
use super::{settings, BarPos, Msg, ShellApp};
use crate::ui::icon_motion::{controls, played, set_when, When};
use crate::ui::state::{Path, ViewState};
use crate::ui::transition::{self, Motion};
use crate::ui::{element_at, tween, App, Element, Screen};

/// The ones whose movement shows what the click will do: what is thrown away,
/// begun again or turned off.
const HINT: [&str; 5] = ["notch-rec-discard", "notch-rec-restart", "notch_power_poweroff", "notch_power_reboot", "notes-clear"];

const SCREEN: Screen = Screen { width: 1920, height: 1200 };

/// A window as the engine has it: the pointer, the clicks and each view.
struct Window<'a> {
    app: &'a mut ShellApp,
    name: &'static str,
    vs: ViewState,
    tree: Element<Msg>,
    now: Instant,
}
impl<'a> Window<'a> {
    fn new(app: &'a mut ShellApp, name: &'static str) -> Self {
        let now = Instant::now();
        transition::set_now(Some(now));
        let mut w = Self { tree: App::view(app, name, SCREEN), app, name, vs: ViewState::default(), now };
        w.vs.view_icons(&w.tree);
        w
    }
    fn view(&mut self) {
        self.tree = App::view(self.app, self.name, SCREEN);
        self.vs.view_icons(&self.tree);
    }
    /// Some frames, with the views that what glides asks for.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 16 {
            self.now += Duration::from_millis(16);
            transition::set_now(Some(self.now));
            self.vs.icons.step();
            self.view();
        }
    }
    fn over(&mut self, path: Option<Path>) {
        self.vs.hover = path;
        self.vs.look_at_icons(&self.tree);
    }
    fn all(&self) -> Vec<(String, Path, Vec<String>)> {
        controls(&self.tree)
    }
    fn click(&mut self, path: &Path) {
        let msg = element_at(&self.tree, path).unwrap().on_click.clone().unwrap();
        self.vs.icons.used(&self.tree, path);
        let _ = App::update(self.app, msg);
        self.view();
    }
}
fn end() {
    transition::set_now(None);
    transition::set_motion(Motion::Full);
    set_when(When::Used);
    played();
}

/// The pointer over every control of every surface.
#[test]
fn the_pointer_sets_off_only_the_ones_that_hint() {
    let mut all: BTreeMap<Rule, BTreeSet<String>> = BTreeMap::new();
    let mut see = |app: &ShellApp, window: &str, (w, h): (f32, f32)| {
        let el = tween::at_rest(|| App::view(app, window, Screen { width: w as u32, height: h as u32 }));
        transition::set_motion(Motion::Full);
        for (name, path, _) in controls(&el) {
            for (which, when) in [(Rule::Now, When::Used), (Rule::Before, When::Hover)] {
                set_when(when);
                played();
                ViewState { hover: Some(path.clone()), ..Default::default() }.look_at_icons(&el);
                if !played().is_empty() {
                    all.entry(which).or_default().insert(name.clone());
                }
            }
        }
        transition::set_motion(Motion::Off);
    };
    scales::each(|_, app, window, size| see(app, window, size));
    scales::inside(|_, app, window| see(app, window, (1920.0, 1200.0)));
    end();
    assert_eq!(all[&Rule::Now].iter().map(String::as_str).collect::<Vec<_>>(), HINT);
    println!("under the pointer: {} before", all[&Rule::Before].len());
    assert!(all[&Rule::Before].len() > 60, "{:?}", all[&Rule::Before]);
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    Now,
    Before,
}

/// One click on each icon of the bar, on each tile and on each category.
#[test]
fn a_click_sets_off_one() {
    for pos in [BarPos::Left, BarPos::Top] {
        let bar = if pos == BarPos::Top { notch::BAR } else { pos.window() };
        for (window, prefix, least) in [(bar, if pos == BarPos::Top { "notch-pill-" } else { "side/" }, 6), (notch::NOTCH, "widgets-", 6), (settings::WINDOW, "settings_nav_", 10)] {
            let open = |app: &mut ShellApp| {
                *app = scales::sample(pos);
                if window != bar {
                    app.st.open = [window].into();
                }
                app.st.notch.page = (window == notch::NOTCH).then_some(notch::Page::Widgets);
            };
            let mut app = ShellApp::new();
            open(&mut app);
            let names: Vec<String> = Window::new(&mut app, window).all().into_iter().map(|c| c.0).filter(|n| n.starts_with(prefix)).collect();
            assert!(names.len() >= least, "{window}: {names:?}");
            for name in names {
                open(&mut app);
                let mut w = Window::new(&mut app, window);
                w.run(1000);
                played();
                let path = w.all().into_iter().find(|c| c.0 == name).unwrap().1;
                w.over(Some(path.clone()));
                w.run(200);
                assert!(played().is_empty(), "{window} {name}: under the pointer");
                w.click(&path);
                w.over(None);
                w.run(100);
                w.over(Some(path));
                w.run(1500);
                let all = played();
                assert!(all.len() == 1 && all[0].0 == "click", "{window} {name}: {all:?}");
                assert!(!w.vs.icons.moving(), "{window} {name}");
                end();
            }
        }
    }
    scales::done();
}

/// Nobody touches it, and something is different.
#[test]
fn a_change_sets_off_one() {
    for pos in [BarPos::Left, BarPos::Top] {
        let bar = if pos == BarPos::Top { notch::BAR } else { pos.window() };
        let wifi = |on: bool, connecting: bool| json!({"available": true, "enabled": on, "connecting": connecting, "networks": []});
        let battery = |charging: bool| json!({"network": {"type": "wifi", "style": "high", "ssid": "a"}, "clock": {"hour": "10", "minutes": "00"},
            "battery": {"percent": 60, "status": if charging { "Charging" } else { "Discharging" }}});
        let notes = |n: usize| json!({"count": n, "notifications": [], "popups": [], "dnd": {"enabled": false, "active": false}});
        let sound = |muted: bool| json!({"level": 40.0, "muted": muted, "output": {"kind": "speakers", "name": "a", "id": "a"}, "mute": {"level": 1}});
        for (what, topic, from, to) in [
            ("the Wi-Fi goes off", "wifi", wifi(true, false), wifi(false, false)),
            ("a notice comes", "notifications", notes(1), notes(2)),
            ("the sound is muted", "volume", sound(false), sound(true)),
            ("the charger goes in", "sys", battery(false), battery(true)),
        ] {
            let mut app = scales::sample(pos);
            let _ = App::on_topic(&mut app, "sys", &battery(false));
            let _ = App::on_topic(&mut app, topic, &from);
            let mut w = Window::new(&mut app, bar);
            w.run(600);
            let _ = App::on_topic(w.app, topic, &from);
            w.run(300);
            assert_eq!(played(), [], "{pos:?}: before {what}");
            let _ = App::on_topic(w.app, topic, &to);
            w.run(1500);
            let all = played();
            assert!(all.len() == 1 && all[0].0 == "change", "{pos:?}, {what}: {all:?}");
            assert!(!w.vs.icons.moving());
            // It says the same again: nothing.
            let _ = App::on_topic(w.app, topic, &to);
            w.run(300);
            assert_eq!(played(), []);
            end();
        }
    }
    scales::done();
}

/// Every icon with a movement that is in something to press, by surface.
#[test]
#[ignore = "prints which icons move, and where"]
fn which_icons_move() {
    let mut all: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut see = |what: &str, app: &ShellApp, window: &str, (w, h): (f32, f32)| {
        let el = tween::at_rest(|| App::view(app, window, Screen { width: w as u32, height: h as u32 }));
        for (name, _, icons) in controls(&el) {
            all.entry(format!("{window}/{what}")).or_default().insert(name, icons.join(" "));
        }
    };
    scales::each(|name, app, window, size| see(name.splitn(3, ' ').nth(2).unwrap_or(name), app, window, size));
    scales::inside(|what, app, window| see(what, app, window, (1920.0, 1200.0)));
    for (what, icons) in &all {
        println!("# {what}: {}", icons.len());
        icons.iter().for_each(|(name, icons)| println!("    {name} = {icons}"));
    }
}
