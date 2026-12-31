//! View transitions of the bar, the tray popup and Ajustes: what each one
//! shows, reduced to what picks the transition of a change (`QsShape` does
//! the same for quick settings). The views name their moving parts
//! (`ws-active`, `ws-<id>`, `ind-*`, `tray-item-*`, `settings-*`).

use serde_json::Value;

use super::bar::{json_f64, json_list, json_str};
use super::battery::Battery;
use super::settings::{self, Page};
use super::{notch, tray, wifi_menu, BarPos, State};
use crate::settings as cfg;
use crate::ui::{Effect, Side, Transition};

/// What the bar shows, minus what changes on its own all the time (the
/// clock, the recording time, tooltips): those change without a transition.
#[derive(Clone, Debug, Default, PartialEq)]
struct BarShape {
    /// The bar window and its size factor: another position or size is a
    /// new window, which shows up without a transition.
    window: Option<(&'static str, u32)>,
    /// Workspaces shown (id, has windows, last used app) and the focused one.
    workspaces: Vec<(i64, bool, String)>,
    active: i64,
    /// The one of each monitor, when each has its own.
    monitors: Value,
    /// Volume, mute, network, radio, battery, notifications, keyboard.
    indicators: Vec<Value>,
    battery: Option<(i64, String)>,
    radio_off: bool,
    /// Tray items (the chevron). Its open state flips the chevron at once:
    /// the popup opens in the same frames and a fade there would stutter.
    tray: usize,
    /// Player, status and track.
    media: Vec<Value>,
    mode: String,
    recording: bool,
    /// Modules and options of Ajustes → Barra and Workspaces.
    options: Vec<bool>,
    icon_style: &'static str,
    /// The menu of the notch that is open: the piece it is of lights up.
    menu: (Option<notch::Page>, Option<notch::Pop>),
}

impl BarShape {
    fn of(st: &State, window: Option<&'static str>) -> Self {
        let Some(window) = window else {
            return Self::default();
        };
        let wm = st.topic("wm");
        let active = json_f64(wm, "active") as i64;
        let (count, options, icon_style, factor) = cfg::with(|s| {
            let options = ["clock", "media", "tray", "tools", "indicators", "battery", "power"]
                .iter()
                .map(|m| s.module(m))
                .chain([s.battery_percent(), s.ws_icons(), s.b("workspaces.empty")])
                .collect::<Vec<_>>();
            (s.workspace_count(), options, s.ws_icon_style(), (s.bar_size().factor() * 100.0) as u32)
        });
        let workspaces = json_list(wm, "workspaces")
            .iter()
            .filter_map(|w| {
                let id = json_f64(w, "id") as i64;
                let occupied = json_f64(w, "windows") > 0.0;
                if id > count && id != active && !occupied {
                    return None;
                }
                let top = w
                    .get("top")
                    .and_then(Value::as_u64)
                    .and_then(|i| json_list(w, "apps").get(i as usize))
                    .map(|a| json_str(a, "class").to_owned())
                    .unwrap_or_default();
                Some((id, occupied, top))
            })
            .collect();
        let vol = st.topic("volume");
        let sys = st.topic("sys");
        let net = &sys["network"];
        let notes = st.topic("notifications");
        let kb = st.topic("keyboard");
        let indicators = vec![
            vol["icon"].clone(),
            vol["mute"]["state"].clone(),
            net["icon"].clone(),
            net["style"].clone(),
            notes["icon"].clone(),
            Value::Bool(json_f64(notes, "count") > 0.0),
            kb["short"].clone(),
            kb["caps"].clone(),
        ];
        let p = &st.topic("media")["preferred"];
        let media = vec![
            Value::Bool(!json_list(st.topic("media"), "players").is_empty()),
            p["name"].clone(),
            p["status"].clone(),
            p["artist"].clone(),
            p["title"].clone(),
        ];
        Self {
            window: Some((window, factor)),
            workspaces,
            active,
            monitors: wm["monitors"].clone(),
            indicators,
            battery: Battery::from_sys(sys).map(|b| (b.percent.round() as i64, b.status.to_owned())),
            radio_off: wifi_menu::radio_off(st),
            tray: tray_count(st),
            media,
            mode: json_str(wm, "mode").to_owned(),
            recording: st.topic(crate::services::screenshot::record::TOPIC)["active"].as_bool() == Some(true),
            options,
            icon_style,
            menu: if notch::on() { (notch::page(st), notch::pop(st)) } else { (None, None) },
        }
    }

