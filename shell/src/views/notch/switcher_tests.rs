use super::*;
use crate::session::{pretend, Wm};
use crate::ui::App;
use super::super::super::ShellApp;

fn window(address: u64, workspace: i64, at: (f32, f32), size: (f32, f32)) -> Placed {
    Placed { address, workspace, at, size, floating: false, used: address }
}

/// Three with windows and the one on screen, 2, with none.
fn desk() -> Desk {
    let half = (920.0, 1160.0);
    Desk {
        output: "eDP-1".into(),
        size: (1920.0, 1200.0),
        scale: 4.0 / 3.0,
        active: 2,
        windows: vec![window(1, 1, (20.0, 20.0), half), window(2, 1, (980.0, 20.0), half), window(3, 4, (20.0, 20.0), (1880.0, 1160.0)), window(4, 5, (20.0, 20.0), half)],
    }
}

fn shell(chosen: i64) -> ShellApp {
    let mut app = ShellApp::new();
    app.st.notch.switcher = Model { chosen, desk: desk(), ..Model::default() };
    app.st.open.insert(WINDOW);
    app
}

/// Where it left for, if it closed.
fn went(app: &mut ShellApp, msgs: &[Msg]) -> Option<i64> {
    let to = app.st.notch.switcher.going.take();
    assert_eq!(to.is_some(), msgs.iter().any(|m| matches!(m, Msg::Close(WINDOW))) && !msgs.is_empty() && to.is_some());
    to
}

fn chosen(app: &ShellApp) -> i64 {
    app.st.notch.switcher.chosen
}

/// A press, a move or a release at a point of the pictures.
fn point(app: &mut ShellApp, phase: PointerPhase, at: (f32, f32)) -> Vec<Msg> {
    let size = app.st.notch.switcher.grid().1.size();
    let k = 4.0 / 3.0;
    let p = Pointer { phase, x: at.0 * k, y: at.1 * k, w: size.0 * k, h: size.1 * k, button: 1, mods: 0 };
    update(&mut app.st, Act::Pointer(p))
}

/// The middle of a window in the picture of its workspace.
fn on(app: &ShellApp, address: u64) -> (f32, f32) {
    let m = &app.st.notch.switcher;
    let (list, grid) = m.grid();
    let w = m.desk.windows.iter().find(|w| w.address == address).unwrap();
    let (x, y) = grid.at(list.iter().position(|n| *n == w.workspace).unwrap());
    let part = grid.picture.0 / m.desk.size.0;
    (x + EDGE + (w.at.0 + w.size.0 / 2.0) * part, y + EDGE + (w.at.1 + w.size.1 / 2.0) * part)
}

#[test]
fn it_shows_the_busy_ones_and_the_one_on_screen() {
    assert_eq!(shown(&desk()), [1, 2, 4, 5]);
    let mut d = desk();
    // Put away, or on one with a name: none of these.
    d.windows.push(window(9, 0, (0.0, 0.0), (10.0, 10.0)));
    assert_eq!(shown(&d), [1, 2, 4, 5]);
}

#[test]
fn up_to_five_in_a_row_and_the_last_row_in_the_middle() {
    let of = |n| Grid::new(&desk(), n);
    assert_eq!([1, 5, 6, 7, 10, 12].map(|n| of(n).row), [1, 5, 3, 4, 5, 5]);
    let g = of(7);
    let step = g.tile.0 + g.apart;
    assert_eq!((g.at(0), g.at(3).0), ((0.0, 0.0), 3.0 * step));
    // Three under four: half a place in.
    assert!((g.at(4).0 - step / 2.0).abs() < 0.01 && (g.at(6).0 - 2.5 * step).abs() < 0.01);
    assert_eq!(g.at(4).1, g.tile.1 + g.apart);
    assert!((g.size().0 - (4.0 * step - g.apart)).abs() < 0.01);
    // Five of them fit on the monitor, with their box.
    assert!(of(5).size().0 + 2.0 * (PAD + 2.0) < 1920.0);
    // Its pictures are whole pixels, with the shape of the monitor.
    let px = (g.picture.0 * 4.0 / 3.0, g.picture.1 * 4.0 / 3.0);
    assert!((px.0 - px.0.round()).abs() < 0.01 && (px.1 - px.1.round()).abs() < 0.01 && (px.0 / px.1 - 1.6).abs() < 0.01);
    for n in 0..7 {
        let (x, y) = g.at(n);
        assert_eq!(g.under((x + 30.0, y + 30.0)).map(|(i, _)| i), Some(n));
    }
    assert_eq!(g.under((1.0, g.tile.1 + g.apart + 5.0)), None, "beside the last row");
}

