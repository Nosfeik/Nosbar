//! The window without a window: actions, keys and the pointer on the
//! timeline, and what is left in the project.

use std::path::PathBuf;

use super::app::{Msg, Sel, Studio, Tab};
use super::cut::tests::project;
use super::keys::{Action, Chord};
use super::{cut, geo, lanes};
use crate::services::recorder::library;
use crate::services::recorder::project::{Annot, AnnotKind, Line, Moment, MomentKind, Project, Sound, Zoom};
use crate::ui::{self, App, KeyPress, Pointer, PointerPhase, Screen, ScrollDir, ShortcutKey, ShortcutStep};

const SCREEN: Screen = Screen { width: 1280, height: 820 };

pub(super) fn with(p: Project) -> Studio {
    let mut st = Studio::new(false);
    st.open(PathBuf::from("/tmp/none.nosrec"), p).unwrap();
    // Nothing of it is on disk.
    st.missing.clear();
    st.ui.set(1.0);
    show(&st);
    // 0.05 px each ms.
    st.lane_w.set(700.0 + lanes::RIGHT);
    st
}

/// Looked at once, as the engine does: the lanes are where they are.
pub(super) fn show(st: &Studio) {
    let _ = st.view("editor", SCREEN);
}

pub(super) fn key(st: &mut Studio, keys: &str) -> bool {
    let c = Chord::parse(keys).unwrap();
    let k = ShortcutKey { sym: c.sym, code: 0, mods: c.mods, release: false, typing: false };
    matches!(st.on_shortcut("editor", k), ShortcutStep::Ran(_))
}

fn lane_y(st: &Studio, l: lanes::Lane) -> f32 {
    st.plan.borrow().rows.iter().find(|r| r.lane == l).map(|r| r.y + 10.0).unwrap()
}

fn point(st: &mut Studio, phase: PointerPhase, x: f32, y: f32, button: u8) {
    let _ = st.update(Msg::Lanes(Pointer { phase, x, y, w: 712.0, h: 300.0, button, mods: 0 }));
}

/// Press at `x0` of a lane, go to `x1` in steps, let go.
fn drag(st: &mut Studio, l: lanes::Lane, x0: f32, x1: f32) {
    let y = lane_y(st, l);
    point(st, PointerPhase::Down, x0, y, 1);
    for i in 1..=8 {
        point(st, PointerPhase::Move, x0 + (x1 - x0) * i as f32 / 8.0, y, 0);
    }
    point(st, PointerPhase::Up, x1, y, 1);
    show(st);
    st.lane_w.set(700.0 + lanes::RIGHT);
    ui::tween::forget("editor");
    st.line.was = None;
}

#[test]
fn a_piece_is_split_trimmed_and_put_back() {
    let mut st = with(project());
    st.go_to(4_000.0);
    assert!(key(&mut st, "s"));
    assert_eq!((st.p.timeline.len(), st.sel), (3, Sel::Piece(1)));
    // All that is after the playhead of the piece under it, and all before.
    st.go_to(6_000.0);
    key(&mut st, "w");
    assert_eq!((st.p.timeline[1].from, st.p.timeline[1].to), (4_000, 6_000));
    st.go_to(1_000.0);
    key(&mut st, "q");
    assert_eq!((st.p.timeline[0].from, st.at), (1_000, 0.0));
    for _ in 0..3 {
        key(&mut st, "ctrl+z");
    }
    assert_eq!(*st.p, project());
    assert!(!st.can(Action::Undo) && st.can(Action::Redo));
    for _ in 0..3 {
        key(&mut st, "ctrl+shift+z");
    }
    assert_eq!(cut::length(&st.p), 3_000.0 + 2_000.0 + 4_000.0);
}

#[test]
fn ends_are_dragged_and_it_is_one_step_back() {
    let mut st = with(project());
    // The end of the first one, 10 s, to 8 s.
    drag(&mut st, lanes::Lane::Video, 499.0, 399.0);
    assert_eq!((st.sel, st.p.timeline[0].to), (Sel::Piece(0), 8_000));
    key(&mut st, "ctrl+z");
    assert_eq!(*st.p, project());
    // Its start: what is seen does not move, but the line fits again after.
    drag(&mut st, lanes::Lane::Video, 2.0, 102.0);
    assert_eq!(st.p.timeline[0].from, 2_000);
    assert!(st.line.per.is_none());
}

#[test]
fn a_click_goes_there_and_a_drag_reorders() {
    let mut st = with(project());
    drag(&mut st, lanes::Lane::Video, 100.0, 101.0);
    assert_eq!((st.sel, st.at.round(), st.p.timeline.len()), (Sel::Piece(0), 2_020.0, 2));
    drag(&mut st, lanes::Lane::Video, 100.0, 660.0);
    assert_eq!((st.p.timeline[0].clip, st.sel), (2, Sel::Piece(1)));
    key(&mut st, "alt+left");
    assert_eq!((st.p.timeline[0].clip, st.sel), (1, Sel::Piece(0)));
}

#[test]
fn a_drag_on_the_zooms_lane_makes_one_that_can_be_moved() {
    let mut st = with(project());
    drag(&mut st, lanes::Lane::Zooms, 100.0, 200.0);
    assert_eq!((st.sel, st.p.zooms[0].at, st.p.zooms[0].len), (Sel::Zoom(0), 2_000, 2_000));
    drag(&mut st, lanes::Lane::Zooms, 150.0, 300.0);
    assert_eq!((st.p.zooms[0].at, st.p.zooms[0].len), (5_000, 2_000));
    drag(&mut st, lanes::Lane::Zooms, 349.0, 399.0);
    assert_eq!((st.p.zooms[0].at, st.p.zooms[0].len), (5_000, 3_000));
    // One step each.
    for _ in 0..3 {
        key(&mut st, "ctrl+z");
    }
    assert_eq!(*st.p, project());
}

#[test]
fn a_click_on_the_zooms_lane_puts_one_there() {
    let mut st = with(project());
    st.panel = false;
    drag(&mut st, lanes::Lane::Zooms, 100.0, 101.0);
    let z = &st.p.zooms[0];
    // Around where it was pressed, picked, seen and with its page open.
    assert_eq!((z.at, z.len, z.scale, z.follow, z.auto), (500, 3_000, 1.8, true, false));
    assert_eq!((st.sel, st.panel), (Sel::Zoom(0), true));
    assert!((500.0..3_500.0).contains(&st.at), "{}", st.at);
    // Between two, what there is.
    drag(&mut st, lanes::Lane::Zooms, 300.0, 301.0);
    drag(&mut st, lanes::Lane::Zooms, 200.0, 201.0);
    assert_eq!((st.p.zooms[2].at, st.p.zooms[2].len, st.sel), (3_500, 1_000, Sel::Zoom(2)));
    // On one, that one; past the end of the video, none.
    drag(&mut st, lanes::Lane::Zooms, 100.0, 101.0);
    assert_eq!((st.p.zooms.len(), st.sel), (3, Sel::Zoom(0)));
    drag(&mut st, lanes::Lane::Zooms, 705.0, 706.0);
    assert_eq!((st.p.zooms.len(), st.sel), (3, Sel::None));
    // Each one is a step, however quick.
    for n in [2, 1, 0] {
        key(&mut st, "ctrl+z");
        assert_eq!(st.p.zooms.len(), n);
    }
}

fn filmed() -> Project {
    let mut p = project();
    p.clips[0].camera = true;
    p
}

#[test]
fn the_lane_of_the_webcam_has_its_moments() {
    let mut st = with(filmed());
    let l = lanes::Lane::Webcam;
    drag(&mut st, l, 100.0, 200.0);
    assert_eq!((st.sel, st.p.moments[0].at, st.p.moments[0].len, st.p.moments[0].how), (Sel::Moment(0), 2_000, 2_000, MomentKind::Full));
    assert!((2_000.0..4_000.0).contains(&st.at) && st.panel);
    drag(&mut st, l, 150.0, 300.0);
    drag(&mut st, l, 349.0, 399.0);
    assert_eq!((st.p.moments[0].at, st.p.moments[0].len), (5_000, 3_000));
    for a in ["ctrl+d", "alt+right", "delete"] {
        assert!(key(&mut st, a), "{a}");
    }
    assert_eq!((st.p.moments.len(), st.sel), (1, Sel::None));
    // One step each.
    for _ in 0..6 {
        key(&mut st, "ctrl+z");
    }
    assert_eq!(*st.p, filmed());
    // A click, the key and the head of the lane: around there, or the one there is.
    drag(&mut st, l, 100.0, 101.0);
    assert_eq!((st.p.moments[0].at, st.p.moments[0].len), (500, 3_000));
    assert!(key(&mut st, "v"));
    assert_eq!((st.p.moments.len(), st.sel), (1, Sel::Moment(0)));
    st.go_to(8_000.0);
    let _ = st.update(Msg::Do(Action::Webcam));
    assert_eq!((st.p.moments.len(), st.sel), (2, Sel::Moment(1)));
    // The keys that go from lane to lane go by it too.
    key(&mut st, "up");
    assert_eq!(st.sel, Sel::Piece(0));
    key(&mut st, "down");
    assert!(matches!(st.sel, Sel::Moment(_)));
    // The other clip has no webcam.
    drag(&mut st, l, 600.0, 601.0);
    assert_eq!((st.p.moments.len(), st.sel), (2, Sel::None));
    let mut st = with(project());
    key(&mut st, "v");
    assert!(!st.can(Action::Webcam) && *st.p == project());
}

