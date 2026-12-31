use super::super::{bar, side};
use super::*;
use crate::views::{BarPos, ShellApp};
use serde_json::json;

const SCREEN: Screen = Screen { width: 1600, height: 1000 };

fn one(name: &str, old: &str, new: &str, from: &str, core: Option<&str>, cut: (usize, usize), rebuild: bool) -> Value {
    json!({"name": name, "old": old, "new": new, "from": from, "core": core, "at": cut.0, "end": cut.1, "rebuild": rebuild})
}
/// `n` packages: some the system stands on, some of the AUR.
pub fn sample(n: usize) -> Value {
    let mut list = vec![
        one("gnome-shell", "1:40.1-1", "1:40.2-1", "repo", Some("shell"), (5, 6), false),
        one("linux", "1.3.9.arch1-1", "1.3.10.arch1-1", "repo", Some("kernel"), (4, 12), false),
        one("nvidia-open", "100.44-3", "100.44-4", "repo", Some("graphics"), (7, 8), true),
        one("fetcher", "4.31.2-1", "4.57.0-1", "repo", None, (2, 6), false),
        one("aur-tool", "10.2.0-1", "10.2.1-1", "aur", None, (5, 6), false),
        one("gnome-shell-extension-example-panel-git", "41.r12.g0123abcd-1", "latest-commit", "aur", None, (0, 13), false),
    ];
    for i in 0..n.saturating_sub(list.len()) {
        list.insert(4, one(&format!("haskell-{i}"), "1.0-1", "1.0-2", "repo", None, (4, 5), true));
    }
    list.truncate(n);
    json!({"count": list.len(), "checking": false, "failed": [], "list": list})
}
fn app(pos: &str, topic: Value) -> ShellApp {
    let mut s = crate::settings::Settings::builtin();
    s.set_cli("notch.enabled", "on").unwrap();
    s.set_cli("bar.position", pos).unwrap();
    crate::settings::install(s);
    let mut app = ShellApp::new();
    (app.st.screen, app.st.pos) = (SCREEN, BarPos::parse(pos).unwrap());
    app.st.topics.insert("updates", topic);
    app
}
fn on_bar(app: &ShellApp) -> bool {
    match app.st.pos {
        BarPos::Top => bar::pill_box(&app.st, SCREEN, "updates").is_some(),
        _ => side::piece_box(&app.st, "bar_left", SCREEN, "updates").is_some(),
    }
}

#[test]
fn the_piece_is_there_only_with_something_to_update() {
    for pos in ["top", "left"] {
        for (topic, there) in [
            (Value::Null, false),
            (sample(0), false),
            (json!({"count": 0, "checking": true, "failed": [{"from": "aur", "why": "x"}], "list": []}), false),
            (sample(1), true),
            (sample(1200), true),
        ] {
            assert_eq!(on_bar(&app(pos, topic.clone())), there, "{pos} {}", topic["count"]);
        }
        let app = app(pos, sample(1200));
        let mut s = crate::settings::with(Clone::clone);
        s.set_cli("notch.hidden", "updates").unwrap();
        crate::settings::install(s);
        assert!(!on_bar(&app));
    }
    assert_eq!((count_text(7), count_text(999), count_text(1000)), ("7".into(), "999".into(), "999+".into()));
}

#[test]
fn it_is_no_wider_than_the_side_bar() {
    for n in [1, 88, 888, 5000] {
        let mut t = sample(1);
        t["count"] = json!(n);
        let (_, _, w, h) = side::piece_box(&app("left", t).st, "bar_left", SCREEN, "updates").unwrap();
        assert!(w == bar::PILL && h < 2.0 * bar::PILL, "{n}: {w}x{h}");
    }
}

#[test]
fn what_the_system_stands_on_is_apart_and_the_rest_by_origin() {
    let t = sample(6);
    let says: Vec<String> = lines(&t)
        .into_iter()
        .map(|l| match l {
            Line::Core(u, first, last) => format!("{}{}{}", if first { "[" } else { "" }, vstr(u, "name"), if last { "]" } else { "" }),
            Line::Title(name, n) => format!("{name} {n}"),
            Line::One(u) => vstr(u, "name").into(),
        })
        .collect();
    assert_eq!(says, ["[gnome-shell", "linux", "nvidia-open]", "Repos 1", "fetcher", "AUR 2", "aur-tool", "gnome-shell-extension-example-panel-git"]);
    let only = json!({"list": [t["list"][4]]});
    assert_eq!(lines(&only)[0], Line::Title("AUR", 1));
}