#[test]
fn the_keys_of_gnomes() {
    let mut app = shell(4);
    let mut press = |key| key_of(&mut app, key);
    fn key_of(app: &mut ShellApp, k: KeyPress) -> (i64, Option<i64>) {
        let msgs = key(&mut app.st, Some(k));
        (chosen(app), went(app, &msgs))
    }
    assert_eq!(press(KeyPress::Tab), (5, None));
    // Around the end, both ways.
    assert_eq!(press(KeyPress::Right), (1, None));
    assert_eq!(press(KeyPress::BackTab), (5, None));
    assert_eq!(press(KeyPress::Left), (4, None));
    // One row: up and down go nowhere.
    assert_eq!(press(KeyPress::Down), (4, None));
    assert_eq!(press(KeyPress::Enter), (4, Some(4)));
    assert_eq!(press(KeyPress::Char(" ".into())), (4, Some(4)));
    assert_eq!(press(KeyPress::Char("1".into())), (4, Some(1)));
    // Empty, and with one monitor: nothing there.
    assert_eq!(press(KeyPress::Char("3".into())), (4, None));
    assert_eq!(press(KeyPress::Char("x".into())), (4, None));
    app.st.topics.insert("wm", json!({"monitors": {"eDP-1": {"active": 2, "from": 1, "to": 5}, "HDMI-A-1": {"active": 6, "from": 6, "to": 10}}}));
    let msgs = key(&mut app.st, Some(KeyPress::Char("0".into())));
    assert_eq!(went(&mut app, &msgs), Some(10));
    // Escape closes and goes nowhere.
    let msgs = key(&mut app.st, None);
    assert!(went(&mut app, &msgs).is_none() && msgs.iter().any(|m| matches!(m, Msg::Close(WINDOW))));
}

#[test]
fn up_and_down_change_of_row() {
    let mut app = shell(1);
    let half = (920.0, 1160.0);
    app.st.notch.switcher.desk.windows.extend([window(6, 7, (0.0, 0.0), half), window(7, 8, (0.0, 0.0), half)]);
    // 1 2 4 / 5 7 8
    key(&mut app.st, Some(KeyPress::Down));
    assert_eq!(chosen(&app), 5);
    key(&mut app.st, Some(KeyPress::Down));
    assert_eq!(chosen(&app), 5);
    key(&mut app.st, Some(KeyPress::Up));
    assert_eq!(chosen(&app), 1);
}

#[test]
fn super_going_up_takes_you_there_unless_it_was_a_tap() {
    let _s = pretend(Wm::Hyprland);
    let mut app = shell(4);
    let release = |app: &mut ShellApp, how| {
        let msgs = command(&mut app.st, &["release", how]).unwrap();
        (went(app, &msgs), msgs.is_empty())
    };
    // With the pointer, nothing is held.
    assert_eq!(release(&mut app, "held"), (None, true));
    app.st.notch.switcher.held = true;
    assert_eq!(release(&mut app, "tap"), (None, true), "it stays");
    assert_eq!(release(&mut app, "held"), (None, true), "and the next Super is not for it");
    app.st.notch.switcher.held = true;
    command(&mut app.st, &["next"]).unwrap();
    assert_eq!(release(&mut app, "tap"), (Some(5), false), "quick, but it had chosen");
    app.st.notch.switcher = Model { chosen: 4, desk: desk(), held: true, ..Model::default() };
    assert_eq!(release(&mut app, "held"), (Some(4), false));
    assert!(command(&mut app.st, &["otro"]).is_err());
}

#[test]
fn the_pointer_chooses_once_it_moves() {
    let mut app = shell(4);
    let (one, four) = (on(&app, 1), on(&app, 3));
    assert!(point(&mut app, PointerPhase::Move, one).is_empty());
    assert_eq!(chosen(&app), 4, "it was already there");
    point(&mut app, PointerPhase::Move, (one.0 + 3.0, one.1));
    assert_eq!(chosen(&app), 1);
    point(&mut app, PointerPhase::Move, four);
    assert_eq!(chosen(&app), 4);
    point(&mut app, PointerPhase::Scroll(ScrollDir::Up), four);
    assert_eq!(chosen(&app), 2);
    // The empty one, as soon as it is pressed; a window, when it is let go.
    let grid = app.st.notch.switcher.grid().1;
    let empty = (grid.at(1).0 + 50.0, 50.0);
    let msgs = point(&mut app, PointerPhase::Down, empty);
    assert_eq!(went(&mut app, &msgs), Some(2));
    assert!(point(&mut app, PointerPhase::Down, four).is_empty());
    let msgs = point(&mut app, PointerPhase::Up, four);
    assert_eq!(went(&mut app, &msgs), Some(4));
}