#[test]
fn it_is_said_where_a_click_would_put_a_moment() {
    let mut st = with(filmed());
    let y = lane_y(&st, lanes::Lane::Webcam);
    point(&mut st, PointerPhase::Move, 100.0, y, 0);
    assert_eq!((st.over_free, st.over_bare.map(f64::round)), (None, Some(2_000.0)));
    show(&st);
    point(&mut st, PointerPhase::Leave, 100.0, y, 0);
    assert_eq!(st.over_bare, None);
}

/// One that nobody drew is as wide as what its block says, however far the
/// line is seen from, up to 8 s; one that was drawn is as it was drawn.
#[test]
fn a_new_zoom_is_long_enough_to_say_how_close_it_gets() {
    let y = lane_y(&with(project()), lanes::Lane::Zooms);
    for (wide, per, len) in [(100.0, None, 8_000), (210.0, None, 6_000), (700.0, None, 3_000), (700.0, Some(0.3), 3_000)] {
        for by_key in [false, true] {
            let mut st = with(project());
            st.lane_w.set(wide + lanes::RIGHT);
            st.go_to(4_000.0);
            (st.line.per, st.line.left) = (per, if per.is_some() { 3_000.0 } else { 0.0 });
            let x = st.eye().x(4_000.0);
            // What it says before is what it does.
            point(&mut st, PointerPhase::Move, x, y, 0);
            assert_eq!(cut::zoom_free(&st.p, 4_000.0, st.new_zoom_len()).map(|(a, b)| (b - a).round()), Some(len as f64));
            if by_key {
                assert!(key(&mut st, "z"));
            } else {
                point(&mut st, PointerPhase::Down, x, y, 1);
                point(&mut st, PointerPhase::Up, x, y, 1);
            }
            let z = &st.p.zooms[0];
            assert!(z.len.abs_diff(len) <= 1 && z.at.abs_diff(4_000 - len / 2) <= 1, "{wide} {per:?}: {z:?}");
        }
    }
    for (to, len) in [(125.0, 500), (470.0, 9_200)] {
        let mut st = with(project());
        drag(&mut st, lanes::Lane::Zooms, to - len as f32 / 20.0, to);
        assert_eq!(st.p.zooms[0].len, len);
    }
}

#[test]
fn it_is_said_where_a_click_would_put_a_zoom() {
    let mut st = with(project());
    let y = lane_y(&st, lanes::Lane::Zooms);
    point(&mut st, PointerPhase::Move, 100.0, y, 0);
    assert_eq!(st.over_free.map(f64::round), Some(2_000.0));
    show(&st);
    let y = lane_y(&st, lanes::Lane::Video);
    point(&mut st, PointerPhase::Move, 100.0, y, 0);
    assert_eq!(st.over_free, None);
}

#[test]
fn the_key_and_the_head_of_the_lane_put_one_at_the_playhead() {
    for head in [false, true] {
        let mut st = with(project());
        st.go_to(5_000.0);
        let add = |st: &mut Studio| match head {
            true => {
                let e = st.view("editor", SCREEN);
                assert_eq!(ui::acts_on(&e, "st_lane_add", 1), ui::Acts::Press);
                let _ = st.update(Msg::Do(Action::Zoom));
            }
            false => assert!(key(st, "z")),
        };
        add(&mut st);
        assert_eq!((st.sel, st.p.zooms[0].at, st.p.zooms[0].len), (Sel::Zoom(0), 3_500, 3_000));
        // Again on the same place: it is the one there is, picked.
        st.select(Sel::None);
        add(&mut st);
        assert_eq!((st.sel, st.p.zooms.len()), (Sel::Zoom(0), 1));
        assert!(st.toast.is_none());
    }
    // It is there once: not among the tools too.
    let e = with(project()).view("editor", SCREEN);
    assert_eq!(ui::acts_on(&e, "st_t_suggest", 1), ui::Acts::Press);
    assert!(ui::keyed_mut(&mut { e }, "st_t_zoom").is_none());
}

/// Nobody has to talk for a video to have captions.
#[test]
fn a_caption_is_written_by_hand_where_it_is_asked_for() {
    let words = |st: &Studio| st.p.captions.lines.iter().map(|l| (l.at, l.len, l.own)).collect::<Vec<_>>();
    // By its lane: a click, or a drag that gives it its length.
    let mut st = with(project());
    st.panel = false;
    drag(&mut st, lanes::Lane::Captions, 100.0, 101.0);
    assert_eq!((words(&st), st.sel, st.panel), (vec![(2_000, 2_500, true)], Sel::Line(0), true));
    // It is on, with a look, and seen where it is all in.
    let c = &st.p.captions;
    assert!(c.on && c.size > 0.0 && !c.color.is_empty() && !c.lines[0].text.is_empty());
    assert_eq!(st.at, 2_260.0);
    drag(&mut st, lanes::Lane::Captions, 300.0, 400.0);
    assert_eq!((words(&st)[1], st.sel), ((6_000, 2_000, true), Sel::Line(1)));
    // Its ends and all of it are moved; not over the one beside.
    drag(&mut st, lanes::Lane::Captions, 399.0, 449.0);
    assert_eq!(words(&st)[1], (6_000, 3_000, true));
    drag(&mut st, lanes::Lane::Captions, 350.0, 200.0);
    assert_eq!(words(&st)[1], (4_500, 3_000, true));
    // A click on one is that one, and past the end there is nowhere.
    drag(&mut st, lanes::Lane::Captions, 120.0, 121.0);
    drag(&mut st, lanes::Lane::Captions, 705.0, 706.0);
    assert_eq!((words(&st).len(), st.sel), (2, Sel::None));
    for _ in 0..4 {
        key(&mut st, "ctrl+z");
    }
    assert_eq!(*st.p, project());

    // By key and by the head of the lane, at the playhead.
    for head in [false, true] {
        let mut st = with(project());
        st.go_to(5_000.0);
        let add = |st: &mut Studio| match head {
            true => {
                let e = st.view("editor", SCREEN);
                assert_eq!(ui::acts_on(&e, "st_lane_write", 1), ui::Acts::Press);
                let _ = st.update(Msg::Do(Action::Write));
            }
            false => assert!(key(st, "shift+g")),
        };
        add(&mut st);
        assert_eq!((words(&st), st.sel, st.at), (vec![(5_000, 2_500, true)], Sel::Line(0), 5_260.0));
        // Again there: the one there is.
        st.select(Sel::None);
        add(&mut st);
        assert_eq!((words(&st).len(), st.sel, st.at), (1, Sel::Line(0), 5_260.0));
        // Words that come one by one are seen when all have.
        let mut st = with(project());
        st.edit("w", |p| p.captions.spoken = "build".into());
        add(&mut st);
        assert_eq!(st.at, 2_200.0);
    }
}

#[test]
fn it_is_said_where_a_click_would_put_a_caption() {
    let mut st = with(project());
    let y = lane_y(&st, lanes::Lane::Captions);
    point(&mut st, PointerPhase::Move, 100.0, y, 0);
    assert_eq!((st.over_line.map(f64::round), st.over_free), (Some(2_000.0), None));
    show(&st);
    let y = lane_y(&st, lanes::Lane::Zooms);
    point(&mut st, PointerPhase::Move, 100.0, y, 0);
    assert!(st.over_line.is_none() && st.over_free.is_some());
}

#[test]
fn what_is_written_by_hand_is_there_after_making_them_again() {
    use super::app::Reply;
    let heard = |at, text: &str| Line { clip: 1, at, len: 900, text: text.into(), words: vec![[0, 400]], ..Default::default() };
    let texts = |st: &Studio| st.p.captions.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    let mut st = with(project());
    st.go_to(4_000.0);
    assert!(key(&mut st, "shift+g"));
    st.arrived(Reply::Captioned(1, Ok(vec![heard(0, "uno"), heard(2_000, "dso")])));
    // One was heard wrong: it is corrected, as the panel does.
    st.select(Sel::Line(2));
    for text in ["", "d", "do", "dos"] {
        type_in(&mut st, "st_line", text);
    }
    assert_eq!((st.p.captions.lines[2].text.as_str(), &st.p.captions.lines[2].words[..]), ("dos", &[[0, 400]][..]));
    st.arrived(Reply::Captioned(1, Ok(vec![heard(0, "UNO"), heard(2_000, "dso"), heard(4_200, "encima"), heard(8_000, "tres")])));
    assert_eq!(texts(&st), ["Texto", "dos", "UNO", "tres"].map(|t| if t == "Texto" { super::app::unwritten() } else { t }));
    // Nobody talks: what was heard goes, what was written stays.
    st.arrived(Reply::Captioned(1, Ok(vec![])));
    assert_eq!(st.p.captions.lines.len(), 2);
}

