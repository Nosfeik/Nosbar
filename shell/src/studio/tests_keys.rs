//! The window with the keyboard alone.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::app::{Job, Msg, Sel, ShelfMsg, Studio, Tab};
use super::ask::Ask;
use super::cut::{self, tests::project};
use super::keys::Action;
use super::tests::{key, show, with};
use crate::services::recorder::library;
use crate::services::recorder::project::{Annot, AnnotKind, Line, Sound, Zoom};
use crate::ui::{App, Chord, Effect, KeyPress, ShortcutKey, ShortcutStep};

const KEYS: [(KeyPress, u32); 12] = [
    (KeyPress::Tab, 0xff09),
    (KeyPress::BackTab, 0xff09),
    (KeyPress::Enter, 0xff0d),
    (KeyPress::Escape, 0xff1b),
    (KeyPress::Left, 0xff51),
    (KeyPress::Up, 0xff52),
    (KeyPress::Right, 0xff53),
    (KeyPress::Down, 0xff54),
    (KeyPress::Home, 0xff50),
    (KeyPress::End, 0xff57),
    (KeyPress::Delete, 0xffff),
    (KeyPress::Backspace, 0xff08),
];

/// A key on its way through the window as the engine sends it.
fn press_in(st: &mut Studio, k: KeyPress, mods: u16, field: Option<&str>) -> Vec<Effect> {
    let sym = KEYS.iter().find(|x| x.0 == k).map_or(0x20, |x| x.1);
    let mods = mods | u16::from(k == KeyPress::BackTab);
    show(st);
    if let ShortcutStep::Ran(fx) = st.on_shortcut("editor", ShortcutKey { sym, code: 0, mods, release: false, typing: field.is_some() }) {
        return fx;
    }
    if let Some(fx) = st.on_chord("editor", Chord { key: &k, sym, mods, field, end: true }) {
        return fx;
    }
    if field.is_some() { Vec::new() } else { st.on_key("editor", k) }
}

fn press(st: &mut Studio, k: KeyPress) -> Vec<Effect> {
    press_in(st, k, 0, None)
}

fn space() -> KeyPress {
    KeyPress::Char(" ".into())
}

/// Tab until the keyboard is on `id`.
fn tab_to(st: &mut Studio, id: &str) {
    for _ in 0..80 {
        press(st, KeyPress::Tab);
        if st.focus.at() == id {
            return;
        }
    }
    panic!("{id} is not reached, at {}", st.focus.at());
}

fn exporting(since: Duration) -> Job {
    Job { done: 0.3, since: Instant::now().checked_sub(since).unwrap(), stop: Default::default() }
}

fn stopped(st: &Studio) -> bool {
    st.exporting.as_ref().unwrap().stop.load(Ordering::Relaxed)
}

fn quits(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::Quit))
}

fn focused(fx: &[Effect]) -> Option<&str> {
    fx.iter().rev().find_map(|e| if let Effect::Focus { field, .. } = e { Some(field.as_str()) } else { None })
}

#[test]
fn delete_takes_the_piece_the_playhead_was_moved_to() {
    let mut st = with(project());
    // 0-3, 3-6 and 6-10 of the first clip, then the second one.
    for t in [3_000.0, 6_000.0] {
        st.go_to(t);
        key(&mut st, "s");
    }
    assert_eq!(st.sel, Sel::Piece(2));
    key(&mut st, "shift+left");
    key(&mut st, "shift+left");
    assert_eq!((st.at, st.sel), (4_000.0, Sel::Piece(1)));
    key(&mut st, "delete");
    assert_eq!((st.p.timeline[0].to, st.p.timeline[1].from), (3_000, 6_000));
    // Not the one that took its place, that was not asked for.
    assert!(!st.can(Action::Delete));
    // Just split: the one that is new, under the playhead.
    st.go_to(4_000.0);
    key(&mut st, "s");
    let n = st.p.timeline.len();
    key(&mut st, "delete");
    assert_eq!((st.p.timeline.len(), st.p.timeline[1].to), (n - 1, 7_000));
}