#[test]
fn a_window_is_dragged_to_another_workspace() {
    let mut app = shell(1);
    let (from, to) = (on(&app, 2), on(&app, 3));
    point(&mut app, PointerPhase::Down, from);
    point(&mut app, PointerPhase::Move, (from.0 + 2.0, from.1));
    assert!(app.st.notch.switcher.carried().is_none());
    point(&mut app, PointerPhase::Move, to);
    assert_eq!((app.st.notch.switcher.carried().map(|p| p.window.address), chosen(&app)), (Some(2), 4));
    // What it was pressed by stays under the pointer.
    let el = view(&app.st, Screen { width: 1920, height: 1200 });
    assert!(ui::unsound(&el, 1920.0, 1200.0).is_none());
    assert!(point(&mut app, PointerPhase::Up, to).is_empty());
    let of = |app: &ShellApp, id| app.st.notch.switcher.desk.windows.iter().find(|w| w.address == id).unwrap().workspace;
    assert_eq!((of(&app, 1), of(&app, 2)), (1, 4));
    // Let go where it came from, or out of them: it stays. Escape drops it.
    let from = on(&app, 1);
    for end in [(from.0 + 40.0, from.1), (-30.0, 5.0)] {
        point(&mut app, PointerPhase::Down, from);
        point(&mut app, PointerPhase::Move, end);
        assert!(point(&mut app, PointerPhase::Up, end).is_empty());
        assert_eq!(of(&app, 1), 1);
    }
    point(&mut app, PointerPhase::Down, from);
    point(&mut app, PointerPhase::Move, to);
    assert!(key(&mut app.st, None).is_empty() && app.st.notch.switcher.carried().is_none());
    // Its last window goes: so does the workspace.
    let last = on(&app, 4);
    point(&mut app, PointerPhase::Down, last);
    point(&mut app, PointerPhase::Move, from);
    point(&mut app, PointerPhase::Up, from);
    assert_eq!(shown(&app.st.notch.switcher.desk), [1, 2, 4]);
}

#[test]
fn what_floats_is_on_top() {
    let mut d = desk();
    let small = Placed { floating: true, used: 90, ..window(8, 1, (100.0, 100.0), (300.0, 200.0)) };
    d.windows.push(small);
    assert_eq!(window_at(&d, 1, (150.0, 150.0)).map(|w| w.address), Some(8));
    assert_eq!(window_at(&d, 1, (600.0, 150.0)).map(|w| w.address), Some(1));
    assert_eq!(window_at(&d, 1, (5.0, 5.0)), None);
    assert_eq!(window_at(&d, 4, (150.0, 150.0)).map(|w| w.address), Some(3));
}

#[test]
fn it_follows_what_the_compositor_says() {
    let mut m = Model { chosen: 5, desk: desk(), ..Model::default() };
    let mut now = desk();
    now.windows.pop();
    assert!(told(&mut m, Some(now)).is_empty());
    // 5 is gone: the last there is.
    assert_eq!((shown(&m.desk), m.chosen), (vec![1, 2, 4], 4));
    let mut other = desk();
    other.scale = 1.0;
    assert!(told(&mut m, Some(other)).iter().any(|m| matches!(m, Msg::Close(WINDOW))));
    assert!(!told(&mut m, None).is_empty());
}

#[test]
fn an_old_picture_is_of_the_same_windows() {
    let mut d = desk();
    let before = boxes(&d, 1);
    // The other one was used last: the same picture.
    d.windows.swap(0, 1);
    d.windows[0].used = 40;
    assert_eq!(boxes(&d, 1), before);
    d.windows[0].size.0 -= 100.0;
    assert_ne!(boxes(&d, 1), before);
    assert_ne!(boxes(&desk(), 4), before);
}

#[test]
fn only_hyprland_has_it() {
    let mut app = ShellApp::new();
    assert!(command(&mut app.st, &["open"]).is_err());
    assert!(windows(&app.st).is_empty());
    let mut app = shell(1);
    assert_eq!(windows(&app.st).len(), 1);
    app.bar_open = true;
    assert!(app.windows().iter().any(|w| w.name == WINDOW));
}

/// With that many workspaces that have windows, and one of them chosen, for its pictures.
pub fn posed(n: i64, chosen: i64) -> ShellApp {
    let mut app = shell(chosen);
    let half = (980.0, 1240.0);
    let windows = (1..=n).flat_map(|w| [window(w as u64 * 2, w, (20.0, 20.0), half), window(w as u64 * 2 + 1, w, (1040.0, 20.0), half)]).collect();
    app.st.notch.switcher.desk = Desk { size: (2048.0, 1280.0), scale: 1.25, active: 1, windows, ..desk() };
    app
}