/// What the field `key` says after a key.
fn type_in(st: &mut Studio, key: &str, text: &str) {
    fn on(e: &ui::Element<Msg>, key: &str, text: &str) -> Option<Msg> {
        match &e.kind {
            ui::Kind::Input { key: k, on_change, .. } if **k == *key => Some(on_change(text.into())),
            _ => (0..ui::child_count(e)).find_map(|i| on(ui::child_at(e, i)?, key, text)),
        }
    }
    let msg = on(&st.view("editor", SCREEN), key, text).expect("no such field");
    let _ = st.update(msg);
}

/// Press and let go of the preview at `x`, `y` of the frame.
fn tap(st: &mut Studio, x: f32, y: f32) {
    let (w, h) = (900.0, 500.0);
    let [fx, fy, fw, fh] = super::stage::frame(st, w, h);
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        let _ = st.update(Msg::Stage(Pointer { phase, x: fx + x * fw, y: fy + y * fh, w, h, button: 1, mods: 0 }));
    }
}

#[test]
fn a_double_click_on_the_picture_puts_one_on_what_was_clicked() {
    let mut st = with(project());
    st.go_to(5_000.0);
    let r = st.laid();
    let on = |u: f32, v: f32| (r[0] + u * r[2], r[1] + v * r[3]);
    let (x, y) = on(0.25, 0.75);
    tap(&mut st, x, y);
    assert!(st.p.zooms.is_empty() && st.sel == Sel::None, "once is nothing");
    tap(&mut st, x, y);
    let z = &st.p.zooms[0];
    assert_eq!((z.at, z.len, z.follow, st.sel, st.panel), (3_500, 3_000, false, Sel::Zoom(0), true));
    assert!((z.x - 0.25).abs() < 0.01 && (z.y - 0.75).abs() < 0.01, "{z:?}");
    // Twice somewhere else, slowly or beside the recording: nothing new.
    st.go_to(9_000.0);
    st.select(Sel::None);
    tap(&mut st, on(0.2, 0.2).0, on(0.2, 0.2).1);
    tap(&mut st, on(0.8, 0.8).0, on(0.8, 0.8).1);
    st.pressed = None;
    tap(&mut st, 0.005, 0.005);
    tap(&mut st, 0.005, 0.005);
    assert_eq!(st.p.zooms.len(), 1);
}