#[test]
fn something_picked_that_is_not_in_view_is_shown_and_not_deleted() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 500, len: 1_500, scale: 2.0, ..Default::default() }];
    let mut st = with(p);
    st.select(Sel::Zoom(0));
    st.zoom_line(12.0, 0.0, false);
    st.pan_line(4_000.0);
    assert!(st.eye().x(2_000.0) < 0.0);
    key(&mut st, "delete");
    assert_eq!(st.p.zooms.len(), 1);
    assert!((500.0..2_000.0).contains(&st.at));
    crate::ui::tween::forget("editor");
    st.line.was = None;
    key(&mut st, "delete");
    assert!(st.p.zooms.is_empty());
}

#[test]
fn everything_on_the_timeline_is_picked_by_key() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 2_000, len: 1_500, scale: 2.0, ..Default::default() }, Zoom { clip: 1, at: 6_000, len: 2_000, scale: 2.0, ..Default::default() }];
    p.annots = vec![Annot { clip: 1, at: 1_000, len: 2_000, kind: AnnotKind::Blur, ..Default::default() }];
    p.captions.lines = vec![Line { clip: 1, at: 5_000, len: 1_000, text: "a".into(), ..Default::default() }];
    p.sounds = vec![Sound { file: "/tmp/none.ogg".into(), at: 0, from: 0, to: 4_000, volume: 1.0 }];
    let mut st = with(p);
    assert_eq!(st.sel, Sel::None);
    key(&mut st, "d");
    assert_eq!(st.sel, Sel::Piece(0));
    key(&mut st, "ctrl+right");
    assert_eq!((st.sel, st.at), (Sel::Piece(1), cut::spans(&st.p)[1].0));
    key(&mut st, "ctrl+right");
    assert_eq!(st.sel, Sel::Piece(1));
    key(&mut st, "ctrl+left");
    assert_eq!((st.sel, st.at), (Sel::Piece(0), 0.0));
    // Down the lanes: what is under the playhead or closest to it, which is
    // then under it.
    let on = |st: &Studio, a: f64, b: f64| assert!((a..=b).contains(&st.at), "{}", st.at);
    key(&mut st, "down");
    assert_eq!(st.sel, Sel::Zoom(0));
    on(&st, 2_000.0, 3_500.0);
    key(&mut st, "ctrl+right");
    assert_eq!(st.sel, Sel::Zoom(1));
    on(&st, 6_000.0, 8_000.0);
    key(&mut st, "down");
    assert_eq!(st.sel, Sel::Annot(0));
    on(&st, 1_000.0, 3_000.0);
    key(&mut st, "down");
    assert_eq!(st.sel, Sel::Line(0));
    key(&mut st, "down");
    assert_eq!(st.sel, Sel::Sound(0));
    key(&mut st, "down");
    assert_eq!(st.sel, Sel::Sound(0));
    for want in [Sel::Line(0), Sel::Annot(0), Sel::Zoom(0), Sel::Piece(0), Sel::Piece(0)] {
        key(&mut st, "up");
        assert_eq!(st.sel, want);
    }
    // A zoom is not left behind by the playhead: it is what is being changed.
    key(&mut st, "down");
    key(&mut st, "end");
    assert_eq!(st.sel, Sel::Zoom(0));
}