#[test]
fn the_version_is_cut_where_it_changes() {
    let t = sample(6);
    let cut = |i: usize| parts(&t["list"][i]).join("|");
    assert_eq!((cut(0), cut(3), cut(2), cut(5)), ("1:40.|2|-1".into(), "4.|57.0|-1".into(), "100.44-|4|".into(), "|latest-commit|".into()));
    for (a, b) in [(json!(3), json!(1)), (json!(0), json!(99)), (json!(-1), json!("x")), (Value::Null, json!(1))] {
        assert_eq!(parts(&json!({"new": "é1-1", "at": a, "end": b})), ["", "é1-1", ""]);
    }
    assert_eq!(parts(&json!({"new": "é1-1", "at": 1, "end": 2})), ["", "é1-1", ""]);
}

#[test]
fn a_long_list_scrolls_by_whole_rows_and_stays_on_the_screen() {
    let mut app = app("top", sample(300));
    app.st.notch.pop = Some(Pop::Updates);
    app.st.open.insert(POP);
    let n = lines(app.st.topic("updates")).len();
    let shape = shape(&app.st, n, SCREEN);
    // Half a row at the end says that there are more.
    assert_eq!((shape.view, shape.page()), (16.5 * ROW, ROWS - 1));
    assert_eq!(super::shape(&app.st, ROWS, SCREEN).view, 17.0 * ROW);
    let small = Screen { width: 800, height: 420 };
    assert!(size(&app.st, small).1 < 420.0 - super::super::ZONE);
    // The keys move it; with everything in view they are for the button.
    let before = app.st.notch.pop_updates.list;
    assert!(key(&mut app.st, &KeyPress::Down).is_some());
    assert_ne!(app.st.notch.pop_updates.list, before);
    key(&mut app.st, &KeyPress::End);
    let end = app.st.notch.pop_updates.list;
    update(&mut app.st, Act::Wheel(ScrollDir::Down));
    assert_eq!(app.st.notch.pop_updates.list, end);
    key(&mut app.st, &KeyPress::Home);
    assert_eq!(app.st.notch.pop_updates.list, before);
    assert!(key(&mut app.st, &KeyPress::Enter).is_none());
    app.st.topics.insert("updates", sample(4));
    assert!(key(&mut app.st, &KeyPress::Down).is_none());
    // It got shorter: the box goes there once.
    assert!(matches!(topic(&mut app.st, "updates")[..], [Msg::Motion(..)]));
    assert!(topic(&mut app.st, "updates").is_empty() && topic(&mut app.st, "sys").is_empty());
}

/// What is drawn takes the room `size` says.
#[test]
fn the_box_is_as_big_as_what_it_has() {
    let failed = json!([{"from": "aur", "why": "Temporary failure in name resolution"}]);
    for (n, bad) in [(0, false), (0, true), (3, false), (6, true), (300, false), (300, true)] {
        let mut t = sample(n);
        if bad {
            t["failed"] = failed.clone();
        }
        let app = app("top", t);
        let (w, h) = size(&app.st, SCREEN);
        let real = ui::size_of(&view(&app.st, SCREEN), w, 4096.0).1;
        assert!(n + usize::from(bad) == 0 || (real - h).abs() <= 1.0, "{n} {bad}: {real} in {h}");
    }
}

#[test]
fn the_button_updates_in_a_terminal_and_nothing_else_does() {
    let app = app("left", sample(6));
    fn clicks(e: &Element<Msg>, out: &mut Vec<String>) {
        out.extend(e.on_click.iter().map(|m| format!("{m:?}")));
        match &e.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().for_each(|c| clicks(c, out)),
            ui::Kind::Scroll { child, .. } => clicks(child, out),
            _ => {}
        }
    }
    let mut all = Vec::new();
    clicks(&view(&app.st, SCREEN), &mut all);
    assert!(all.len() == 1 && all[0].contains(r#"Run(["updates", "run"])"#), "{all:?}");
    // Nothing to update: no button.
    let app = self::app("left", sample(0));
    all.clear();
    clicks(&view(&app.st, SCREEN), &mut all);
    assert!(all.is_empty());
}