/// A recording on disk, with what the pointer did.
fn recorded(name: &str, log: &str) -> (PathBuf, Project) {
    let dir = std::env::temp_dir().join(format!("nosbar-first-{name}-{}.nosrec", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cursor.jsonl"), log).unwrap();
    let mut p = project();
    p.clips[0].dir = dir.to_string_lossy().into();
    p.clips[1].cursor = false;
    p.fresh = true;
    (dir, p)
}

/// Put with the key, the plus or a click on the lane, it looks at the nearest
/// click; the pointer may be resting on nothing.
#[test]
fn a_new_zoom_looks_at_what_was_done_there() {
    let log = "{\"t\":0,\"x\":0.5,\"y\":0.9}\n{\"t\":3000,\"x\":0.2,\"y\":0.3,\"down\":1}\n{\"t\":3080,\"x\":0.2,\"y\":0.3,\"up\":1}\n{\"t\":3500,\"x\":0.6,\"y\":0.6}\n";
    let (dir, mut p) = recorded("aim", log);
    p.fresh = false;
    for how in ["z", "plus", "lane", "picture"] {
        for (t, near) in [(4_500.0, true), (6_500.0, false)] {
            let mut st = with(p.clone());
            st.go_to(t);
            let x = st.eye().x(t);
            match how {
                "z" => assert!(key(&mut st, "z")),
                "plus" => drop(st.update(Msg::Do(Action::Zoom))),
                "lane" => drag(&mut st, lanes::Lane::Zooms, x, x + 1.0),
                _ => {
                    let r = st.laid();
                    for _ in 0..2 {
                        tap(&mut st, r[0] + 0.7 * r[2], r[1] + 0.6 * r[3]);
                    }
                }
            }
            let z = &st.p.zooms[0];
            let (on, follow) = match (how, near) {
                ("picture", _) => ([0.7, 0.6], false),
                (_, true) => ([0.2, 0.3], false),
                _ => ([0.5, 0.5], true),
            };
            assert!((z.x - on[0]).abs() < 0.01 && (z.y - on[1]).abs() < 0.01 && z.follow == follow, "{how} at {t}: {z:?}");
            // Again there: it is picked, and stays as it was.
            let was = z.clone();
            st.select(Sel::None);
            assert!(key(&mut st, "z") && st.sel == Sel::Zoom(0));
            assert_eq!(st.p.zooms, [was]);
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_new_recording_opens_with_its_zooms_and_only_the_first_time() {
    let log = "{\"t\":0,\"x\":0.5,\"y\":0.5}\n{\"t\":3000,\"x\":0.2,\"y\":0.3,\"down\":1}\n{\"t\":3080,\"x\":0.2,\"y\":0.3,\"up\":1}\n";
    let (dir, mut p) = recorded("on", log);
    // The zoom key was pressed too: that one is the user's.
    let own = Zoom { clip: 1, at: 8_000, len: 1_500, scale: 2.2, ..Default::default() };
    p.zooms = vec![own.clone()];
    let mut st = Studio::new(false);
    st.open(dir.clone(), p.clone()).unwrap();
    assert_eq!(st.p.zooms.iter().map(|z| (z.at, z.auto)).collect::<Vec<_>>(), [(8_000, false), (2_400, true)]);
    // Recorded before there was a choice, but not seen by anybody yet.
    assert_eq!((p.motion.as_str(), st.p.motion.as_str()), ("", "normal"));
    assert!(!st.p.fresh && st.sel == Sel::None);
    // It is kept, as looked at: the next time it is as it was left.
    st.write();
    let kept = library::read(&dir).unwrap();
    assert_eq!((kept.zooms.len(), kept.fresh), (2, false));
    // One step back, and that is kept as well.
    key(&mut st, "ctrl+z");
    assert_eq!(st.p.zooms, [own.clone()]);
    assert!(!st.can(Action::Undo) && st.can(Action::Redo));
    st.write();
    let mut st = Studio::new(false);
    st.open(dir.clone(), library::read(&dir).unwrap()).unwrap();
    assert_eq!(st.p.zooms, [own.clone()]);
    assert!(!st.can(Action::Undo));

    // With the setting off, never: not even once it is on again.
    let mut s = crate::settings::Settings::builtin();
    s.set("recorder.zoom.auto", crate::settings::Val::Bool(false)).unwrap();
    crate::settings::install(s);
    let mut st = Studio::new(false);
    st.open(dir.clone(), p).unwrap();
    assert_eq!(st.p.zooms, [own]);
    st.write();
    crate::settings::install(crate::settings::Settings::builtin());
    assert!(!library::read(&dir).unwrap().fresh);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_zoom_over_a_cut_moves_from_where_it_is_held() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 3_000, len: 4_000, scale: 2.0, ..Default::default() }];
    cut::split(&mut p, 5_000.0);
    let mut st = with(p);
    // Its second half, a second later.
    drag(&mut st, lanes::Lane::Zooms, 300.0, 350.0);
    assert_eq!((st.p.zooms[0].at, st.p.zooms[0].len), (4_000, 4_000));
}

/// The pictures (clip, tenth of a second) under the first blur, of the ones
/// that play.
fn hidden(p: &Project) -> std::collections::BTreeSet<(u32, u64)> {
    let at = |t: f64| cut::at(p, t).map(|(i, c)| (p.timeline[i].clip, c.round() as u64));
    let s = cut::shown(p, &p.annots);
    let mut out = std::collections::BTreeSet::new();
    let mut t = 5.0;
    while t < cut::length(p) {
        if s.iter().any(|s| s.item == 0 && t >= s.from && t < s.to) {
            out.extend(at(t).map(|(clip, c)| (clip, c / 100)));
        }
        t += 10.0;
    }
    out
}

fn blurred(at: u64, len: u64) -> Project {
    let mut p = project();
    p.annots = vec![Annot { clip: 1, at, len, kind: AnnotKind::Blur, w: 0.2, h: 0.2, strength: 0.6, ..Default::default() }];
    p
}

#[test]
fn a_blur_stays_over_what_it_hides_whatever_is_done_under_it() {
    use lanes::Lane;
    let blur = |st: &Studio| (st.p.annots[0].clip, st.p.annots[0].at, st.p.annots[0].len);
    let base = blurred(3_000, 5_000);
    let was = hidden(&base);
    assert_eq!(was.len(), 50);
    let mut st = with(base);
    let check = |st: &mut Studio, what: &str| {
        assert_eq!(blur(st), (1, 3_000, 5_000), "{what}");
        // What plays now and was hidden is hidden, and nothing else is.
        let mut all = (*st.p).clone();
        (all.annots[0].at, all.annots[0].len) = (0, 10_000);
        let plays: std::collections::BTreeSet<_> = hidden(&all);
        assert_eq!(hidden(&st.p), was.intersection(&plays).copied().collect(), "{what}");
    };
    // Cut in the middle of it, twice.
    st.go_to(5_000.0);
    key(&mut st, "s");
    st.go_to(6_000.0);
    key(&mut st, "s");
    check(&mut st, "split");
    // The end of the first piece, over it, and the start of the one after.
    drag(&mut st, Lane::Video, 249.0, 219.0);
    check(&mut st, "trim the end");
    st.select(Sel::Piece(1));
    key(&mut st, "delete");
    check(&mut st, "delete");
    st.select(Sel::Piece(1));
    st.act(Action::Faster);
    st.act(Action::Faster);
    check(&mut st, "faster");
    key(&mut st, "alt+left");
    check(&mut st, "order");
    st.go_to(1_000.0);
    key(&mut st, "q");
    check(&mut st, "trim the start");
    st.select(Sel::Piece(0));
    key(&mut st, "ctrl+d");
    st.act(Action::Slower);
    check(&mut st, "twice");
    while st.can(Action::Undo) {
        key(&mut st, "ctrl+z");
        check(&mut st, "undo");
    }
    while st.can(Action::Redo) {
        key(&mut st, "ctrl+shift+z");
        check(&mut st, "redo");
    }
}

#[test]
fn a_blur_is_stretched_over_a_cut() {
    // [0-4 | 7-10 at double speed | clip 2]: 0.05 px each ms, 200 px and 75.
    let mut p = blurred(2_000, 1_500);
    cut::split(&mut p, 4_000.0);
    (p.timeline[1].from, p.timeline[1].speed) = (7_000, 2.0);
    let mut st = with(p);
    let per = 700.0 / cut::length(&st.p) as f32;
    let x = |t: f32| t * per;
    // Its end, to the middle of the second piece: there it is.
    drag(&mut st, lanes::Lane::Annots, x(3_500.0) - 1.0, x(4_600.0) - 1.0);
    let ends = |st: &Studio| st.p.annots[0].at + st.p.annots[0].len;
    assert!(st.p.annots[0].at == 2_000 && ends(&st).abs_diff(8_200) < 60, "{:?}", st.p.annots[0]);
    let at = cut::shown(&st.p, &st.p.annots).last().unwrap().to;
    assert!((at - 4_600.0).abs() < 30.0, "{at}");
    // Back into the first one.
    drag(&mut st, lanes::Lane::Annots, x(4_600.0) - 1.0, x(3_000.0) - 1.0);
    assert!(st.p.annots[0].at == 2_000 && ends(&st).abs_diff(3_000) < 60, "{:?}", st.p.annots[0]);
}

#[test]
fn a_blur_whose_end_was_cut_out_is_not_moved_by_that_end() {
    let mut p = blurred(2_000, 4_000);
    cut::split(&mut p, 4_000.0);
    p.timeline[1].from = 7_000;
    let mut st = with(p);
    let per = 700.0 / cut::length(&st.p) as f32;
    // What is seen of it ends at the cut, 4 s, and that is what is taken.
    drag(&mut st, lanes::Lane::Annots, 4_000.0 * per - 2.0, 5_000.0 * per - 2.0);
    let a = &st.p.annots[0];
    assert!(a.at == 2_000 && (a.at + a.len).abs_diff(8_000) < 60, "{a:?}");
}

#[test]
fn a_blur_is_for_all_the_video_with_one_click() {
    let mut st = with(project());
    st.go_to(5_000.0);
    st.act(Action::Blur);
    let click = |st: &mut Studio, i: u8| {
        let el = ui::tween::at_rest(|| st.view("editor", SCREEN));
        let msg = clicked(&el, &format!("st_a_lasts3_{i}")).unwrap();
        let _ = st.update(msg);
    };
    let n = |st: &Studio| cut::shown(&st.p, &st.p.annots).iter().map(|s| s.to - s.from).sum::<f64>();
    assert_eq!(n(&st), 2_000.0);
    click(&mut st, 1);
    assert_eq!(n(&st), 10_000.0);
    click(&mut st, 2);
    assert_eq!((n(&st), st.p.annots.len()), (14_000.0, 1));
    // More video after: that too.
    st.select(Sel::Piece(1));
    key(&mut st, "ctrl+d");
    assert_eq!(n(&st), 18_000.0);
    key(&mut st, "ctrl+z");
    // Held by the middle it has nowhere to go; by its end it does.
    show(&st);
    st.lane_w.set(700.0 + lanes::RIGHT);
    drag(&mut st, lanes::Lane::Annots, 300.0, 340.0);
    assert!(st.p.annots[0].all && st.p.annots.len() == 1);
    drag(&mut st, lanes::Lane::Annots, 699.0, 600.0);
    let long = cut::shown(&st.p, &st.p.annots);
    assert!((n(&st) - 12_000.0).abs() < 60.0 && long.iter().all(|s| s.to < 12_060.0), "{long:?}");
}

#[test]
fn suggestions_are_kept_or_dropped() {
    let mut p = project();
    let z = |at, auto| Zoom { clip: 1, at, len: 1_000, scale: 2.0, auto, ..Default::default() };
    p.zooms = vec![z(0, true), z(2_000, false), z(4_000, true), z(6_000, true)];
    let mut st = with(p);
    st.select(Sel::Zoom(0));
    assert_eq!(st.offers()[0], Action::Keep);
    key(&mut st, "k");
    assert!(!st.p.zooms[0].auto);
    // Touching one keeps it.
    drag(&mut st, lanes::Lane::Zooms, 225.0, 230.0);
    assert!(!st.p.zooms[2].auto);
    key(&mut st, "shift+delete");
    assert_eq!(st.p.zooms.len(), 3);
}

#[test]
fn all_the_zooms_go_in_one_step() {
    let mut p = project();
    let z = |at, auto| Zoom { clip: 1, at, len: 1_000, scale: 2.0, auto, ..Default::default() };
    p.zooms = vec![z(0, true), z(2_000, false), z(4_000, true)];
    let mut st = with(p.clone());
    st.select(Sel::Zoom(1));
    assert!(st.offers().contains(&Action::Empty));
    key(&mut st, "ctrl+shift+delete");
    assert_eq!((st.p.zooms.len(), st.sel, st.can(Action::Empty)), (0, Sel::None, false));
    key(&mut st, "ctrl+z");
    assert_eq!(st.p.zooms, p.zooms);
}

/// The same keys, for whatever is picked; with nothing picked, nothing.
#[test]
fn the_lane_of_what_is_picked_is_emptied_and_no_other() {
    let mut p = project();
    p.clips.iter_mut().for_each(|c| c.camera = true);
    p.zooms = vec![Zoom { clip: 1, at: 0, len: 1_000, scale: 2.0, ..Default::default() }];
    p.annots = vec![Annot { clip: 1, at: 0, len: 900, ..Default::default() }, Annot { clip: 1, at: 2_000, len: 900, ..Default::default() }];
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 900, text: "a".into(), ..Default::default() }];
    p.sounds = vec![Sound { file: "/a/m.mp3".into(), to: 900, volume: 1.0, ..Default::default() }];
    p.moments = vec![Moment { clip: 1, at: 0, len: 900, how: MomentKind::Full }];
    let mut st = with(p.clone());
    let left = |st: &Studio| [st.p.zooms.len(), st.p.moments.len(), st.p.annots.len(), st.p.captions.lines.len(), st.p.sounds.len()];
    key(&mut st, "ctrl+shift+delete");
    assert_eq!((left(&st), left(&with(p.clone()))), ([1, 1, 2, 1, 1], [1, 1, 2, 1, 1]));
    let picks = [Sel::Zoom(0), Sel::Moment(0), Sel::Annot(1), Sel::Line(0), Sel::Sound(0)];
    for (i, sel) in picks.into_iter().enumerate() {
        st.select(sel);
        assert!(key(&mut st, "ctrl+shift+delete"), "{sel:?}");
        assert!((0..5).all(|k| (left(&st)[k] == 0) == (k <= i)), "{sel:?}: {:?}", left(&st));
    }
    for _ in 0..5 {
        key(&mut st, "ctrl+z");
    }
    assert_eq!(*st.p, p);
}

#[test]
fn each_zoom_moves_its_way_or_like_all_of_them() {
    fn press(st: &mut Studio, name: &str) {
        let msg = clicked(&super::side::panel(st, 700.0), name).unwrap_or_else(|| panic!("no {name}"));
        let _ = st.update(msg);
    }
    let mut p = project();
    let z = |at, auto| Zoom { clip: 1, at, len: 1_000, scale: 2.0, auto, ..Default::default() };
    p.zooms = vec![z(0, true), z(2_000, true), z(4_000, false)];
    let ways = |st: &Studio| (st.p.motion.clone(), st.p.zooms.iter().map(|z| z.motion.clone()).collect::<Vec<_>>().join(","));
    // From before: as it was, and the three there are.
    let mut st = with(p);
    st.select(Sel::Zoom(1));
    press(&mut st, "st_z_motion_3");
    assert_eq!(ways(&st), (String::new(), ",quick,".into()));
    // Choosing how it moves is to keep it.
    assert_eq!(st.p.zooms.iter().map(|z| z.auto).collect::<Vec<_>>(), [true, false, false]);
    press(&mut st, "st_z_motion_all");
    assert_eq!(ways(&st), ("quick".into(), ",,".into()));
    // Now they are three, and the one of all of them is not written in each.
    press(&mut st, "st_z_motion_0");
    assert_eq!(ways(&st), ("quick".into(), ",calm,".into()));
    press(&mut st, "st_z_motion_2");
    assert_eq!(ways(&st), ("quick".into(), ",,".into()));
    assert_eq!(geo::motion(&st.p, &st.p.zooms[0]), crate::services::recorder::render::Motion::of("quick"));
}

#[test]
fn what_goes_both_ways_shows_which_way() {
    use crate::ui::icons as ic;
    let mut p = project();
    p.sounds = vec![Sound { to: 2_000, volume: 1.0, ..Default::default() }];
    let mut st = with(p);
    for s in [Sel::Piece(0), Sel::Sound(0)] {
        st.select(s);
        assert_eq!((st.icon(Action::Mute), st.name(Action::Mute)), (ic::MUTE, Action::Mute.name()));
        st.act(Action::Mute);
        assert_eq!(st.icon(Action::Mute), ic::VOLUME);
        assert_ne!(st.name(Action::Mute), Action::Mute.name());
        st.act(Action::Mute);
        assert_eq!(st.icon(Action::Mute), ic::MUTE);
    }
    assert_eq!((st.icon(Action::Panel), st.icon(Action::Full)), (ic::PANEL_OPEN, ic::FULLSCREEN));
    st.act(Action::Panel);
    st.win.fullscreen = true;
    assert_eq!((st.icon(Action::Panel), st.icon(Action::Full)), (ic::PANEL_CLOSED, ic::FULLSCREEN_EXIT));
}

#[test]
fn a_picture_is_held_with_a_key_and_given_back_with_another() {
    let mut st = with(project());
    st.go_to(4_000.0);
    st.act(Action::Freeze);
    assert_eq!((st.sel, st.p.timeline.len(), cut::length(&st.p)), (Sel::Piece(1), 4, 16_000.0));
    // It neither moves nor sounds, and it is held already.
    for a in [Action::Freeze, Action::Faster, Action::Normal, Action::Mute] {
        assert!(!st.can(a), "{a:?}");
    }
    // What is put next is on it.
    st.act(Action::Text);
    let a = st.p.annots.last().unwrap();
    assert_eq!(a.clip, st.p.timeline[1].clip);
    st.act(Action::Undo);
    st.act(Action::Undo);
    assert_eq!(*st.p, project());
}

#[test]
fn what_is_picked_is_deleted_and_doubled() {
    let mut p = project();
    p.sounds = vec![Sound { at: 1_000, to: 2_000, volume: 1.0, ..Default::default() }];
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 2_000, text: "a".into(), ..Default::default() }];
    p.annots = vec![Annot { clip: 1, at: 0, len: 3_000, kind: AnnotKind::Blur, w: 0.2, h: 0.2, ..Default::default() }];
    let mut st = with(p);
    for s in [Sel::Sound(0), Sel::Line(0), Sel::Annot(0), Sel::Piece(0)] {
        st.select(s);
        key(&mut st, "ctrl+d");
        assert_ne!(st.sel, s);
    }
    assert_eq!((st.p.sounds[1].at, st.p.captions.lines[1].at, st.p.annots.len(), st.p.timeline.len()), (3_000, 2_000, 2, 3));
    for s in [Sel::Sound(1), Sel::Line(1), Sel::Annot(1), Sel::Piece(1)] {
        st.select(s);
        key(&mut st, "delete");
        assert_eq!(st.sel, Sel::None);
    }
    assert_eq!((st.p.sounds.len(), st.p.captions.lines.len(), st.p.annots.len(), st.p.timeline.len()), (1, 1, 1, 2));
    // The last piece stays.
    for _ in 0..3 {
        st.select(Sel::Piece(0));
        key(&mut st, "delete");
    }
    assert_eq!(st.p.timeline.len(), 1);
}