/// Every control of every page: one name each, and Tab gets to it or to its
/// group.
#[test]
fn tab_goes_around_every_page() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 2_000, len: 1_500, scale: 2.0, auto: true, ..Default::default() }];
    p.annots = vec![Annot { clip: 1, at: 1_000, len: 2_000, kind: AnnotKind::Text, text: "a".into(), size: 0.07, ..Default::default() }];
    p.captions.lines = vec![Line { clip: 1, at: 5_000, len: 1_000, text: "a".into(), ..Default::default() }];
    let mut st = with(p);
    let tabs = [Tab::Background, Tab::Pointer, Tab::Camera, Tab::Captions, Tab::Export].map(|t| (Sel::None, t));
    let picked = [Sel::Piece(0), Sel::Zoom(0), Sel::Annot(0), Sel::Line(0)].map(|s| (s, Tab::Background));
    for (sel, tab) in tabs.into_iter().chain(picked) {
        let _ = st.update(Msg::Tab(tab));
        st.select(sel);
        let _ = press(&mut st, KeyPress::Tab);
        let first = st.focus.at().to_owned();
        assert!(first != "st_tabs_0" || sel == Sel::None, "{sel:?}");
        let mut seen = vec![first.clone()];
        for _ in 0..100 {
            let _ = press(&mut st, KeyPress::Tab);
            if st.focus.at() == first {
                break;
            }
            assert!(!seen.contains(&st.focus.at().to_owned()), "{sel:?} {tab:?}: {} twice", st.focus.at());
            seen.push(st.focus.at().to_owned());
        }
        assert!(seen.iter().any(|s| s == "st_tabs_0") && seen.iter().any(|s| s == "st_back") && seen.iter().any(|s| s == "st_play"), "{sel:?} {tab:?}: {seen:?}");
        // And back the same way.
        for want in seen.iter().skip(1).rev() {
            let _ = press(&mut st, KeyPress::BackTab);
            assert_eq!(st.focus.at(), want, "{sel:?} {tab:?}");
        }
        let _ = press(&mut st, KeyPress::Escape);
        assert!(!st.focus.is_on() && st.sel == sel);
    }
}

/// The pointer and its clicks, each with its switch: what is on the page is
/// what does something.
#[test]
fn the_pointer_page_has_what_does_something() {
    let mut st = with(project());
    st.tab = Tab::Pointer;
    let on = |st: &mut Studio| {
        let _ = press(st, KeyPress::Escape);
        let _ = press(st, KeyPress::Tab);
        let first = st.focus.at().to_owned();
        let mut all = vec![first.clone()];
        for _ in 0..100 {
            let _ = press(st, KeyPress::Tab);
            if st.focus.at() == first {
                break;
            }
            all.push(st.focus.at().to_owned());
        }
        let _ = press(st, KeyPress::Escape);
        ["st_cursor", "st_c_size", "st_c_fixed", "st_clicks", "st_k_size"].map(|k| all.iter().any(|a| a == k))
    };
    assert_eq!(on(&mut st), [true; 5]);
    // The clicks stay when the pointer goes.
    tab_to(&mut st, "st_cursor");
    press(&mut st, KeyPress::Enter);
    assert!(!st.p.cursor.show && st.p.cursor.clicking());
    assert_eq!(on(&mut st), [true, false, false, true, true]);
    tab_to(&mut st, "st_clicks");
    press(&mut st, KeyPress::Enter);
    assert!(!st.p.cursor.clicking());
    assert_eq!(on(&mut st), [true, false, false, true, false]);
    tab_to(&mut st, "st_cursor");
    press(&mut st, KeyPress::Enter);
    assert_eq!(on(&mut st), [true, true, true, true, false]);
    // A dot is a dot over a text too.
    st.edit("t", |p| p.cursor.style = "dot".into());
    assert_eq!(on(&mut st), [true, true, false, true, false]);
    // Nobody recorded where it was: there is nothing to draw.
    st.edit("t", |p| p.clips.iter_mut().for_each(|c| c.cursor = false));
    assert_eq!(on(&mut st), [false; 5]);
}