    /// Everything in the bar crossfades in place; named elements move to
    /// their new place (the focused workspace's ghost slides) and the ones
    /// that come or go fade.
    fn transition(&self, new: &Self) -> Option<Transition> {
        (self.window.is_some() && self.window == new.window && self != new).then(Transition::fade)
    }
}

/// Visible tray items, without building them (this runs on every topic).
fn tray_count(st: &State) -> usize {
    json_list(st.topic("tray"), "items").iter().filter(|i| i["status"] != "Passive").count()
}

/// The tray popup: open, and its items in order.
#[derive(Clone, Debug, Default, PartialEq)]
struct TrayShape {
    open: bool,
    items: Vec<String>,
}

impl TrayShape {
    fn of(st: &State) -> Self {
        let open = st.open.contains(tray::POPUP);
        if !open {
            return Self::default();
        }
        Self { open, items: tray::items(st).into_iter().map(|i| format!("{}{}", i.service, i.path)).collect() }
    }

    fn transition(&self, new: &Self, bar: BarPos) -> Option<Transition> {
        let (toward, away) = toward_bar(bar);
        match (self.open, new.open) {
            (false, true) => Some(Transition::nudge(toward, 16.0).stagger(20)),
            (true, false) => Some(Transition::nudge(away, 16.0).ms(140)),
            // The panel grows or shrinks as a box around the icons.
            (true, true) if self != new => Some(Transition::fade().stagger(20).resize(tray::PANEL)),
            _ => None,
        }
    }
}

/// Ajustes: open, and the page or the search results it shows.
#[derive(Clone, Debug, PartialEq)]
struct SettingsShape {
    open: bool,
    page: Page,
    /// The settings of that page: some depend on others.
    rows: Vec<&'static str>,
    /// What is looked for, and the category it was looked for from.
    query: String,
    section: i64,
    /// A question over it.
    asks: bool,
}

impl Default for SettingsShape {
    fn default() -> Self {
        Self { open: false, page: Page::Section(0), rows: Vec::new(), query: String::new(), section: 0, asks: false }
    }
}

impl SettingsShape {
    fn of(st: &State) -> Self {
        let open = st.open.contains(settings::WINDOW);
        if !open {
            return Self::default();
        }
        let page = settings::page(st);
        let rows = if let Page::Section(i) = page { settings::rows(st, i) } else { Vec::new() };
        Self { open, page, rows, query: settings::query(), section: st.ui(settings::SECTION_KEY), asks: super::settings_p2::modal_open(st) }
    }