#[test]
fn the_line_is_seen_closer_around_the_pointer() {
    let mut st = with(project());
    let before = st.eye().t(300.0);
    let y = lane_y(&st, lanes::Lane::Video);
    let _ = st.update(Msg::Lanes(Pointer { phase: PointerPhase::Scroll(ScrollDir::Up), x: 300.0, y, w: 712.0, h: 300.0, button: 0, mods: 4 }));
    ui::tween::forget("editor");
    st.line.was = None;
    let eye = st.eye();
    assert!((eye.per - 0.0625).abs() < 1e-4 && (eye.t(300.0) - before).abs() < 1.0, "{eye:?}");
    // As far as it goes, and all of it again.
    for _ in 0..40 {
        point(&mut st, PointerPhase::Pinch(0.8), 300.0, y, 0);
    }
    assert!(st.line.per.is_none());
}

#[test]
fn it_writes_itself_down() {
    let dir = std::env::temp_dir().join(format!("nosbar-studio-{}.nosrec", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = Studio::new(false);
    st.open(dir.clone(), project()).unwrap();
    assert!(st.on_timer("save").is_empty() && !dir.join("project.json").exists());
    st.edit("pad", |p| p.frame.pad = [0.2; 4]);
    let armed = st.take_effects().iter().any(|e| matches!(e, ui::Effect::Timer { id: "save", .. }));
    assert!(armed);
    let _ = st.on_timer("save");
    let on_disk = |d: &std::path::Path| serde_json::from_slice::<Project>(&std::fs::read(d.join("project.json")).unwrap()).unwrap();
    assert_eq!(on_disk(&dir), *st.p);
    // Closing does not wait for the timer.
    st.edit("pad", |p| p.frame.pad = [0.1; 4]);
    let _ = st.on_outside_click("editor");
    assert_eq!(on_disk(&dir).frame.pad, [0.1; 4]);
    std::fs::remove_dir_all(&dir).unwrap();
    let _ = library::folder();
}

#[test]
fn what_is_written_under_it_comes_in() {
    let dir = std::env::temp_dir().join(format!("nosbar-studio-under-{}.nosrec", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = Project { version: crate::services::recorder::project::VERSION, ..project() };
    library::write(&dir, &base).unwrap();
    let mut st = Studio::new(false);
    st.open(dir.clone(), base.clone()).unwrap();
    // Captions made by the command while a side was being moved here.
    st.edit("pad", |p| p.frame.pad = [0.2; 4]);
    let mut other = base;
    other.captions.lines = vec![crate::services::recorder::project::Line { clip: 1, at: 100, len: 900, text: "one\ntwo".into(), ..Default::default() }];
    other.captions.on = true;
    library::write(&dir, &other).unwrap();
    st.write();
    let now = library::read(&dir).unwrap();
    assert_eq!((now.frame.pad, now.captions.lines.len(), &now), ([0.2; 4], 1, &*st.p));
    // And it is one step.
    st.act(Action::Undo);
    assert_eq!((st.p.frame.pad, st.p.captions.on), ([0.2; 4], false));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_recording_with_another_name_is_followed_by_every_step() {
    let folder = std::env::temp_dir().join(format!("nosbar-studio-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let make = |name: &str| {
        let dir = folder.join(format!("{name}.nosrec"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(library::SCREEN), b"x").unwrap();
        let clip = crate::services::recorder::project::Clip { dir: dir.to_string_lossy().into_owned(), ..cut::tests::clip(1, 5_000) };
        let line = vec![crate::services::recorder::project::Piece { clip: 1, to: 5_000, ..Default::default() }];
        library::write(&dir, &Project { version: crate::services::recorder::project::VERSION, clips: vec![clip], timeline: line, ..Default::default() }).unwrap();
        dir
    };
    let (a, b) = (make("A"), make("B"));
    let mut st = Studio::new(false);
    st.open(b.clone(), library::read(&b).unwrap()).unwrap();
    st.edit("clip", |p| {
        cut::add_clip(p, library::clips(&a).unwrap().remove(0), None);
    });
    st.edit("pad", |p| p.frame.pad = [0.2; 4]);
    st.write();
    // Called something else, by another window or by this one.
    let new = library::rename(&folder, &a, "Other").unwrap();
    st.take_in();
    let there = |p: &Project| p.clips.iter().all(|c| library::video(c).is_file());
    assert!(there(&st.p) && st.p.clips[1].dir == new.to_string_lossy());
    // One step is the padding, not the name.
    st.act(Action::Undo);
    assert_eq!((st.p.frame.pad, st.p.clips.len()), (Project::default().frame.pad, 2));
    assert!(there(&st.p));
    st.write();
    assert!(there(&library::read(&b).unwrap()));
    st.act(Action::Undo);
    assert_eq!(st.p.clips.len(), 1);
    st.act(Action::Redo);
    assert!(there(&st.p) && st.p.clips.len() == 2);
    // Its own name: what was done can still be undone.
    st.write();
    let mine = library::rename(&folder, &b, "Mine").unwrap();
    st.renamed(&b, &mine);
    st.act(Action::Redo);
    assert_eq!((st.p.frame.pad, st.dir.as_deref()), ([0.2; 4], Some(mine.as_path())));
    st.write();
    assert!(!b.exists() && there(&library::read(&mine).unwrap()));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_caption_has_two_rows() {
    use super::side::{one_text, two_rows};
    assert_eq!(two_rows("one\ntwo"), ["one", "two"]);
    assert_eq!(two_rows("one"), ["one", ""]);
    for t in ["one\ntwo", "one", ""] {
        assert_eq!(one_text(two_rows(t)), t);
    }
    assert_eq!(one_text(["".into(), "two".into()]), "two");
}

#[test]
fn keys_do_not_steal_what_is_being_typed() {
    let mut st = with(project());
    let typed = |keys: &str| {
        let c = Chord::parse(keys).unwrap();
        ShortcutKey { sym: c.sym, code: 0, mods: c.mods, release: false, typing: true }
    };
    for k in ["s", "space", "delete", "ctrl+z", "left"] {
        assert!(matches!(st.on_shortcut("editor", typed(k)), ShortcutStep::Ignore), "{k}");
    }
    assert!(matches!(st.on_shortcut("editor", typed("ctrl+e")), ShortcutStep::Ran(_)));
    assert_eq!(st.tab, Tab::Export);
}

#[test]
fn a_shortcut_is_changed_by_pressing_it() {
    let mut st = with(project());
    let _ = st.update(Msg::Rebind(Action::Split));
    assert!(key(&mut st, "ctrl+k"));
    assert_eq!((st.rebind, st.keys.says(Action::Split)), (None, "Ctrl+K".into()));
    st.go_to(3_000.0);
    key(&mut st, "ctrl+k");
    assert_eq!(st.p.timeline.len(), 3);
    // Escape leaves it as it was.
    let _ = st.update(Msg::Rebind(Action::Split));
    let esc = ShortcutKey { sym: 0xff1b, code: 0, mods: 0, release: false, typing: false };
    let _ = st.on_shortcut("editor", esc);
    assert_eq!((st.rebind, st.keys.says(Action::Split)), (None, "Ctrl+K".into()));
}

#[test]
fn a_new_annotation_is_seen_at_the_playhead() {
    let mut st = with(project());
    st.go_to(1_000.0);
    let _ = st.update(Msg::Do(Action::Arrow));
    assert_eq!((st.p.annots[0].at, st.at), (740, 1_000.0));
    // With no room before, the playhead goes to where it is all in.
    st.go_to(0.0);
    let _ = st.update(Msg::Do(Action::Blur));
    assert_eq!((st.p.annots[1].at, st.at), (0, 260.0));
}

#[test]
fn a_zoom_is_seen_while_it_is_made_and_changed() {
    let mut st = with(project());
    st.go_to(3_000.0);
    let _ = st.update(Msg::Do(Action::Zoom));
    let z = st.p.zooms.last().unwrap().clone();
    assert!(z.at <= 3_000 && z.at + z.len > 3_000);
    let mid = st.at;
    st.go_to(0.0);
    let i = st.p.zooms.len() - 1;
    st.select(Sel::Zoom(i));
    let _ = st.update(Msg::Edit("st_z_scale", std::sync::Arc::new(move |p| p.zooms[i].scale = 3.0)));
    assert_eq!((st.at, st.p.zooms[i].scale), (mid, 3.0));
}

#[test]
fn what_is_around_is_seen_while_it_is_changed() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 1_000, len: 3_000, scale: 2.0, ..Default::default() }];
    let mut st = with(p);
    st.go_to(2_000.0);
    assert_eq!(st.seen().zooms.len(), 1);
    st.edit("corners", |p| p.frame.radius = 0.4);
    assert!(st.seen().zooms.is_empty() && st.p.zooms.len() == 1);
    st.go_to(2_100.0);
    assert_eq!(st.seen().zooms.len(), 1);
}

#[test]
fn a_format_is_one_step_and_the_original_comes_back() {
    let mut p = project();
    p.clips[0].camera = true;
    (p.frame.pad, p.frame.crop) = ([0.1, 0.0, 0.1, 0.0], [0.1, 0.1, 0.8, 0.8]);
    let mut st = with(p.clone());
    let pick = |st: &mut Studio, step, name: &'static str| drop(st.update(Msg::Edit(step, std::sync::Arc::new(move |p| crate::services::recorder::formats::choose(p, name)))));
    pick(&mut st, "st_format_reels", "reels");
    assert_eq!((crate::studio::size(&st.p), st.p.frame.layout.as_str()), ((1080, 1920), "stack"));
    // Shown as it will be, but not small.
    let seen = st.seen();
    assert_eq!((seen.export.width, seen.frame.layout.as_str()), (0, "stack"));
    pick(&mut st, "st_format_square", "square");
    st.edit("pad", |p| p.frame.pad = [0.0; 4]);
    st.act(Action::Undo);
    st.act(Action::Undo);
    assert_eq!(crate::studio::size(&st.p), (1080, 1920));
    st.act(Action::Undo);
    assert_eq!(*st.p, p);
    st.act(Action::Redo);
    pick(&mut st, "st_format_original", "original");
    assert_eq!(*st.p, p);
}

#[test]
fn a_tall_frame_is_aimed_at_and_cropped_with_all_of_the_recording_there() {
    let mut p = project();
    p.zooms = vec![Zoom { clip: 1, at: 1_000, len: 3_000, scale: 2.0, x: 0.5, y: 0.5, ..Default::default() }];
    crate::services::recorder::formats::choose(&mut p, "reels");
    assert_eq!(p.frame.layout, "fill");
    let mut st = with(p);
    st.go_to(2_000.0);
    st.select(Sel::Zoom(0));
    assert_eq!((st.seen().frame.layout.as_str(), st.p.frame.layout.as_str()), ("fit", "fill"));
    st.select(Sel::None);
    assert_eq!(st.seen().frame.layout, "fill");
    let _ = st.update(Msg::Crop(true));
    assert_eq!(crate::studio::size(&st.seen()), (1920, 1080));
}

#[test]
fn escape_goes_back_one_thing_at_a_time() {
    let mut st = with(project());
    st.select(Sel::Piece(0));
    st.open_menu((10.0, 10.0));
    let esc = |st: &mut Studio| drop(st.on_key("editor", KeyPress::Escape));
    esc(&mut st);
    assert!(st.menu.is_none() && st.sel == Sel::Piece(0));
    esc(&mut st);
    assert_eq!(st.sel, Sel::None);
    esc(&mut st);
    assert!(st.dir.is_some());
}

/// Every page of the panel, with and without things picked, at both ends of
/// the sizes it can have.
#[test]
fn every_page_fits_in_the_window() {
    let mut p = project();
    p.clips[0].system = Some(0);
    p.clips[0].mic = Some(1);
    p.clips[0].camera = true;
    p.zooms = vec![Zoom { clip: 1, at: 1_000, len: 2_000, scale: 2.0, auto: true, ..Default::default() }, Zoom { clip: 1, at: 5_000, len: 2_000, scale: 2.0, auto: true, ..Default::default() }];
    let kinds = [AnnotKind::Text, AnnotKind::Arrow, AnnotKind::Image, AnnotKind::Blur];
    p.annots = kinds.iter().map(|k| Annot { clip: 1, at: 0, len: 3_000, kind: *k, x: 0.1, y: 0.1, w: 0.3, h: 0.2, text: "Hola".into(), ..Default::default() }).collect();
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 2_000, text: "una línea".into(), ..Default::default() }];
    p.captions.on = true;
    p.sounds = vec![Sound { file: "/a/b.mp3".into(), to: 5_000, volume: 1.0, ..Default::default() }];
    let mut st = with(p);
    st.models = super::models();
    let look = |st: &Studio, what: &str| {
        for (w, h) in [(1280, 820), (1920, 1160), (900, 620), (640, 480)] {
            let el = ui::tween::at_rest(|| st.view("editor", Screen { width: w, height: h }));
            assert_eq!(ui::unsound(&el, w as f32, h as f32), None, "{what} at {w}x{h}");
        }
    };
    for t in [Tab::Background, Tab::Pointer, Tab::Camera, Tab::Captions, Tab::Export] {
        st.tab = t;
        look(&st, &format!("{t:?}"));
    }
    st.tab = Tab::Captions;
    for how in ["mark", "build"] {
        st.edit("w", |p| p.captions.spoken = how.into());
        look(&st, how);
    }
    for (b, name) in [("gradient", "gradient"), ("color", "color"), ("image", "image"), ("video", "video")] {
        st.tab = Tab::Background;
        st.edit("b", |p| p.frame.background = b.into());
        look(&st, name);
    }
    for s in [Sel::Piece(0), Sel::Piece(1), Sel::Zoom(0), Sel::Annot(0), Sel::Annot(1), Sel::Annot(2), Sel::Annot(3), Sel::Line(0), Sel::Sound(0)] {
        st.select(s);
        look(&st, &format!("{s:?}"));
        st.open_menu((1_200.0, 700.0));
        look(&st, &format!("menu of {s:?}"));
        st.menu = None;
    }
    let _ = st.update(Msg::Do(Action::Keys));
    look(&st, "shortcuts");
    let _ = st.update(Msg::Do(Action::Keys));
    let _ = st.update(Msg::Crop(true));
    look(&st, "crop");
    let _ = st.update(Msg::CropDone(true));
    let _ = st.update(Msg::Do(Action::Library));
    assert!(st.library);
    look(&st, "library");
}

/// What a click on `key` says.
pub(super) fn clicked(el: &ui::Element<Msg>, key: &str) -> Option<Msg> {
    if el.key.as_deref() == Some(key) {
        return el.on_click.clone();
    }
    let children: Vec<&ui::Element<Msg>> = match &el.kind {
        ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().collect(),
        ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).collect(),
        ui::Kind::Scroll { child, .. } => vec![child],
        _ => Vec::new(),
    };
    children.into_iter().find_map(|c| clicked(c, key))
}

/// Where `key` is in the tree, which is what a drag holds on to.
fn way(el: &ui::Element<Msg>, key: &str) -> Option<Vec<usize>> {
    if el.key.as_deref() == Some(key) {
        return el.on_pointer.is_some().then(Vec::new);
    }
    let children: Vec<&ui::Element<Msg>> = match &el.kind {
        ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().collect(),
        ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).collect(),
        ui::Kind::Scroll { child, .. } => vec![child],
        _ => Vec::new(),
    };
    children.iter().enumerate().find_map(|(i, c)| {
        let mut rest = way(c, key)?;
        rest.insert(0, i);
        Some(rest)
    })
}

#[test]
fn a_drag_is_not_lost_when_what_is_drawn_changes() {
    let mut st = with(project());
    let at = |st: &Studio, key: &str| way(&st.view("editor", SCREEN), key).unwrap_or_else(|| panic!("no {key}"));
    let (line, stage) = (at(&st, "st_lanes"), at(&st, "st_stage"));
    let y = lane_y(&st, lanes::Lane::Video);
    point(&mut st, PointerPhase::Down, 100.0, y, 1);
    for x in [110.0, 300.0, 690.0] {
        point(&mut st, PointerPhase::Move, x, y, 0);
        assert_eq!((at(&st, "st_lanes"), at(&st, "st_stage")), (line.clone(), stage.clone()));
    }
    point(&mut st, PointerPhase::Up, 690.0, y, 1);
    assert_eq!((at(&st, "st_lanes"), at(&st, "st_stage")), (line, stage));
}

#[test]
fn the_camera_stays_in_its_margin_where_it_is_let_go_of() {
    let mut p = project();
    p.clips[0].camera = true;
    (p.camera.x, p.camera.y) = (0.99, 0.99);
    let mut st = with(p);
    st.tab = Tab::Camera;
    show(&st);
    // The whole of the preview is 1600 by 900: a pixel is a pixel.
    let at = |phase, x: f32, y: f32| Msg::Stage(Pointer { phase, x, y, w: 1600.0, h: 900.0, button: 1, mods: 0 });
    let c = st.p.camera.clone();
    let half = c.size * 900.0 / 2.0 + c.margin * 900.0;
    // It is drawn in from the corner it asks for, and caught there.
    for (phase, x, y) in [(PointerPhase::Down, 1600.0 - half, 900.0 - half), (PointerPhase::Move, 800.0, 300.0), (PointerPhase::Move, 200.0, 300.0), (PointerPhase::Up, 200.0, 300.0)] {
        let _ = st.update(at(phase, x, y));
    }
    let c = &st.p.camera;
    assert!((c.x * 1600.0 - 200.0).abs() < 2.0 && (c.y * 900.0 - 300.0).abs() < 2.0, "{} {}", c.x, c.y);
    for (phase, x, y) in [(PointerPhase::Down, 200.0, 300.0), (PointerPhase::Move, -900.0, 5_000.0), (PointerPhase::Up, 0.0, 0.0)] {
        let _ = st.update(at(phase, x, y));
    }
    assert!((st.p.camera.x * 1600.0 - half).abs() < 1.0 && (st.p.camera.y * 900.0 - 900.0 + half).abs() < 1.0);
    key(&mut st, "ctrl+z");
    key(&mut st, "ctrl+z");
    assert_eq!(st.p.camera.x, 0.99);
}

/// Smaller or bigger for a zoom, it is caught where it is seen and goes as far
/// as the pointer; in a moment of its own there is nothing to catch.
#[test]
fn the_camera_goes_with_the_pointer_inside_of_a_zoom() {
    use crate::services::recorder::render::webcam::seen;
    for (react, by) in [("shrink", 0.5), ("grow", 0.4)] {
        let mut p = filmed();
        p.zooms = vec![Zoom { clip: 1, at: 0, len: 9_000, scale: 2.0, x: 0.5, y: 0.5, ..Default::default() }];
        (p.camera.react, p.camera.react_by, p.camera.x, p.camera.y) = (react.into(), by, 0.8, 0.7);
        let mut st = with(p);
        st.tab = Tab::Camera;
        st.go_to(4_000.0);
        let shape = f64::from(st.camera_shape.1);
        let mid = |st: &Studio| seen(&st.p, st.at, shape).map(|b| ((b[0] + b[2] / 2.0) * 1600.0, (b[1] + b[3] / 2.0) * 900.0)).unwrap();
        let mut drag = |from: (f32, f32), to: (f32, f32)| {
            for (phase, (x, y)) in [(PointerPhase::Down, from), (PointerPhase::Move, to), (PointerPhase::Up, to)] {
                let _ = st.update(Msg::Stage(Pointer { phase, x, y, w: 1600.0, h: 900.0, button: 1, mods: 0 }));
            }
            mid(&st)
        };
        let from = drag((10.0, 10.0), (10.0, 10.0));
        // Not to the middle, that pulls it.
        let to = drag(from, (from.0 - 400.0, from.1 - 300.0));
        assert!((from.0 - 400.0 - to.0).abs() < 3.0 && (from.1 - 300.0 - to.1).abs() < 3.0, "{react} {from:?} {to:?}");
        st.edit("m", |p| p.moments.push(Moment { clip: 1, at: 0, len: 9_000, how: MomentKind::Full }));
        assert_eq!(seen(&st.p, st.at, shape), None);
        show(&st);
    }
}

/// Something else behind who is in the webcam: asked for, made next to the
/// rest, and left in the middle.
#[test]
fn the_room_is_changed_and_what_it_takes_is_made() {
    use super::app::Reply;
    let dir = std::env::temp_dir().join(format!("nosbar-room-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("camera.mkv"), "x").unwrap();
    let mut p = project();
    (p.clips[0].camera, p.clips[0].dir) = (true, dir.to_string_lossy().into_owned());
    let mut st = with(p);
    assert!(st.matting.is_none() && !st.room.missing);
    // The model is not here, and it is asked for: it comes with the rest.
    key(&mut st, "shift+b");
    assert_eq!((st.p.camera.room.as_str(), st.tab, st.room.missing, st.room.model), ("blur", Tab::Camera, true, false));
    show(&st);
    let stop = st.matting.as_ref().unwrap().stop.clone();
    st.arrived(Reply::Matting(stop.clone(), 0.4));
    assert_eq!(st.matting.as_ref().unwrap().done, 0.4);
    // Another way to show the same people: the same work.
    key(&mut st, "shift+b");
    assert!(st.p.camera.room == "none" && std::sync::Arc::ptr_eq(&stop, &st.matting.as_ref().unwrap().stop));
    // It could not be: it is said, and it is not tried again by itself.
    st.arrived(Reply::Matted(stop, Err("no net".into())));
    assert!(st.matting.is_none() && st.room.missing && st.toast.as_ref().is_some_and(|t| t.error && t.text == "no net"));
    st.edit("size", |p| p.camera.size = 0.4);
    assert!(st.matting.is_none());
    show(&st);
    // By hand it is, and to stop it is to leave the room as it was.
    let _ = st.update(Msg::RoomMake);
    let stop = st.matting.as_ref().unwrap().stop.clone();
    let _ = st.update(Msg::RoomStop);
    assert!(st.p.camera.room.is_empty() && stop.load(std::sync::atomic::Ordering::Relaxed));
    st.toast = None;
    st.arrived(Reply::Matted(stop, Err("stopped".into())));
    assert!(st.matting.is_none() && st.toast.is_none() && !st.room.missing);
    // What another project was waiting for is nothing to this one.
    let _ = st.update(Msg::Room("none"));
    st.arrived(Reply::Matted(Default::default(), Ok(())));
    assert!(st.matting.is_some());
    // A color, or the background of the video.
    let _ = st.update(Msg::Paint(super::app::Ink::Room, [1, 2, 3, 255]));
    assert_eq!((st.p.camera.room_color.as_str(), st.ink(super::app::Ink::Room)), ("#010203ff", [1, 2, 3, 255]));
    show(&st);
    // Without a webcam there is nothing behind it.
    st.edit("c", |p| p.camera.show = false);
    assert!(!st.can(Action::CameraRoom));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_text_grows_from_its_corner_and_wraps_from_its_side() {
    let mut p = project();
    p.frame.pad = [0.0; 4];
    p.annots = vec![Annot { clip: 1, at: 0, len: 5_000, kind: AnnotKind::Text, x: 0.25, y: 0.25, w: 0.25, h: 0.1, size: 0.08, text: "Hola".into(), ..Default::default() }];
    let mut st = with(p);
    st.select(Sel::Annot(0));
    st.go_to(1_000.0);
    let drag = |st: &mut Studio, from: (f32, f32), to: (f32, f32)| {
        for (phase, (x, y)) in [(PointerPhase::Down, from), (PointerPhase::Move, to), (PointerPhase::Up, to)] {
            let _ = st.update(Msg::Stage(Pointer { phase, x, y, w: 1600.0, h: 900.0, button: 1, mods: 0 }));
        }
        let a = &st.p.annots[0];
        (a.x, a.w, a.size)
    };
    // One line: a tenth of the height.
    let side = drag(&mut st, (800.0, 270.0), (1_000.0, 270.0));
    assert!(side.0 == 0.25 && (side.1 - 0.375).abs() < 1e-3 && side.2 == 0.08, "{side:?}");
    let corner = drag(&mut st, (1_000.0, 315.0), (1_600.0, 405.0));
    assert!((corner.2 - 0.16).abs() < 0.01 && (corner.1 - 0.75).abs() < 0.01 && corner.0 == 0.25, "{corner:?}");
}

#[test]
fn a_clip_that_is_not_there_is_found_or_left_out() {
    let folder = std::env::temp_dir().join(format!("nosbar-hole-{}", std::process::id()));
    let (here, there) = (folder.join("a.nosrec"), folder.join("moved"));
    for d in [&here, &there] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("screen.mkv"), "x").unwrap();
    }
    let piece = |clip, to| crate::services::recorder::project::Piece { clip, to, ..Default::default() };
    let clip = |id| crate::services::recorder::project::Clip { id, ..Default::default() };
    let mut p = Project { clips: vec![clip(1), clip(2)], timeline: vec![piece(1, 4_000), piece(2, 6_000)], ..Project::default() };
    for (c, dir) in p.clips.iter_mut().zip([&here, &folder.join("gone.nosrec")]) {
        (c.dir, c.file, c.len) = (dir.to_string_lossy().into_owned(), "screen.mkv".into(), 6_000);
    }
    let zoom = |clip, at| Zoom { clip, at, len: 1_000, scale: 2.0, ..Zoom::default() };
    p.zooms = vec![zoom(1, 0), zoom(2, 500), zoom(2, 4_500)];
    let mut st = Studio::new(false);
    st.open(here.clone(), p).unwrap();
    st.screen.set(SCREEN);
    assert_eq!((st.missing.clone(), st.holed(), st.can(Action::Export)), (vec![2], true, false));
    assert!(st.hole().is_none(), "the first one is there");
    st.go_to(5_000.0);
    assert_eq!(st.hole().map(|c| c.id), Some(2));
    // Its buttons are not under something that takes the pointer.
    let e = st.view("editor", SCREEN);
    assert!(way(&e, "st_stage").is_none() && matches!(clicked(&e, "st_hole_without"), Some(Msg::Without(2))));
    // An edit before it is found: going back does not lose it again.
    st.edit("frame", |p| p.frame.radius = 3.0);
    let new = crate::services::recorder::project::Clip { len: 5_000, width: 640, height: 400, ..Default::default() };
    st.found(2, &there.join("screen.mkv"), &new);
    assert_eq!((st.holed(), st.can(Action::Export)), (false, true));
    let _ = st.update(Msg::Do(Action::Undo));
    assert_eq!((st.p.frame.radius != 3.0, st.missing.len()), (true, 0), "the old place is back");
    let c = &st.p.clips[1];
    assert_eq!((c.dir.as_str(), c.len, c.width, st.p.timeline[1].to), (there.to_string_lossy().as_ref(), 5_000, 640, 5_000));
    assert_eq!(st.p.zooms.iter().map(|z| (z.clip, z.len)).collect::<Vec<_>>(), [(1, 1_000), (2, 1_000), (2, 500)]);
    // Gone again, and done without: all that was on it goes along.
    std::fs::remove_dir_all(&there).unwrap();
    st.look_for_clips();
    assert!(st.holed());
    let _ = st.update(Msg::Without(2));
    assert_eq!((st.p.clips.len(), st.p.timeline.len(), st.p.zooms.len(), st.holed()), (1, 1, 1, false));
    // Back with it, it is still gone.
    let _ = st.update(Msg::Do(Action::Undo));
    assert!(st.holed() && st.p.clips.len() == 2);
    let _ = st.update(Msg::Do(Action::Redo));
    assert!(!st.holed());
    // The only one there is stays.
    let _ = st.update(Msg::Without(1));
    assert_eq!(st.p.timeline.len(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_library_of_the_clip_button_adds() {
    let mut st = with(project());
    let own = PathBuf::from("/tmp/none.nosrec");
    let open = |st: &mut Studio| st.update(Msg::Shelf(super::app::ShelfMsg::Open(own.clone())));
    let _ = st.update(Msg::Do(Action::Library));
    assert!(st.library && !st.title().contains("none"));
    let _ = open(&mut st);
    assert!(!st.library, "the one that is open is gone back to");
    let _ = st.update(Msg::Do(Action::Clip));
    assert!(st.library && st.title().contains("“none”"), "{}", st.title());
    let _ = open(&mut st);
    assert!(st.library, "it waits for its clips");
    // Back, and the library is the library again.
    let _ = st.update(Msg::Do(Action::Library));
    let _ = st.update(Msg::Do(Action::Library));
    assert!(st.library && !st.title().contains("none"));
}

#[test]
fn the_models_that_listen_are_there_when_they_are_asked_for() {
    let mut st = with(project());
    st.models = vec![("base".into(), 147_900_000, true), ("small".into(), 487_600_000, false)];
    st.tab = Tab::Captions;
    let there = |st: &Studio| clicked(&st.view("editor", SCREEN), "st_model_small");
    assert!(there(&st).is_none());
    let _ = st.update(clicked(&st.view("editor", SCREEN), "st_model").unwrap());
    let _ = st.update(there(&st).unwrap());
    assert_eq!((st.p.captions.model.as_str(), there(&st).is_none()), ("small", true));
    let _ = st.update(Msg::Models);
    assert!(there(&st).is_some());
    let _ = st.on_key("editor", KeyPress::Escape);
    assert!(there(&st).is_none());
}

#[test]
fn a_plain_background_is_never_see_through() {
    let mut p = project();
    (p.frame.background, p.frame.colors) = ("color".into(), vec!["#77767bff".into()]);
    let mut st = with(p);
    let painted = |st: &Studio| -> Vec<[u8; 4]> {
        let e = st.view("editor", SCREEN);
        let all = (0..20).map(|i| format!("st_solid_{i}")).chain(["st_solid_own".into()]);
        all.filter_map(|k| match clicked(&e, &k) {
            Some(Msg::Paint(_, c)) => Some(c),
            _ => None,
        })
        .collect()
    };
    let all = painted(&st);
    assert!(all.len() > 8 && all.iter().all(|c| c[3] == 255), "{all:?}");
    // One left from before is the black that the video has.
    st.edit("t", |p| p.frame.colors = vec!["#00000000".into()]);
    assert_eq!(painted(&st), all);
}

#[test]
fn a_background_of_a_file_asks_for_it_first() {
    let mut p = project();
    p.frame.background = "color".into();
    let st = with(p);
    let e = st.view("editor", SCREEN);
    let does = |i: usize| match clicked(&e, &format!("st_background_{i}")) {
        Some(Msg::Choose(w)) => format!("{w:?}"),
        Some(Msg::Edit(..)) => "edit".into(),
        _ => "nothing".into(),
    };
    assert_eq!([0, 1, 2, 3, 4].map(does), ["edit", "edit", "nothing", "Background", "BackgroundVideo"]);
}
