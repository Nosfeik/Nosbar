use std::sync::Arc;

use super::*;
use crate::services::hypr;
use crate::services::hypr::dock::Mon;
use crate::settings::Settings;
use crate::views::ShellApp;

const SCREEN: Screen = Screen { width: 1920, height: 1200 };

fn app(id: &str, windows: usize) -> App {
    let win = |n: usize| Win { address: n as u64 + 1, pid: 40, recent: 9 - n as u64, workspace: "1".into(), ..Win::default() };
    App { id: format!("{id}.desktop"), name: id.into(), icon: None, windows: (0..windows).map(win).collect() }
}

/// A session with our dock, these settings and these apps; the first `pins`
/// of them pinned.
struct Session(#[expect(dead_code, reason = "until it is dropped")] crate::session::Pretend, ShellApp);

fn session(set: &[(&str, &str)], apps: Vec<App>, pins: usize, windows: Vec<[f32; 4]>) -> Session {
    let as_hypr = crate::session::pretend(crate::session::Wm::Hyprland);
    hypr::pretend(&["dock"]);
    let mut s = Settings::builtin();
    let names: Vec<String> = apps.iter().take(pins).map(|a| a.id.clone()).collect();
    for (k, v) in [("notch.enabled", "on"), ("dock.icon_size", "28"), ("dock.pinned", &*service::said(&names))].iter().chain(set) {
        s.set_cli(k, v).unwrap();
    }
    cfg::install(s);
    let mon = |name: &str, windows| Mon { name: name.into(), at: (0.0, 0.0), size: (1920.0, 1200.0), windows };
    let b = Board { apps, monitors: vec![mon("eDP-1", windows), mon("HDMI-A-1", vec![])], primary: "eDP-1".into(), ..Board::default() };
    service::PRETEND.set(Some(Arc::new(b)));
    let mut app = ShellApp::new();
    app.st.pos = BarPos::Top;
    Session(as_hypr, app)
}

fn five() -> Vec<App> {
    ["files", "kitty", "calc", "text", "settings", "zenity"].iter().map(|n| app(n, 1)).collect()
}

/// The numbers were read from Dash to Dock wearing the notch's shape, in a
/// GNOME of its own with these apps.
#[test]
fn it_measures_what_gnomes_does() {
    let s = session(&[], five(), 5, vec![]);
    let p = plan(&s.1.st, &service::board(), SCREEN, None);
    assert_eq!((p.len, p.deep, p.start), (390.0, 64.0, 765.0));
    let at: Vec<f32> = p.cells.iter().map(|c| c.at).collect();
    assert_eq!(at, [18.0, 60.0, 67.0, 111.0, 155.0, 199.0, 243.0, 289.0, 296.0, 340.0]);
    // From one end to the other the icons stay in the middle and the buttons
    // go to the ends.
    drop(s);
    let s = session(&[("dock.length", "edge")], five(), 5, vec![]);
    let p = plan(&s.1.st, &service::board(), SCREEN, None);
    assert_eq!((p.len, p.start, p.cells[2].at + p.start), (1834.0, 43.0, 832.0));
    assert_eq!(p.cells.last().map(|c| c.at + c.long), Some(1824.0));
}

#[test]
fn many_icons_shrink_until_they_fit() {
    let many: Vec<App> = (0..40).map(|n| app(&format!("a{n}"), 1)).collect();
    for (pos, length) in [("top", "icons"), ("left", "icons"), ("top", "edge"), ("left", "edge")] {
        let mut s = session(&[("dock.icon_size", "80"), ("dock.length", length)], many.clone(), 3, vec![]);
        s.1.st.pos = BarPos::parse(pos).unwrap();
        let p = plan(&s.1.st, &service::board(), SCREEN, None);
        assert!(p.icon < 80.0 && (p.icon - 80.0) % 4.0 == 0.0, "{}", p.icon);
        let edge = if pos == "top" { 1920.0 } else { 1200.0 };
        assert!(p.icon == SMALLEST || p.start >= 43.0 && p.start + p.len <= edge - 42.0, "{pos} {length} {p:?}");
        assert!(p.icon == SMALLEST || !tight(&p));
        // What it keeps from the windows is what it takes, not what was asked.
        assert_eq!(depth(&s.1.st, &service::board(), "eDP-1"), deep(p.icon));
    }
}

#[test]
fn it_hides_as_it_is_told_and_comes_when_called() {
    let there = |s: &Session| (shown(&s.1.st, &service::board(), "eDP-1"), room(&s.1.st, Side::Bottom, "eDP-1"));
    let s = session(&[("dock.hide", "never")], five(), 2, vec![[0.0; 4]]);
    assert_eq!(room(&s.1.st, Side::Bottom, "HDMI-A-1"), 64.0, "on every monitor");
    drop(s);
    let s = session(&[("dock.hide", "never"), ("dock.outputs", "off")], five(), 2, vec![[0.0; 4]]);
    assert_eq!(there(&s), (true, 64.0));
    assert_eq!((room(&s.1.st, Side::Right, "eDP-1"), room(&s.1.st, Side::Bottom, "HDMI-A-1")), (0.0, 0.0), "its edge, its monitor");
    drop(s);

    let mut s = session(&[("dock.hide", "always")], five(), 2, vec![]);
    assert_eq!(there(&s), (false, 0.0));
    command(&mut s.1.st, &["push", "eDP-1"]).unwrap();
    assert_eq!(there(&s), (true, 64.0));
    // The pointer got to it, and left.
    update(&mut s.1.st, Act::Hover("eDP-1".into(), true));
    command(&mut s.1.st, &["leave", "eDP-1"]).unwrap();
    assert!(there(&s).0, "it is on it");
    update(&mut s.1.st, Act::Hover("eDP-1".into(), false));
    assert!(there(&s).0, "a moment more");
    update(&mut s.1.st, Act::Timer(LEAVE));
    assert!(!there(&s).0);
    // Its menu holds it.
    update(&mut s.1.st, Act::Hover("eDP-1".into(), true));
    update(&mut s.1.st, Act::Menu("kitty.desktop".into(), "eDP-1".into(), 900.0));
    update(&mut s.1.st, Act::Hover("eDP-1".into(), false));
    update(&mut s.1.st, Act::Timer(LEAVE));
    assert!(there(&s).0 && windows(&s.1.st, true).len() == 2);
    key(&mut s.1.st, MENU, None);
    update(&mut s.1.st, Act::Timer(LEAVE));
    assert!(!there(&s).0 && windows(&s.1.st, true).len() == 1);
    drop(s);

    // One that goes to another edge with the pointer on it is not told that it left.
    let mut s = session(&[("dock.hide", "always")], five(), 2, vec![]);
    update(&mut s.1.st, Act::Hover("eDP-1".into(), true));
    assert!(there(&s).0);
    s.1.st.pos = BarPos::Left;
    assert!(!there(&s).0);
    drop(s);

    // When in the way: only a window where it goes.
    for (r, hides) in [([0.0, 60.0, 1920.0, 1130.0], true), ([0.0, 60.0, 400.0, 1130.0], false), ([0.0, 60.0, 1920.0, 1000.0], false)] {
        let s = session(&[("dock.hide", "covered")], five(), 2, vec![r]);
        assert_eq!(there(&s).0, !hides, "{r:?}");
    }
    // Off there is none.
    let s = session(&[("dock.enabled", "off"), ("dock.hide", "never")], five(), 2, vec![]);
    assert!(windows(&s.1.st, true).is_empty() && room(&s.1.st, Side::Bottom, "eDP-1") == 0.0);
}

#[test]
fn its_button_gives_back_how_it_hid() {
    let mut s = session(&[("dock.hide", "covered")], five(), 2, vec![]);
    let said = |m: Vec<Msg>| match &m[..] {
        [Msg::Setting("dock.hide", Val::Str(v))] => v.clone(),
        other => panic!("{other:?}"),
    };
    let to = said(update(&mut s.1.st, Act::Pin));
    assert_eq!(to, "never");
    let mut now = cfg::current();
    now.set("dock.hide", Val::Str(to)).unwrap();
    cfg::install(now);
    assert!(command(&mut s.1.st, &["pin", "on"]).unwrap().is_empty(), "it is");
    assert_eq!(said(update(&mut s.1.st, Act::Pin)), "covered");
}

fn carried(s: &mut Session, id: &str, to: (f32, f32)) -> Option<Vec<String>> {
    s.1.st.notch.own_dock.carry = Some(Carry { id: format!("{id}.desktop"), output: "eDP-1".into(), lifted: true, pressed: (0.0, 0.0), at: to });
    landing(&s.1.st, &service::board(), SCREEN).map(|all| all.iter().map(|i| i.trim_end_matches(".desktop").to_owned()).collect())
}

#[test]
fn an_icon_lands_where_it_is_let_go() {
    let mut s = session(&[], five(), 3, vec![]);
    let p = plan(&s.1.st, &service::board(), SCREEN, None);
    let middle = |n: usize| p.start + p.cells[2 + n].at + 20.0;
    let low = THICK - 30.0;
    let v = |all: &[&str]| Some(all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    assert_eq!(carried(&mut s, "files", (middle(1) + 5.0, low)), v(&["kitty", "files", "calc"]));
    assert_eq!(carried(&mut s, "calc", (middle(0) - 5.0, low)), v(&["calc", "files", "kitty"]));
    // Past the pinned ones it is the last one.
    assert_eq!(carried(&mut s, "files", (middle(4), low)), v(&["kitty", "calc", "files"]));
    // One that is only open is pinned there, or stays as it is among the others.
    assert_eq!(carried(&mut s, "text", (middle(1) - 5.0, low)), v(&["files", "text", "kitty", "calc"]));
    assert_eq!(carried(&mut s, "text", (p.start + p.len - 60.0, low)), None);
    // Far from the dock nothing happens.
    assert_eq!(carried(&mut s, "files", (middle(1) + 5.0, -200.0)), None);
}

#[test]
fn the_windows_of_an_app_take_turns() {
    let mut a = app("kitty", 3);
    assert_eq!(latest(&a).map(|w| w.address), Some(3), "the last one with the focus");
    a.windows[2].away = true;
    assert_eq!(latest(&a).map(|w| w.address), Some(2), "before the ones put away");
    assert_eq!(next(&a, false).map(|w| w.address), None);
    a.windows[2].focused = true;
    assert_eq!((next(&a, false).map(|w| w.address), next(&a, true).map(|w| w.address)), (Some(1), Some(2)));
    assert_eq!(next(&App { windows: vec![Win { focused: true, ..Win::default() }], ..App::default() }, false), None, "alone");
}

#[test]
fn a_click_on_the_dock_ends_the_menu() {
    let mut s = session(&[("dock.hide", "never")], five(), 5, vec![]);
    let menu = |id: &str| Act::Menu(format!("{id}.desktop"), "eDP-1".into(), 900.0);
    let press = |id: &str| Act::Drag(format!("{id}.desktop"), "eDP-1".into(), Drag { phase: DragPhase::Start, x: 0.5, y: 0.5, at: (900.0, 100.0) });
    let up = |s: &Session| s.1.st.notch.own_dock.menu.is_some();
    // Of the same icon: that is all it does.
    update(&mut s.1.st, menu("text"));
    assert!(up(&s));
    update(&mut s.1.st, press("text"));
    assert!(!up(&s) && s.1.st.notch.own_dock.spent);
    // The right button again closes it, on another one it moves.
    update(&mut s.1.st, menu("text"));
    update(&mut s.1.st, menu("kitty"));
    assert!(up(&s));
    update(&mut s.1.st, menu("kitty"));
    assert!(!up(&s));
    for a in [Act::Pin, Act::Launcher] {
        update(&mut s.1.st, menu("kitty"));
        update(&mut s.1.st, a);
        assert!(!up(&s));
    }
}

/// A click out of it, or Escape, closes its window in that same turn: with nobody told, it was
/// an empty one until something else happened.
#[test]
fn a_click_out_of_the_menu_closes_it() {
    let mut s = session(&[("dock.hide", "never")], five(), 5, vec![]);
    for escape in [false, true] {
        update(&mut s.1.st, Act::Menu("text.desktop".into(), "eDP-1".into(), 900.0));
        let fx = if escape { crate::ui::App::on_key(&mut s.1, MENU, KeyPress::Escape) } else { crate::ui::App::on_outside_click(&mut s.1, MENU) };
        assert!(s.1.st.notch.own_dock.menu.is_none() && fx.iter().any(|f| matches!(f, ui::Effect::WindowsChanged)), "{escape}");
    }
}

#[test]
fn the_menu_comes_over_its_icon_and_inside_the_screen() {
    for (pos, side) in [("top", Side::Bottom), ("left", Side::Right), ("right", Side::Left)] {
        for middle in [20.0, 600.0, 1190.0] {
            let mut s = session(&[("dock.hide", "never")], vec![app("a program with quite a long name for a menu", 3), app("b", 1)], 1, vec![]);
            s.1.st.pos = BarPos::parse(pos).unwrap();
            for id in ["a program with quite a long name for a menu.desktop", "b.desktop"] {
                update(&mut s.1.st, Act::Menu(id.into(), "eDP-1".into(), middle));
                let el = view(&s.1.st, MENU, SCREEN).unwrap();
                assert_eq!(ui::unsound(&el, 1920.0, 1200.0), None, "{pos} {id}");
                let (x, y, w, h) = ui::locate(&el, 1920.0, 1200.0, "dock/menu").unwrap();
                assert!((218.0..=340.0).contains(&w) && x >= 8.0 && y >= 8.0 && x + w <= 1912.0 && y + h <= 1192.0, "{pos} {id} {:?}", (x, y, w, h));
                // Out of the dock, with nothing between the two.
                let gap = match side {
                    Side::Bottom => 1200.0 - 64.0 - y - h,
                    Side::Right => 1920.0 - 64.0 - x - w,
                    _ => x - 64.0,
                };
                assert_eq!(gap, 0.0, "{pos}");
                // Which is black along it and past it, and its icons stay.
                let along = |r: (f32, f32, f32, f32)| if flat(side) { (r.0, r.0 + r.2) } else { (r.1, r.1 + r.3) };
                let (dw, dh) = if flat(side) { (1920.0, thick(side)) } else { (thick(side), 1200.0) };
                let find = |s: &Session, key: &str| along(ui::locate(&tween::at_rest(|| view(&s.1.st, WINDOW, SCREEN)).unwrap(), dw, dh, key).unwrap());
                let (menu, dock, icon) = (along((x, y, w, h)), find(&s, "dock/box"), find(&s, "dock/pin"));
                let (from, room) = span(&s.1.st, side, SCREEN);
                assert!(dock.0 <= (menu.0 - 40.0).max(from) && dock.1 >= (menu.1 + 40.0).min(from + room), "{pos} {middle}: {dock:?} for {menu:?}");
                s.1.st.notch.own_dock.menu = None;
                assert_eq!(find(&s, "dock/pin"), icon, "{pos} {middle}");
            }
        }
    }
}

/// The dock is as long as it was for a menu in the middle of it, longer for one
/// near its end, and up to the corner of the screen for one there: out of sight,
/// but never under the bar.
#[test]
fn the_dock_is_black_past_its_menu() {
    let edge = (0.0, 1920.0);
    let past = |span, dock, menu| beyond(span, 1920.0, dock, menu);
    assert_eq!(past(edge, (600.0, 1300.0), (850.0, 1070.0)), [0.0, 0.0]);
    assert_eq!(past(edge, (600.0, 1300.0), (590.0, 810.0)), [50.0, 0.0]);
    assert_eq!(past(edge, (850.0, 1070.0), (820.0, 1100.0)), [70.0, 70.0]);
    assert_eq!(past(edge, (43.0, 1877.0), (32.0, 252.0)), [43.0 + 44.0, 0.0]);
    // A bar of 44 at its start, or at its end.
    assert_eq!(past((44.0, 1876.0), (87.0, 1877.0), (76.0, 296.0)), [43.0, 0.0]);
    assert_eq!(past((0.0, 1876.0), (43.0, 1833.0), (1624.0, 1844.0)), [0.0, 43.0]);
}

/// The click rule of the menus, at any scale; and a list longer than the
/// screen ends on it, and scrolls.
#[test]
fn what_the_menu_has_is_easy_to_press() {
    use super::menu::Pick;
    let window = |s: &Session, w: u32, h: u32| {
        let screen = Screen { width: w, height: h };
        for scale in [1.0].into_iter().chain(ui::fit::SCALES) {
            let small = crate::views::focus::clicks::small(|| tween::at_rest(|| view(&s.1.st, MENU, screen)).unwrap(), (w as f32, h as f32), scale);
            assert_eq!(small, vec![], "at {scale}");
        }
        ui::locate(&view(&s.1.st, MENU, screen).unwrap(), w as f32, h as f32, "dock/menu").unwrap()
    };
    for pos in ["top", "left"] {
        let mut s = session(&[("dock.hide", "never")], vec![app("a", 3)], 1, vec![]);
        s.1.st.pos = BarPos::parse(pos).unwrap();
        update(&mut s.1.st, Act::Menu("a.desktop".into(), "eDP-1".into(), 600.0));
        let whole = window(&s, 1920, 1200);
        let less = window(&s, 1920, 200);
        assert!(less.3 < whole.3 && less.1 >= 8.0 && less.1 + less.3 <= 192.0, "{pos}: {less:?} of {whole:?}");
        update(&mut s.1.st, Act::Pick(Pick::Windows(true)));
        window(&s, 1920, 1200);
    }
}

#[test]
fn it_is_drawn_whole_on_each_edge() {
    for (pos, place, edge) in [("top", "auto", Side::Bottom), ("left", "auto", Side::Right), ("top", "right", Side::Right), ("left", "bottom", Side::Bottom), ("right", "auto", Side::Left)] {
        let mut s = session(&[("dock.hide", "never"), ("dock.position", place)], five(), 5, vec![]);
        s.1.st.pos = BarPos::parse(pos).unwrap();
        let side = side(&s.1.st);
        assert_eq!(side, edge, "{pos} {place}");
        let el = tween::at_rest(|| view(&s.1.st, WINDOW, SCREEN)).unwrap();
        let (w, h) = if flat(side) { (1920.0, thick(side)) } else { (thick(side), 1200.0) };
        assert_eq!(ui::unsound(&el, w, h), None, "{pos} {place}");
        let r = ui::locate(&el, w, h, "dock/box").unwrap();
        let (along, across) = if flat(side) { ((r.0, r.2), (r.1, r.3)) } else { ((r.1, r.3), (r.0, r.2)) };
        assert_eq!((along.1, across.1), (390.0, 64.0));
        assert_eq!(across.0, if side == Side::Left { 0.0 } else { thick(side) - 64.0 }, "against the edge of the screen");
        // In the middle of what the bar leaves.
        let bar = match (pos, side) {
            ("left", Side::Bottom) => crate::views::left_reserved(),
            ("top", Side::Right) => crate::views::notch::ZONE,
            _ => 0.0,
        };
        let whole = if flat(side) { 1920.0 } else { 1200.0 };
        assert!((along.0 + 195.0 - (bar + whole) / 2.0).abs() <= 1.0, "{along:?}");
    }
}

#[test]
fn its_page_is_there_and_all_of_it() {
    let s = session(&[], five(), 2, vec![]);
    let page = crate::views::settings::rows(&s.1.st, crate::views::settings_dock::PAGE);
    assert_eq!(page.len(), crate::views::settings::ENTRIES.iter().filter(|e| e.id.starts_with("dock_")).count());
}

/// Out of the edge it goes as big as it is: cut by it, not squeezed into what
/// is left, where each of its icons would be drawn again at every size.
#[test]
fn it_leaves_with_its_icons_as_they_are() {
    use crate::ui::{self, transition, tween};
    use std::time::{Duration, Instant};
    fn fixed(e: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, f32, f32)>) {
        if !e.visible {
            return;
        }
        if let (Some(w), Some(h)) = (e.style.width, e.style.height) {
            out.push((path.clone(), w, h));
        }
        for (i, c) in (0..ui::child_count(e)).filter_map(|i| Some((i, ui::child_at(e, i)?))) {
            path.push(i as u32);
            fixed(c, path, out);
            path.pop();
        }
    }
    let mut s = session(&[("dock.hide", "always")], five(), 5, vec![]);
    command(&mut s.1.st, &["push", "eDP-1"]).unwrap();
    let start = Instant::now();
    let view = |s: &Session, ms: u64| {
        transition::set_now(Some(start + Duration::from_millis(ms)));
        crate::views::notch::bar::on_output("eDP-1", || draw(&s.1.st, SCREEN))
    };
    tween::forget(WINDOW);
    view(&s, 0);
    view(&s, 1000);
    update(&mut s.1.st, Act::Timer(LEAVE));
    let mut seen = 0;
    for ms in (1000..1000 + SLIDE_MS as u64).step_by(10) {
        let e = view(&s, ms);
        let mut all = Vec::new();
        fixed(&e, &mut Vec::new(), &mut all);
        let paths: Vec<&[u32]> = all.iter().map(|a| &a.0[..]).collect();
        for ((path, w, h), at) in all.iter().zip(ui::boxes(&e, SCREEN.width as f32, thick(Side::Bottom), &paths)) {
            assert!((at.2 - w).abs() <= 1.0 && (at.3 - h).abs() <= 1.0, "{ms} ms: {path:?} is {at:?}, not {w}x{h}");
            seen += 1;
        }
    }
    transition::set_now(None);
    assert!(seen > 100, "{seen}");
}

/// The dock as it can be found, for its pictures on glass: `see` is told what, the window
/// and how it is.
pub fn posed(see: &mut dyn FnMut(&str, &str, &State)) {
    use crate::services::hypr::dock::{Drive, Trash};
    let icon = |name: &str| crate::services::apps::icon_path(name);
    let apps = || {
        let mut all = vec![app("files", 1), app("kitty", 3), app("calc", 0), app("text", 1), app("settings", 1), app("zenity", 2)];
        let names = ["org.gnome.Nautilus", "kitty", "org.gnome.Calculator", "org.gnome.TextEditor", "org.gnome.Settings", "firefox"];
        all.iter_mut().zip(names).for_each(|(a, n)| a.icon = icon(n));
        all[1].windows[0].focused = true;
        all[4].windows[0].calls = true;
        all
    };
    let full = |set: &[(&str, &str)]| {
        let s = session(&[&[("dock.hide", "never"), ("dock.icon_size", "40")][..], set].concat(), apps(), 5, vec![]);
        let mut b = (*service::board()).clone();
        b.trash = Some(Trash { full: true, icon: icon("user-trash-full") });
        b.drives = vec![Drive { path: "/media/usb".into(), name: "USB 64".into(), icon: icon("drive-removable-media") }];
        service::PRETEND.set(Some(Arc::new(b)));
        s
    };
    for (name, bar, at) in [("bottom", "top", "auto"), ("right", "left", "auto"), ("left", "right", "auto"), ("top", "bottom", "auto")] {
        let mut s = full(&[("dock.position", at)]);
        s.1.st.pos = BarPos::parse(bar).unwrap();
        update(&mut s.1.st, Act::Hover(String::new(), true));
        update(&mut s.1.st, Act::Over("text.desktop".into(), true));
        s.1.st.notch.own_dock.tip = Some("text.desktop".into());
        see(&format!("dock-{name}"), WINDOW, &s.1.st);
    }
    for style in ["dots", "line"] {
        let s = full(&[("dock.indicator", style)]);
        see(&format!("dock-{style}"), WINDOW, &s.1.st);
    }
    let mut s = full(&[]);
    s.1.st.topics.insert("notifications", serde_json::json!({"notifications": [{"app_id": "kitty.desktop"}, {"app_id": "kitty.desktop"}], "popups": []}));
    s.1.st.notch.own_dock.carry = Some(Carry { id: "calc.desktop".into(), output: String::new(), lifted: true, pressed: (0.0, 0.0), at: (1000.0, 40.0) });
    see("dock-hand", WINDOW, &s.1.st);
    s.1.st.notch.own_dock.carry = None;
    for (name, id) in [("app", "kitty.desktop"), ("drive", "/media/usb"), ("trash", "trash")] {
        update(&mut s.1.st, Act::Menu(id.into(), String::new(), 960.0));
        see(&format!("dock-menu-{name}"), MENU, &s.1.st);
        s.1.st.notch.own_dock.menu = None;
    }
    update(&mut s.1.st, Act::Menu("kitty.desktop".into(), String::new(), 960.0));
    update(&mut s.1.st, Act::Pick(super::menu::Pick::Windows(true)));
    see("dock-menu-windows", MENU, &s.1.st);
}