#[test]
fn a_page_is_changed_with_the_arrows() {
    let mut st = with(project());
    // To the export page, by the tabs.
    press(&mut st, KeyPress::Tab);
    assert_eq!(st.focus.at(), "st_tabs_0");
    for _ in 0..4 {
        press(&mut st, KeyPress::Right);
    }
    assert_eq!((st.tab, st.focus.at(), st.at), (Tab::Export, "st_tabs_0", 0.0));
    tab_to(&mut st, "st_quality");
    let was = st.p.export.quality;
    press(&mut st, KeyPress::Left);
    assert!((was - st.p.export.quality - 0.05).abs() < 0.011, "{was} {}", st.p.export.quality);
    press_in(&mut st, KeyPress::Right, 1, None);
    assert_eq!(st.p.export.quality, was);
    tab_to(&mut st, "st_format_0");
    // An MP4 packed as a WebM is one more of them, and not a row of its own.
    for (kind, av1) in [("mp4", true), ("mov", false), ("webm", true), ("gif", false)] {
        press(&mut st, KeyPress::Right);
        assert_eq!((st.p.export.format.as_str(), st.p.export.av1()), (kind, av1));
    }
    // It has just looked for its files: nothing to press on the picture.
    st.missing.clear();
    press(&mut st, KeyPress::Down);
    assert_eq!(st.focus.at(), "st_size_0");
    press(&mut st, KeyPress::Left);
    assert_eq!(st.p.export.height, 1080);
    // Each step is another number of colors.
    tab_to(&mut st, "st_gif_colors");
    press(&mut st, KeyPress::Left);
    assert_eq!(st.p.export.gif_colors, 192);
    press(&mut st, KeyPress::Right);
    assert_eq!(st.p.export.gif_colors, 256);
    // A switch, with Space, which plays nothing here.
    tab_to(&mut st, "st_gif_loop");
    let was = st.p.export.gif_loop;
    press(&mut st, space());
    assert_eq!((st.p.export.gif_loop, st.playing, st.focus.at()), (!was, false, "st_gif_loop"));
    // Back on the timeline, the keys are its own.
    press(&mut st, KeyPress::Escape);
    press(&mut st, KeyPress::Right);
    assert!(st.at > 0.0 && !st.focus.is_on());
}

#[test]
fn a_field_is_written_in_and_let_go_of() {
    let mut p = project();
    p.captions.lines = vec![Line { clip: 1, at: 5_000, len: 1_000, text: "a".into(), ..Default::default() }];
    let mut st = with(p);
    st.select(Sel::Line(0));
    let fx = press(&mut st, KeyPress::Tab);
    assert_eq!((st.focus.at(), focused(&fx)), ("st_line", Some("st_line")));
    // What is written is not a shortcut, nor Space.
    assert!(press_in(&mut st, space(), 0, Some("st_line")).is_empty() && !st.playing);
    let fx = press_in(&mut st, KeyPress::Tab, 0, Some("st_line"));
    assert_eq!((st.focus.at(), focused(&fx)), ("st_line2", Some("st_line2")));
    let fx = press_in(&mut st, KeyPress::Enter, 0, Some("st_line2"));
    assert_eq!((st.focus.is_on(), focused(&fx)), (false, Some("")));
    // A field that was clicked, too.
    let fx = press_in(&mut st, KeyPress::Enter, 0, Some("st_line"));
    assert_eq!(focused(&fx), Some(""));
    press(&mut st, space());
    assert!(st.playing);
}

#[test]
fn the_menu_is_walked_and_enter_does_what_it_is_on() {
    let mut st = with(project());
    key(&mut st, "d");
    key(&mut st, "shift+f10");
    assert!(st.menu.is_some() && st.focus.at().starts_with("st_m_"), "{}", st.focus.at());
    let first = st.focus.at().to_owned();
    press(&mut st, KeyPress::Up);
    press(&mut st, KeyPress::Down);
    assert_eq!(st.focus.at(), first);
    for _ in 0..12 {
        if st.focus.at() == "st_m_duplicate" {
            break;
        }
        press(&mut st, KeyPress::Down);
    }
    press(&mut st, KeyPress::Enter);
    assert_eq!((st.p.timeline.len(), st.menu, st.focus.is_on()), (3, None, false));
    // Opened with the pointer nothing is marked, and Enter does nothing.
    let _ = st.update(Msg::MenuAt(super::app::Of::More, (0.0, 0.0)));
    press(&mut st, KeyPress::Enter);
    assert!(st.menu.is_some());
    press(&mut st, KeyPress::Down);
    assert!(st.focus.is_on());
    press(&mut st, KeyPress::Escape);
    assert_eq!((st.menu, st.focus.is_on()), (None, false));
}

fn library_with(dirs: &[&str]) -> Studio {
    let mut st = with(project());
    st.library = true;
    let item = |d: &&str| library::Item { dir: PathBuf::from(d), name: String::new(), len: 1_000, when: std::time::SystemTime::UNIX_EPOCH, sound: false, camera: false, uses: Vec::new(), size: 1_000, out: None, group: String::new() };
    st.shelf.items = Some(dirs.iter().map(item).collect());
    dirs.iter().for_each(|d| drop(st.shelf.covers.insert(PathBuf::from(d), PathBuf::new())));
    st
}