    fn transition(&self, new: &Self) -> Option<Transition> {
        match (self.open, new.open) {
            // Centered on the monitor: it rises a little into place, the
            // sidebar and the rows come in one after the other.
            // On glass it is there and comes to be seen: what is behind doesn't move with it.
            (false, true) if crate::theme::is_glass() => Some(Transition::fade()),
            (true, false) if crate::theme::is_glass() => Some(Transition::fade().ms(140)),
            (false, true) => Some(Transition::nudge(Side::Bottom, 16.0).stagger(12)),
            (true, false) => Some(Transition::nudge(Side::Top, 12.0).ms(140)),
            (true, true) => match (&self.page, &new.page) {
                (a, b) if a == b => {
                    // The rows below make room for the new ones, or close up.
                    let t = Transition::fade().stagger(5).through();
                    if self.rows != new.rows { Some(t) } else { (self.asks != new.asks).then(Transition::fade) }
                }
                // Down the sidebar the new page comes from below, up from above.
                (Page::Section(a), Page::Section(b)) => Some(
                    Transition::slide(if settings::nav_place(*b) > settings::nav_place(*a) { Side::Bottom } else { Side::Top })
                        .on(settings::PAGE)
                        .through()
                        .ms(notch::kit::MS),
                ),
                // What is typed finds at once: a fade that starts over with
                // each letter shows the last results until it is over.
                _ if self.query != new.query && self.section == new.section => None,
                // The ones that stay move, the rest fade.
                (Page::Search(_), Page::Search(_)) => Some(Transition::fade().stagger(5).through()),
                _ => Some(Transition::fade().on(settings::PAGE).stagger(5).through()),
            },
            (false, false) => None,
        }
    }
}

/// From the bar's side, and back toward it.
fn toward_bar(bar: BarPos) -> (Side, Side) {
    bar.sides()
}

/// The three shapes as of the last change.
#[derive(Default)]
pub struct Shapes {
    bar: BarShape,
    tray: TrayShape,
    settings: SettingsShape,
    /// The bar on screen, and whether there has been one.
    shown: Option<(&'static str, BarPos)>,
    seen: bool,
}

/// How far a bar goes to leave the screen.
const OUT: f32 = notch::ZONE;

impl Shapes {
    /// With the notch the bar comes out of its edge of the screen, and goes
    /// back into it when it moves to another side or hides. The first one is
    /// just there.
    pub fn swap(&mut self, notch: bool, now: Option<(&'static str, BarPos)>) -> Vec<Effect> {
        let was = std::mem::replace(&mut self.shown, now);
        let first = !self.seen;
        self.seen |= now.is_some();
        if !notch || first || was.map(|w| w.0) == now.map(|w| w.0) {
            return Vec::new();
        }
        let go = |bar: Option<(&str, BarPos)>, side: fn((Side, Side)) -> Side| {
            bar.map(|(window, pos)| Effect::Transition { window: window.into(), transition: Transition::nudge(side(pos.sides()), OUT) })
        };
        go(was, |s| s.1).into_iter().chain(go(now, |s| s.0)).collect()
    }

    /// The transitions of what changed since the last call. `bar` is the
    /// bar's window while it is shown.
    pub fn effects(&mut self, st: &State, bar: Option<&'static str>) -> Vec<Effect> {
        let mut fx = Vec::new();
        let new = BarShape::of(st, bar);
        if new != self.bar {
            let old = std::mem::replace(&mut self.bar, new);
            if let (Some(t), Some((window, _))) = (old.transition(&self.bar), self.bar.window) {
                fx.push(Effect::Transition { window: window.into(), transition: t });
            }
        }
        let new = TrayShape::of(st);
        if new != self.tray {
            let old = std::mem::replace(&mut self.tray, new);
            if let Some(t) = old.transition(&self.tray, st.pos) {
                fx.push(Effect::Transition { window: tray::POPUP.into(), transition: t });
            }
        }
        let new = SettingsShape::of(st);
        if new != self.settings {
            let old = std::mem::replace(&mut self.settings, new);
            if let Some(t) = old.transition(&self.settings) {
                fx.push(Effect::Transition { window: settings::WINDOW.into(), transition: t });
            }
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::{HashMap, HashSet};

    fn state(topics: &[(&'static str, Value)]) -> State {
        State {
            pos: BarPos::Left,
            screen: Default::default(),
            topics: topics.iter().cloned().collect::<HashMap<_, _>>(),
            open: HashSet::new(),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            notch: Default::default(),
            ui: HashMap::new(),
        }
    }

    fn wm(active: i64, ids: &[(i64, i64)]) -> (&'static str, Value) {
        let ws: Vec<Value> = ids.iter().map(|(id, n)| json!({"id": id, "windows": n})).collect();
        ("wm", json!({"workspaces": ws, "active": active}))
    }

    fn transitions(fx: &[Effect]) -> Vec<(String, String)> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Transition { window, transition } => Some((window.clone(), transition.label())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn with_the_notch_the_bar_goes_out_by_its_edge_and_comes_in_by_the_other() {
        let mut shapes = Shapes::default();
        let (top, left) = (Some(("notch_bar", BarPos::Top)), Some(("bar_left", BarPos::Left)));
        let mut swap = |notch, to| transitions(&shapes.swap(notch, to)).into_iter().map(|(w, _)| w).collect::<Vec<_>>();
        assert!(swap(true, None).is_empty());
        assert!(swap(true, top).is_empty(), "the first one is just there");
        assert_eq!(swap(true, left), ["notch_bar", "bar_left"]);
        assert!(swap(true, left).is_empty());
        // Hidden, and back.
        assert_eq!(swap(true, None), ["bar_left"]);
        assert_eq!(swap(true, left), ["bar_left"]);
        // As always without the notch.
        assert!(swap(false, Some(("bar_top", BarPos::Top))).is_empty());
    }

    #[test]
    fn the_bar_crossfades_its_changes_but_not_the_clock_or_a_new_window() {
        let mut shapes = Shapes::default();
        let mut st = state(&[wm(1, &[(1, 1), (2, 0)])]);
        // First look, and the bar window showing up: nothing to animate.
        assert!(shapes.effects(&st, Some("bar_left")).is_empty());
        // Another workspace: the ghost slides (a crossfade with names).
        st.topics.insert("wm", wm(2, &[(1, 1), (2, 0)]).1);
        assert_eq!(transitions(&shapes.effects(&st, Some("bar_left"))), [("bar_left".into(), "fade".into())]);
        // The same again: nothing.
        assert!(shapes.effects(&st, Some("bar_left")).is_empty());
        // The clock ticks and the network rates change: no transition.
        st.topics.insert("sys", json!({"clock": {"hour": "10"}, "network": {"icon": "a", "rx": 1}}));
        let first = shapes.effects(&st, Some("bar_left"));
        assert_eq!(first.len(), 1, "the network icon showed up");
        st.topics.insert("sys", json!({"clock": {"hour": "11"}, "network": {"icon": "a", "rx": 9}}));
        assert!(shapes.effects(&st, Some("bar_left")).is_empty());
        // Battery and volume states animate.
        st.topics.insert("volume", json!({"icon": "x", "mute": {"state": "on"}}));
        assert_eq!(shapes.effects(&st, Some("bar_left")).len(), 1);
        // The bar moved to the top: a new window, no transition.
        assert!(shapes.effects(&st, Some("bar_top")).is_empty());
        // Hidden (fullscreen) and back: no transition either.
        assert!(shapes.effects(&st, None).is_empty());
        assert!(shapes.effects(&st, Some("bar_top")).is_empty());
    }

    #[test]
    fn workspaces_past_the_count_only_matter_with_windows() {
        let st = state(&[wm(1, &[(1, 1), (12, 0)])]);
        let a = BarShape::of(&st, Some("bar_left"));
        assert_eq!(a.workspaces.iter().map(|w| w.0).collect::<Vec<_>>(), [1]);
        let st = state(&[wm(12, &[(1, 1), (12, 0)])]);
        let b = BarShape::of(&st, Some("bar_left"));
        assert_eq!(b.workspaces.iter().map(|w| w.0).collect::<Vec<_>>(), [1, 12]);
    }

    #[test]
    fn settings_pages_slide_by_direction_and_search_fades() {
        let shape = |open, page| SettingsShape { open, page, ..Default::default() };
        let closed = SettingsShape::default();
        let bar = shape(true, Page::Section(0));
        let display = shape(true, Page::Section(3));
        let found = shape(true, Page::Search(vec!["theme"]));
        let label = |a: &SettingsShape, b: &SettingsShape| a.transition(b).map(|t| t.label());
        assert_eq!(label(&closed, &bar).as_deref(), Some("nudge-from-bottom-16"));
        assert_eq!(label(&bar, &closed).as_deref(), Some("nudge-from-top-12"));
        assert_eq!(label(&bar, &display).as_deref(), Some("slide-from-bottom@settings-page"));
        assert_eq!(label(&display, &bar).as_deref(), Some("slide-from-top@settings-page"));
        assert_eq!(label(&bar, &found).as_deref(), Some("fade@settings-page"));
        assert_eq!(label(&found, &shape(true, Page::Search(vec![]))).as_deref(), Some("fade"));
        assert_eq!(label(&found, &found.clone()), None);
        // On the same page: a row that depends on another one, a question.
        assert_eq!(label(&bar, &SettingsShape { rows: vec!["theme"], ..bar.clone() }).as_deref(), Some("fade"));
        assert_eq!(label(&bar, &SettingsShape { asks: true, ..bar.clone() }).as_deref(), Some("fade"));
        // One page is never read over the other.
        assert!(bar.transition(&display).unwrap().through && bar.transition(&found).unwrap().through);
        // The rows come in one after the other.
        assert_eq!(closed.transition(&bar).unwrap().stagger_ms, 12);
    }

    /// Transition names in document order.
    fn names(el: &crate::ui::Element<super::super::Msg>, out: &mut Vec<String>) {
        use crate::ui::Kind;
        if !el.visible {
            return;
        }
        if let Some(n) = &el.transition {
            out.push(n.to_string());
        }
        match &el.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| names(c, out)),
            Kind::CenterBox { start, center, end, .. } => {
                [start, center, end].into_iter().flatten().for_each(|c| names(c, out))
            }
            Kind::Scroll { child, .. } => names(child, out),
            Kind::Ring { child: Some(c), .. } => names(c, out),
            _ => {}
        }
    }

    fn unique(el: &crate::ui::Element<super::super::Msg>) -> Vec<String> {
        let mut out = Vec::new();
        names(el, &mut out);
        let mut sorted = out.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), out.len(), "repeated names: {out:?}");
        out
    }

    fn busy_bar() -> State {
        let mut st = state(&[
            wm(3, &[(1, 2), (2, 0), (3, 1)]),
            ("volume", json!({"icon": "", "level": 40, "mute": {"state": "on", "icon": ""}})),
            ("sys", json!({"network": {"icon": "", "style": "high", "label": "Casa"},
                           "battery": {"percent": 64, "status": "Discharging"}})),
            ("notifications", json!({"count": 2, "icon": ""})),
            ("media", json!({"players": [{"name": "spotify"}], "preferred": {"name": "spotify", "status": "Playing",
                             "icon": "", "artist": "Air", "title": "Kelly", "canPlay": true}})),
        ]);
        st.topics.insert("tray", json!({"items": [{"id": "a", "service": ":1.4", "path": "/StatusNotifierItem",
            "title": "A", "status": "Active", "icon": {"name": "bluetooth"}}]}));
        st
    }

    #[test]
    fn bar_parts_have_one_name_each() {
        let st = busy_bar();
        for bar in [super::super::bar::vertical(&st), super::super::bar::horizontal(&st)] {
            let n = unique(&bar);
            // The focused workspace's ghost, inside its button.
            let ghost = n.iter().position(|x| x == "ws-active").unwrap();
            assert_eq!(n[ghost - 1], "ws-3", "{n:?}");
            for want in ["ws-1", "ws-2", "bar-clock", "bar-tray", "ind-mute", "ind-vol", "ind-net", "ind-bat", "ind-notes", "bar-gear"] {
                assert!(n.iter().any(|x| x == want), "{want} in {n:?}");
            }
        }
        let n = unique(&super::super::bar::vertical(&st));
        assert!(n.iter().any(|x| x == "bar-media"));
    }

    #[test]
    fn settings_parts_have_one_name_each() {
        let mut st = state(&[]);
        st.open.insert(settings::WINDOW);
        st.ui.insert(settings::SECTION_KEY, 2);
        let n = unique(&settings::view(&st));
        assert!(n.contains(&settings::PAGE.to_string()));
        assert!(n.contains(&"settings-nav-hl".to_string()));
        assert!(n.contains(&"settings-row-anim_enabled".to_string()));
        // Ventanas is only on GNOME, and Temas is of the notch.
        assert_eq!(n.iter().filter(|x| x.starts_with("settings-nav-") && *x != "settings-nav-hl").count(), settings::SECTIONS.len() - 3);
        settings::set_query("tema".into());
        let found = unique(&settings::view(&st));
        settings::reset_ui();
        // Searching: no highlight, rows and the category headers.
        assert!(!found.contains(&"settings-nav-hl".to_string()));
        assert!(found.iter().any(|x| x.starts_with("settings-hdr-")));
        assert!(found.contains(&"settings-row-theme".to_string()));
    }

    /// Review frames of the bar, the tray popup and Ajustes transitions:
    /// `target/vt-bar/*.png`. Changes the global theme:
    /// `scripts/dev/cargo-prueba test --release --lib bar_motion::tests::review -- --ignored`.
    #[test]
    #[ignore = "changes the global theme and writes review PNGs"]
    fn review_frames() {
        use crate::theme::{self, Theme};
        use crate::ui::transition::preview;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/vt-bar");
        std::fs::create_dir_all(&out).unwrap();
        theme::set(Theme::Dark);
        let ms = [0, 25, 50, 80, 120, 200];
        let save = |name: &str, frames: Vec<tiny_skia::Pixmap>| {
            for (pm, m) in frames.iter().zip(ms) {
                pm.save_png(out.join(format!("{name}-{m:03}.png"))).unwrap();
            }
        };
        let mut st = busy_bar();
        let bar = |st: &State| super::super::bar::vertical(st);
        let old = bar(&st);
        st.topics.insert("wm", wm(1, &[(1, 2), (2, 0), (3, 1)]).1);
        save("ws-3-to-1", preview(Some(&old), &bar(&st), 60, 900, &Transition::fade(), false, &ms));
        let old = bar(&st);
        st.topics.insert("wm", wm(7, &[(1, 2), (2, 0), (3, 1), (7, 0)]).1);
        crate::settings::install({
            let mut s = crate::settings::Settings::builtin();
            s.set("workspaces.count", crate::settings::Val::Int(4)).unwrap();
            s
        });
        save("ws-1-to-7", preview(Some(&old), &bar(&st), 60, 900, &Transition::fade(), false, &ms));
        let old = bar(&st);
        st.topics.insert("volume", json!({"icon": "", "level": 40, "mute": {"state": "off"}}));
        st.topics.get_mut("sys").unwrap()["battery"]["status"] = json!("Charging");
        save("indicators", preview(Some(&old), &bar(&st), 60, 900, &Transition::fade(), false, &ms));
        let old = bar(&st);
        st.topics.insert("media", json!({"players": [], "preferred": {}}));
        save("media-out", preview(Some(&old), &bar(&st), 60, 900, &Transition::fade(), false, &ms));
        crate::settings::install(crate::settings::Settings::builtin());
        // The tray popup gets a second icon: the panel grows as a box.
        let mut st = busy_bar();
        st.open.insert(tray::POPUP);
        let screen = crate::ui::Screen { width: 600, height: 900 };
        let one = tray::popup(&st, screen);
        st.topics.get_mut("tray").unwrap()["items"].as_array_mut().unwrap().push(json!({"id": "b", "service": ":1.5",
            "path": "/StatusNotifierItem", "title": "B", "status": "Active", "icon": {"name": "network-wireless"}}));
        let two = tray::popup(&st, screen);
        let t = TrayShape::of(&st).transition(&TrayShape { items: vec![], ..TrayShape::of(&st) }, BarPos::Left);
        save("tray-grow", preview(Some(&one), &two, 600, 900, &t.unwrap(), false, &ms));
        // Ajustes: a page down the list, then a search.
        let mut st = state(&[]);
        st.open.insert(settings::WINDOW);
        let page0 = settings::view(&st);
        st.ui.insert(settings::SECTION_KEY, 3);
        let page3 = settings::view(&st);
        let t = Transition::slide(Side::Bottom).on(settings::PAGE).through();
        save("settings-page", preview(Some(&page0), &page3, 1240, 720, &t, false, &ms));
        // A second page change 60 ms into the first: the sidebar stays.
        st.ui.insert(settings::SECTION_KEY, 5);
        let page5 = settings::view(&st);
        let frames = crate::ui::transition::preview_interrupted(&page0, &page3, &page5, 1240, 720, &t, false, 60, &ms);
        for (pm, m) in frames.iter().zip(std::iter::once(-1).chain(ms.iter().map(|&m| m as i64))) {
            pm.save_png(out.join(format!("settings-double-{m:03}.png"))).unwrap();
        }
        st.ui.insert(settings::SECTION_KEY, 3);
        settings::set_query("theme".into());
        let found = settings::view(&st);
        settings::reset_ui();
        save("settings-search", preview(Some(&page3), &found, 1240, 720, &Transition::fade().stagger(5), false, &ms));
        save("settings-open", preview(None, &page0, 1240, 720, &Transition::nudge(Side::Bottom, 16.0).stagger(12), true, &ms));
        theme::set(Theme::Light);
    }

    #[test]
    fn the_tray_popup_comes_out_of_the_bar() {
        let open = |items: &[&str]| TrayShape { open: true, items: items.iter().map(|s| s.to_string()).collect() };
        let closed = TrayShape::default();
        let label = |a: &TrayShape, b: &TrayShape, pos| a.transition(b, pos).map(|t| t.label());
        assert_eq!(label(&closed, &open(&["a"]), BarPos::Left).as_deref(), Some("nudge-from-left-16"));
        assert_eq!(label(&closed, &open(&["a"]), BarPos::Top).as_deref(), Some("nudge-from-top-16"));
        assert_eq!(label(&open(&["a"]), &closed, BarPos::Left).as_deref(), Some("nudge-from-right-16"));
        assert_eq!(label(&open(&["a"]), &open(&["a", "b"]), BarPos::Left).as_deref(), Some("fade"));
        let grow = open(&["a"]).transition(&open(&["a", "b"]), BarPos::Left).unwrap();
        assert_eq!(grow.resize.iter().map(|k| &**k).collect::<Vec<_>>(), [tray::PANEL]);
        assert_eq!(label(&open(&["a"]), &open(&["a"]), BarPos::Left), None);
    }
}