#[test]
fn the_key_that_duplicates_copies_the_recording_picked() {
    let mut st = library_with(&["/tmp/a.nosrec"]);
    let was = st.sent.get();
    key(&mut st, "ctrl+d");
    assert!(st.sent.get() == was && !st.can(Action::Duplicate), "none is picked");
    st.shelf.pick(&PathBuf::from("/tmp/a.nosrec"));
    key(&mut st, "ctrl+d");
    assert_eq!((st.sent.get(), &*st.p), (was + 1, &project()));
}

#[test]
fn enter_deletes_when_delete_is_what_is_lit() {
    let mut st = library_with(&["/tmp/a.nosrec", "/tmp/b.nosrec"]);
    let a = PathBuf::from("/tmp/a.nosrec");
    // Counted as it is sent: here nothing is done with it.
    let was = st.sent.get();
    let gone = |st: &Studio| st.sent.get() > was;
    st.shelf.pick(&a);
    key(&mut st, "delete");
    assert!(st.shelf.asking());
    assert_eq!(st.focus.at(), "st_delete_yes");
    press(&mut st, KeyPress::Escape);
    assert!(!st.shelf.asking() && !gone(&st) && !st.focus.is_on());
    // The other button.
    key(&mut st, "delete");
    press(&mut st, KeyPress::Left);
    assert_eq!(st.focus.at(), "st_keep");
    press(&mut st, KeyPress::Enter);
    assert!(!st.shelf.asking() && !gone(&st));
    key(&mut st, "delete");
    press(&mut st, KeyPress::Enter);
    assert!(!st.shelf.asking() && gone(&st));
    // Asked with the pointer.
    let was = st.sent.get();
    st.shelf.ask_delete();
    assert!(!st.focus.is_on());
    press(&mut st, KeyPress::Enter);
    assert!(st.sent.get() > was);
}

/// The trash says no a moment later, maybe under the Enter that is still down.
#[test]
fn enter_does_not_delete_for_good_what_it_was_not_asked_to() {
    let dir = std::env::temp_dir().join(format!("nosbar-for-good-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = library_with(&[&dir.to_string_lossy()]);
    st.arrived(super::app::Reply::Deleted(dir.clone(), Err((false, "no".into()))));
    assert!(st.shelf.asking());
    assert_eq!(st.focus.at(), "st_keep");
    press(&mut st, KeyPress::Enter);
    assert!(!st.shelf.asking() && dir.is_dir() && !st.focus.is_on());
    // Nor with nothing lit, as a press anywhere leaves it.
    st.arrived(super::app::Reply::Deleted(dir.clone(), Err((false, "no".into()))));
    st.on_press("editor");
    let was = st.sent.get();
    press(&mut st, KeyPress::Enter);
    assert!(st.shelf.asking() && st.sent.get() == was);
    assert!(st.shelf.covers.contains_key(&dir), "it is still there, with its picture");
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn escape_forgets_what_was_looked_for() {
    let mut st = library_with(&["/tmp/a.nosrec", "/tmp/b.nosrec"]);
    let _ = st.update(Msg::Shelf(ShelfMsg::Query("zzz".into())));
    let fx = press_in(&mut st, KeyPress::Escape, 0, Some("st_search"));
    assert_eq!((focused(&fx), st.shelf.forget()), (None, false));
    let fx = press_in(&mut st, KeyPress::Escape, 0, Some("st_search"));
    assert_eq!((focused(&fx), st.library), (Some(""), true));
    // Tab goes through what is over the recordings and back to them.
    let mut n = 0;
    loop {
        press(&mut st, KeyPress::Tab);
        n += 1;
        if !st.focus.is_on() {
            break;
        }
    }
    assert!((4..20).contains(&n), "{n}");
}

#[test]
fn an_export_is_not_lost_by_closing() {
    let mut st = with(project());
    st.exporting = Some(exporting(Duration::ZERO));
    let _ = st.on_shortcut("editor", ShortcutKey { sym: 0x77, code: 0, mods: 4, release: false, typing: false });
    assert_eq!((st.asks, stopped(&st), st.focus.at()), (Some(Ask::Close), false, "st_ask_yes"));
    press(&mut st, KeyPress::Escape);
    assert!(st.asks.is_none() && !stopped(&st));
    // From the title bar or the shell.
    assert!(!quits(&st.on_outside_click("editor")) && st.asks.is_some());
    // It ended by itself: there is nothing to ask any more.
    st.arrived(super::app::Reply::Exported(Err(String::new())));
    assert!(st.asks.is_none() && st.exporting.is_none());
    assert!(quits(&st.on_outside_click("editor")));
}

#[test]
fn escape_stops_an_export_and_asks_if_it_was_long() {
    let mut st = with(project());
    st.exporting = Some(exporting(Duration::ZERO));
    press(&mut st, KeyPress::Escape);
    assert!(stopped(&st) && st.asks.is_none());
    st.exporting = Some(exporting(Duration::from_secs(60)));
    press(&mut st, KeyPress::Escape);
    assert!(!stopped(&st) && st.asks == Some(Ask::Stop));
    press(&mut st, KeyPress::Enter);
    assert!(stopped(&st) && st.asks.is_none());
    // The keyboard was on the button that stops it.
    st.tab = Tab::Export;
    st.exporting = Some(exporting(Duration::ZERO));
    tab_to(&mut st, "st_export_stop2");
    press(&mut st, KeyPress::Escape);
    assert!(stopped(&st));
}

/// The export ends while the ring is on its button: Tab goes on from there.
#[test]
fn a_button_that_becomes_another_keeps_the_keyboard() {
    let mut st = with(project());
    let _ = st.update(Msg::Tab(Tab::Export));
    tab_to(&mut st, "st_export_go");
    let _ = press(&mut st, KeyPress::Tab);
    let next = st.focus.at().to_owned();
    let _ = press(&mut st, KeyPress::BackTab);
    st.exporting = Some(exporting(Duration::ZERO));
    let _ = press(&mut st, KeyPress::BackTab);
    let _ = press(&mut st, KeyPress::Tab);
    assert_eq!(st.focus.at(), "st_export_stop2");
    // Escape is the export's there.
    let _ = press(&mut st, KeyPress::Escape);
    assert!(stopped(&st) && st.focus.is_on());
    st.exporting = None;
    let _ = press(&mut st, KeyPress::Tab);
    assert_eq!(st.focus.at(), next);
}

#[test]
fn the_shortcuts_are_changed_by_key() {
    let mut st = with(project());
    key(&mut st, "f1");
    assert_eq!(st.focus.at(), "st_keys_close");
    press(&mut st, KeyPress::Tab);
    assert!(st.focus.at().starts_with("st_k_"));
    let a = Action::of(&st.focus.at()["st_k_".len()..]).unwrap();
    press(&mut st, KeyPress::Enter);
    assert_eq!(st.rebind, Some(a));
    key(&mut st, "ctrl+shift+y");
    assert_eq!((st.rebind, st.keys.says(a)), (None, "Ctrl+Shift+Y".to_owned()));
    press(&mut st, KeyPress::Delete);
    assert_eq!(st.keys, super::keys::Keys::default());
    press(&mut st, KeyPress::Escape);
    assert!(!st.shortcuts && !st.focus.is_on());
}

#[test]
fn the_list_of_keys_leaves_air_at_both_sides() {
    let mut st = with(project());
    let _ = st.update(Msg::Do(Action::Keys));
    let card = |st: &Studio, w: u32| {
        let all = st.view("editor", crate::ui::Screen { width: w, height: 1000 });
        let (x, _, across, _) = crate::ui::locate(&all, w as f32, 1000.0, "st_shortcuts").unwrap();
        (x, w as f32 - x - across, across)
    };
    let mut wide = f32::MAX;
    for w in [1920, 960, 600] {
        let (left, right, width) = card(&st, w);
        assert!(left >= 24.0 && right >= 24.0, "{w}: {left} {right}");
        assert!(width < wide, "a column less at {w}");
        wide = width;
    }
}

#[test]
fn several_are_chosen_and_asked_about_once() {
    let all = ["/tmp/a.nosrec", "/tmp/b.nosrec", "/tmp/c.nosrec", "/tmp/d.nosrec"];
    let mut st = library_with(&all);
    let path = |i: usize| PathBuf::from(all[i]);
    let chosen = |st: &Studio| st.shelf.marked().iter().map(|i| i.dir.clone()).collect::<Vec<_>>();
    // As they are one after another.
    st.shelf.pick(&path(1));
    let arrow = |st: &mut Studio, k| drop(press_in(st, k, 1, None));
    arrow(&mut st, KeyPress::Right);
    arrow(&mut st, KeyPress::Right);
    assert_eq!(chosen(&st), [path(1), path(2), path(3)]);
    arrow(&mut st, KeyPress::Left);
    assert_eq!(chosen(&st), [path(1), path(2)]);
    // One by one, over those.
    press(&mut st, KeyPress::Left);
    press(&mut st, KeyPress::Left);
    assert_eq!(chosen(&st).len(), 2, "the arrows alone only walk");
    press_in(&mut st, space(), 0, None);
    assert_eq!(chosen(&st), [path(0), path(1), path(2)]);
    press_in(&mut st, space(), 0, None);
    // A click takes another while there are some.
    let _ = st.update(Msg::Shelf(ShelfMsg::Open(path(3))));
    assert_eq!(chosen(&st), [path(1), path(2), path(3)]);
    // One question for all of them.
    let was = st.sent.get();
    key(&mut st, "delete");
    assert!(st.shelf.asking() && super::shelf::question(&st).is_some());
    show(&st);
    press(&mut st, KeyPress::Enter);
    assert_eq!((st.shelf.asking(), st.sent.get()), (false, was + 1));
    st.arrived(super::app::Reply::Deleted(path(3), Ok(())));
    assert_eq!(chosen(&st), [path(1), path(2)]);
    // Escape leaves them, and the window where it was.
    press(&mut st, KeyPress::Escape);
    assert!(chosen(&st).is_empty() && st.library);
    // All, and none.
    key(&mut st, "ctrl+a");
    assert_eq!(chosen(&st).len(), 4);
    key(&mut st, "ctrl+a");
    assert!(chosen(&st).is_empty());
    // What is not seen is not chosen.
    key(&mut st, "ctrl+a");
    let _ = st.update(Msg::Shelf(ShelfMsg::Out(Some(true))));
    assert!(chosen(&st).is_empty() && st.shelf.chosen().is_empty() && !st.can(Action::Delete));
}

#[test]
fn the_chosen_ones_go_to_a_folder_or_out_one_after_another() {
    let mut st = library_with(&["/tmp/a.nosrec", "/tmp/b.nosrec"]);
    key(&mut st, "ctrl+a");
    let was = st.sent.get();
    key(&mut st, "ctrl+m");
    assert!(st.menu.is_some());
    show(&st);
    assert_eq!(st.focus.at(), "st_folder");
    // Enter is the field's, that knows what is written.
    press_in(&mut st, KeyPress::Enter, 0, Some("st_folder"));
    assert!(st.menu.is_some());
    let _ = st.update(Msg::Shelf(ShelfMsg::Folder("  ".into())));
    let _ = st.update(Msg::Shelf(ShelfMsg::MoveNew));
    assert!(st.menu.is_some() && st.sent.get() == was, "it has no name");
    let _ = st.update(Msg::Shelf(ShelfMsg::Folder("Work".into())));
    let _ = st.update(Msg::Shelf(ShelfMsg::MoveNew));
    assert_eq!((st.menu, st.sent.get()), (None, was + 1));
    key(&mut st, "ctrl+e");
    assert_eq!(st.batch.as_ref().map(|b| (b.at, b.of, b.name.as_str())), Some((0, 2, "a")));
    show(&st);
    // Not two at a time.
    assert!(!st.can(Action::Export));
    let was = st.sent.get();
    key(&mut st, "ctrl+e");
    assert_eq!(st.sent.get(), was);
    st.arrived(super::app::Reply::Batched(vec!["/tmp/none.mp4".into()], vec!["b: no".into()]));
    assert!(st.exporting.is_none() && st.batch.is_none() && st.toast.is_some());
}
