use super::super::super::ShellApp;

use super::scenes::{self, Scene};
use super::*;
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, Theme};
use crate::ui::{scale::Scale, App};
use crate::views::BarPos;

const SCREEN: Screen = Screen { width: 2048, height: 1280 };

fn app(pos: &str, lang: &str) -> ShellApp {
    let mut s = Settings::builtin();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    s.set("bar.position", Val::Str(pos.into())).unwrap();
    s.set("general.language", Val::Str(lang.into())).unwrap();
    cfg::install(s);
    let mut app = ShellApp::new();
    app.st.pos = BarPos::parse(pos).unwrap();
    app.st.topics.insert("shortcuts", sample::shortcuts());
    app.st.topics.insert("input", serde_json::json!({"touchpad": {"tap": true}}));
    app
}
fn overview(on: bool) {
    let mut s = cfg::with(Settings::clone);
    s.set("windows.overview", Val::Bool(on)).unwrap();
    cfg::install(s);
}
fn open(app: &mut ShellApp) {
    app.update(Msg::Notch(super::super::Act::Open(super::super::Page::Keys)));
}

fn entry<'a>(app: &'a ShellApp, id: &str) -> &'a Entry {
    let all = &app.st.notch.keys.entries;
    all.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("{id} is not in {:?}", all.iter().map(|e| &e.id).collect::<Vec<_>>()))
}
/// "Super+1 2 3": what is drawn of a way.
fn written(w: &Way) -> String {
    let mods: String = MODS.iter().filter(|(b, _)| w.mods & b > 0).map(|(_, n)| format!("{n}+")).collect();
    let keys: Vec<String> = w.keys.iter().map(|(_, p)| if let data::Press::Key(k) = p { k.clone() } else { format!("{p:?}") }).collect();
    format!("{mods}{}", keys.join(" "))
}
fn ways(app: &ShellApp, id: &str) -> Vec<String> {
    entry(app, id).ways.iter().map(written).collect()
}
/// Other shortcuts in the topic, the same page.
fn bind(app: &mut ShellApp, id: &str, keys: &str) {
    let mut topic = app.st.topics["shortcuts"].clone();
    let all = topic["bindings"].as_array_mut().unwrap();
    match all.iter_mut().find(|b| b["id"] == id) {
        Some(b) => b["keys"] = keys.into(),
        None => all.push(serde_json::json!({"id": id, "keys": keys, "command": id, "es": null, "mode": "default"})),
    }
    app.st.topics.insert("shortcuts", topic);
    topic_came(app);
}
fn topic_came(app: &mut ShellApp) {
    let msgs = topic(&mut app.st, "shortcuts");
    app.update_all(msgs);
}
fn names(app: &ShellApp) -> Vec<String> {
    app.st.notch.keys.lines.iter().flat_map(|(_, l)| if let Line::Row(r) = l { *r } else { [None; 2] }).flatten().map(|i| app.st.notch.keys.entries[i].name.clone()).collect()
}

#[test]
fn series_are_one_entry() {
    let mut app = app("left", "es");
    open(&mut app);
    assert_eq!(ways(&app, "wm/switch-to-workspace-1"), ["Super+1 2 3 4 5 6 7 8 9 0"]);
    assert_eq!(ways(&app, "wm/move-to-workspace-1"), ["Super+Shift+1 2 3 4 5 6 7 8 9 0"]);
    // Another key for the first one is not in the series: it is on its own.
    assert_eq!(ways(&app, "wm/switch-to-workspace-1+"), ["Super+Home"]);
    assert_eq!(entry(&app, "wm/switch-to-workspace-1+").name, "Ir al workspace 1");
    // There and back is one, and so is what is only backwards.
    assert_eq!(ways(&app, "wm/switch-to-workspace-left"), ["Super+Page Up Page Down", "Super+Alt+Left Right", "Ctrl+Alt+Left Right"]);
    assert_eq!(ways(&app, "wm/switch-applications")[0], "Alt+Tab");
    assert!(entry(&app, "wm/switch-applications").ways[1].back);
    let spaces = entry(&app, "nuestros/espacios");
    assert_eq!(spaces.ways.iter().map(|w| (written(w), w.back)).collect::<Vec<_>>(), [("Super+Tab".into(), false), ("Super+Shift+Tab".into(), true)]);
    // The keyboard's own keys and the ones of the schema are the same thing.
    assert_eq!(ways(&app, "medios/volume-down"), ["Audio Lower Volume Audio Raise Volume"]);
    // Every one has something to press, and a place of its own.
    let all = &app.st.notch.keys.entries;
    for (i, e) in all.iter().enumerate() {
        assert!(!e.ways.is_empty() && !e.name.is_empty(), "{}", e.id);
        assert!(e.ways.iter().all(|w| w.mods > 0 || !w.keys.is_empty()), "{}", e.id);
        assert!(all[..i].iter().all(|o| o.id != e.id), "{} twice", e.id);
    }
}

#[test]
fn a_hole_cuts_the_series() {
    let mut app = app("left", "en");
    open(&mut app);
    bind(&mut app, "wm/switch-to-workspace-5", "");
    assert_eq!(ways(&app, "wm/switch-to-workspace-1"), ["Super+1 2 3 4", "Super+6 7 8 9 0"]);
    bind(&mut app, "wm/switch-to-workspace-5", "Super+B");
    assert_eq!(ways(&app, "wm/switch-to-workspace-5"), ["Super+B"]);
    // Without any there is no entry, and the page goes on.
    for n in 1..=12 {
        bind(&mut app, &format!("wm/switch-to-workspace-{n}"), "");
    }
    assert!(!app.st.notch.keys.entries.iter().any(|e| e.id.starts_with("wm/switch-to-workspace-1")));
    // What has no keys is not there.
    let none = app.st.topic("shortcuts")["bindings"].as_array().unwrap().iter().find(|b| b["keys"] == "" && !b["id"].as_str().unwrap().contains("workspace")).unwrap();
    let id = none["id"].as_str().unwrap();
    assert!(!app.st.notch.keys.entries.iter().any(|e| e.id == id), "{id}");
}

#[test]
fn a_change_in_settings_shows_at_once() {
    let mut app = app("left", "en");
    open(&mut app);
    let i = app.st.notch.keys.entries.iter().position(|e| e.id == "nuestros/notas").unwrap();
    app.update(msg(Act::Pick(i)));
    bind(&mut app, "nuestros/notas", "Super+Alt+J");
    assert_eq!(ways(&app, "nuestros/notas"), ["Super+Alt+J"]);
    let m = &app.st.notch.keys;
    assert_eq!(m.entries[m.sel].id, "nuestros/notas");
    // Without the chosen one, another one is.
    bind(&mut app, "nuestros/notas", "");
    let m = &app.st.notch.keys;
    assert!(m.place(m.sel).is_some());
}

/// The list is read when somebody opens the page: it comes a moment later.
#[test]
fn the_first_one_is_chosen_when_the_list_comes() {
    let mut app = app("left", "en");
    let list = app.st.topics.remove("shortcuts").unwrap();
    open(&mut app);
    assert!(app.st.notch.keys.entries.is_empty() && !playing(&app.st));
    view(&app.st, SCREEN);
    app.st.topics.insert("shortcuts", list);
    topic_came(&mut app);
    let m = &app.st.notch.keys;
    assert_eq!((m.entries[m.sel].id.as_str(), m.off), ("nuestros/lanzador", 0.0));
    assert!(m.start.is_some());
}

#[test]
fn a_new_shortcut_needs_nothing_here() {
    let mut app = app("left", "en");
    open(&mut app);
    // Not among the ones of the sample, and with their own example.
    bind(&mut app, "nuestros/mosaico", "Super+Y");
    bind(&mut app, "nuestros/mosaico-foco-izquierda", "Super+Ctrl+Left");
    bind(&mut app, "nuestros/mosaico-foco-abajo", "Super+Ctrl+Down");
    assert_eq!(entry(&app, "nuestros/mosaico").scene, Scene::Tile);
    assert_eq!(entry(&app, "nuestros/mosaico").group, Group::Windows);
    assert_eq!(ways(&app, "nuestros/mosaico-foco-izquierda"), ["Super+Ctrl+Left Down"]);
    // Nobody knows these: the group and its example say what there is to say.
    for (id, group) in [("nuestros/otro", Group::Bar), ("wm/something", Group::Windows), ("wm/some-workspace", Group::Workspaces), ("shell/thing", Group::System)] {
        bind(&mut app, id, "Super+F7");
        let e = entry(&app, id);
        assert_eq!((e.group, e.scene), (group, Scene::Some(group)), "{id}");
    }
    bind(&mut app, "personal/custom9/", "Super+F8");
    assert!(matches!(entry(&app, "personal/custom9/").scene, Scene::Open(_)));
}

#[test]
fn looking_for_one() {
    let mut app = app("left", "en");
    open(&mut app);
    let all = names(&app).len();
    let mut find = |q: &str| {
        let msgs = typed(&mut app.st, q.into());
        app.update_all(msgs);
        names(&app)
    };
    // By its name, in either language, and by its keys.
    assert_eq!(find("clip"), ["Clipboard"]);
    assert_eq!(find("portapapeles"), ["Clipboard"]);
    assert!(find("super tab").contains(&"Workspace switcher".to_owned()));
    let three = find("super 3");
    assert!(three.contains(&"Go to workspace".to_owned()) && three.contains(&"Window to workspace".to_owned()), "{three:?}");
    assert_eq!(find("super+shift+3"), ["Window to workspace"]);
    assert!(find("print").iter().all(|n| ["Region", "Window", "Entire screen"].contains(&n.as_str())));
    // One nobody has a key for only shows when it is looked for.
    assert!(find("pause").contains(&"Pause".to_owned()));
    assert_eq!(find("zzz"), [""; 0]);
    assert_eq!(find("").len(), all);
    assert!(!names(&app).contains(&"Pause".to_owned()));
}

#[test]
fn the_ones_alike_go_together() {
    let mut app = app("left", "en");
    open(&mut app);
    let mut with = |id: &str| {
        let i = app.st.notch.keys.entries.iter().position(|e| e.id == id).unwrap();
        app.update(msg(Act::Pick(i)));
        let m = &app.st.notch.keys;
        m.set().into_iter().map(|i| m.entries[i].id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(with("wm/move-to-workspace-1"), ["wm/switch-to-workspace-1", "wm/move-to-workspace-1"]);
    assert_eq!(with("shell/screenshot"), ["shell/show-screenshot-ui", "shell/screenshot-window", "shell/screenshot"]);
    assert_eq!(with("nuestros/espacios"), ["nuestros/espacios", "wm/switch-applications", "wm/switch-group"]);
    assert_eq!(with("nuestros/lanzador"), ["nuestros/lanzador"]);
}

fn press(app: &mut ShellApp, mods: u16, sym: u32, release: bool) -> Option<Vec<Msg>> {
    let out = shortcut(&mut app.st, &ShortcutKey { sym, code: 0, mods, release, typing: true });
    if let Some(msgs) = &out {
        for m in msgs.iter().filter(|m| !matches!(m, Msg::Close(_))) {
            app.update(m.clone());
        }
    }
    out
}
fn chosen(app: &ShellApp) -> (String, Option<usize>) {
    let m = &app.st.notch.keys;
    (m.entries[m.sel].id.clone(), m.at)
}

#[test]
fn pressing_a_combination_goes_to_it() {
    use xkbcommon::xkb::keysyms as x;
    const SUPER: u16 = 0x40;
    let mut app = app("left", "en");
    overview(true);
    open(&mut app);
    assert!(press(&mut app, 0, x::KEY_Super_L, false).is_some());
    assert_eq!(app.st.notch.keys.held, data::SUPER);
    let out = press(&mut app, SUPER, x::KEY_3, false).unwrap();
    assert_eq!(chosen(&app), ("wm/switch-to-workspace-1".into(), Some(2)));
    // It is shown, not run: nothing leaves the page.
    assert!(out.iter().all(|m| matches!(m, Msg::Arm(..) | Msg::Disarm(_) | Msg::Focus(..))), "{out:?}");
    // Its example goes to the third.
    let m = &app.st.notch.keys;
    assert_eq!(m.example(m.sel).unwrap().0, Scene::Go { to: 3, take: false });
    // Super going up after that is not Super alone; alone it is.
    press(&mut app, SUPER, x::KEY_Super_L, true);
    assert_eq!(chosen(&app).0, "wm/switch-to-workspace-1");
    let shift = |app: &mut ShellApp, key: u32| {
        press(app, 0, x::KEY_Super_L, false);
        press(app, SUPER, x::KEY_Shift_L, false);
        if key > 0 {
            press(app, SUPER | 1, key, false);
        }
        press(app, SUPER | 1, x::KEY_Shift_L, true);
        press(app, SUPER, x::KEY_Super_L, true);
    };
    shift(&mut app, x::KEY_3);
    assert_eq!(chosen(&app), ("wm/move-to-workspace-1".into(), Some(2)));
    // Neither with one that nobody has, nor only with another modifier.
    for key in [x::KEY_j, 0] {
        shift(&mut app, key);
        assert_eq!(chosen(&app).0, "wm/move-to-workspace-1");
    }
    press(&mut app, 0, x::KEY_Super_L, false);
    press(&mut app, SUPER, x::KEY_Super_L, true);
    assert_eq!(chosen(&app).0, "raton/super");
    assert_eq!(app.st.notch.keys.held, 0);
    // On GNOME the release never comes: the extension tells.
    shift(&mut app, x::KEY_3);
    press(&mut app, 0, x::KEY_Super_L, false);
    topic(&mut app.st, "super_alone");
    assert_eq!(chosen(&app).0, "raton/super");
    assert_eq!(app.st.notch.keys.held, 0);
    // Even before the key itself; the next time it is down for real.
    topic(&mut app.st, "super_alone");
    press(&mut app, 0, x::KEY_Super_L, false);
    assert_eq!(app.st.notch.keys.held, 0);
    press(&mut app, 0, x::KEY_Super_L, false);
    assert_eq!(app.st.notch.keys.held, data::SUPER);
    press(&mut app, SUPER, x::KEY_Super_L, true);
    // One of the search box: with it, it is still found.
    let msgs = typed(&mut app.st, "clip".into());
    app.update_all(msgs);
    press(&mut app, SUPER | 1, x::KEY_N, false);
    assert_eq!((chosen(&app).0.as_str(), app.st.notch.keys.query.as_str()), ("nuestros/notas", ""));
    // What is written, and the keys of the page, are the search box's.
    for sym in [x::KEY_a, x::KEY_space, x::KEY_Down, x::KEY_Return, x::KEY_Escape] {
        assert!(press(&mut app, 0, sym, false).is_none(), "{sym:x}");
    }
    // Its own shortcut closes it.
    let out = press(&mut app, SUPER, x::KEY_slash, false).unwrap();
    assert!(matches!(out[..], [Msg::Close(NOTCH)]));
}

/// What opens the activities view is there while it can open.
#[test]
fn without_the_overview_nothing_offers_it() {
    use xkbcommon::xkb::keysyms as x;
    let mut app = app("left", "en");
    bind(&mut app, "shell/toggle-application-view", "Super+J");
    let mut offered = |on: bool| {
        overview(on);
        app.update(Msg::Close(NOTCH));
        open(&mut app);
        let all = &app.st.notch.keys.entries;
        let views = |s: Scene| matches!(s, Scene::Overview | Scene::Apps | Scene::Corner | Scene::Swipe { up: true });
        let ids: Vec<String> = all.iter().filter(|e| views(e.scene)).map(|e| e.id.clone()).collect();
        // Super alone still gets to the page, on its own or not.
        press(&mut app, 0, x::KEY_Super_L, false);
        topic(&mut app.st, "super_alone");
        assert_eq!(app.st.notch.keys.held, 0);
        (ids, chosen(&app).0, entry(&app, "shell/toggle-application-view").scene)
    };
    let (ids, now, apps) = offered(false);
    assert_eq!((ids.len(), now.as_str(), apps), (0, "nuestros/lanzador", Scene::Notch(scenes::Kind::Launcher)), "{ids:?}");
    let (ids, now, apps) = offered(true);
    assert_eq!((now.as_str(), apps), ("raton/super", Scene::Apps));
    assert_eq!(ids, ["raton/super", "shell/shift-overview-down", "shell/toggle-application-view", "raton/esquina", "raton/gesto-arriba"]);
}

#[test]
fn nothing_moves_on_its_own() {
    transition::set_motion(Motion::Full);
    let t0 = Instant::now();
    transition::set_now(Some(t0));
    let mut app = app("left", "en");
    assert!(!playing(&app.st));
    open(&mut app);
    assert!(playing(&app.st));
    // It rests when it is done, until the timer.
    let long = app.st.notch.keys.long();
    let after = |ms: u32| transition::set_now(Some(t0 + std::time::Duration::from_millis(u64::from(ms))));
    after(long / 2);
    assert!(playing(&app.st));
    after(long + 100);
    assert!(!playing(&app.st));
    // Once more, and that is all: a page that is only open paints nothing.
    let again = timer(&mut app.st, LOOP);
    assert!(playing(&app.st) && matches!(again[..], [Msg::Disarm(LOOP)]));
    after(2 * long + 200);
    assert!(!playing(&app.st));
    // A click on the chosen one plays it again, both times.
    let now = app.st.notch.keys.sel;
    let asked = update(&mut app.st, Act::Pick(now));
    assert!(playing(&app.st) && matches!(asked[..], [Msg::Arm(LOOP, ms)] if ms > u64::from(long)));
    assert!(update(&mut app.st, Act::Pick(now)).is_empty(), "on its way it is not cut");
    // Without animations there is no timer, and the frame is the one that says it.
    let still = start(&mut app.st.notch.keys, false, false);
    assert!(!playing(&app.st) && matches!(still[..], [Msg::Disarm(LOOP)]));
    // Closed there is nothing left of it.
    start(&mut app.st.notch.keys, false, true);
    let out = closed(&mut app.st);
    assert!(matches!(out[..], [Msg::Disarm(LOOP)]) && app.st.notch.keys.start.is_none());
    transition::set_now(None);
}

/// How far a picture is from another one, 0..=1 of its pixels.
fn apart(a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap) -> f32 {
    let far = |a: &tiny_skia::PremultipliedColorU8, b: &tiny_skia::PremultipliedColorU8| {
        let d = |x: u8, y: u8| u32::from(x.abs_diff(y));
        d(a.red(), b.red()) + d(a.green(), b.green()) + d(a.blue(), b.blue()) > 24
    };
    a.pixels().iter().zip(b.pixels()).filter(|(a, b)| far(a, b)).count() as f32 / a.pixels().len() as f32
}

#[test]
fn every_example_says_it_without_moving() {
    for pos in [BarPos::Left, BarPos::Top, BarPos::Right, BarPos::Bottom] {
        let look = desk::Look::now(pos);
        for scene in scenes::all() {
            let way = scenes::usual(scene);
            let s = scenes::script(scene, &way);
            assert!(s.still <= s.ms, "{scene:?}: the frame that stays is after the end");
            let shot = |t: u32| scenes::film(scene, look, &s, t, false, (160, 100), 6.0).unwrap();
            let (first, still) = (shot(0), shot(s.still));
            // Something happened by then: not the desktop as it was.
            assert!(apart(&first, &still) > 0.0008, "{scene:?} {pos:?}: {}", apart(&first, &still));
            // And no moment of it breaks, not even with odd keys.
            for t in [1, s.ms / 3, s.ms / 2, s.ms, s.ms * 9] {
                shot(t);
            }
            for way in [Way::default(), Way { keys: vec![(3, data::Press::Corner), (Way::ASIDE, data::Press::Place(data::Spot::App))], ..Way::default() }] {
                let s = scenes::script(scene, &way);
                assert!(scenes::film(scene, look, &s, s.still, true, (64, 40), 3.0).is_some());
            }
        }
    }
}

/// Painting only what moves gives the picture of painting all of it, and the
/// same `mark` is the same picture: most steps are like the one before.
#[test]
fn what_goes_only_paints_what_moves() {
    let (mut same, mut all) = (0, 0);
    for (bar, size) in [(BarPos::Top, (160, 100)), (BarPos::Left, (100, 63))] {
        let look = desk::Look::now(bar);
        for scene in scenes::all() {
            let s = scenes::script(scene, &scenes::usual(scene));
            let mut before = None;
            // It goes, and goes again from its end.
            for t in (0..=s.ms / STEP).map(|t| (t * STEP, false)).chain((0..=scenes::FADE / STEP + 2).map(|t| (t * STEP, true))) {
                let mark = scenes::mark(scene, look, &s, t.0, t.1, size);
                all += 1;
                if before.replace(mark) == Some(mark) {
                    same += 1;
                    // One of a few: they are many to paint whole.
                    if all % 9 > 0 {
                        continue;
                    }
                }
                let now = scenes::going(scene, look, &s, t.0, t.1, size, 8.0).unwrap();
                if all % 9 == 0 {
                    assert!(now == scenes::film(scene, look, &s, t.0, t.1, size, 8.0).unwrap(), "{scene:?} {bar:?} at {t:?}");
                }
            }
        }
    }
    scenes::forget();
    assert!(same * 5 > all * 2, "{same} of {all}");
}

/// What the engine puts in the view by itself is what the view would have.
#[test]
fn the_side_alone_is_the_one_of_the_page() {
    let t0 = Instant::now();
    transition::set_now(Some(t0));
    transition::set_motion(Motion::Full);
    let mut app = app("top", "en");
    open(&mut app);
    let hash = |e: &Element<Msg>| ui::frame_hash(e, &Default::default(), 100, 100);
    let mut old = app.view(NOTCH, SCREEN);
    let mut seen = Vec::new();
    for ms in [100, 400, 900] {
        transition::set_now(Some(t0 + Duration::from_millis(ms)));
        let left = app.still_for(NOTCH).expect("only the example moves");
        assert!(left <= Duration::from_millis(16) && !left.is_zero(), "{left:?}");
        *ui::keyed_mut(&mut old, SIDE).unwrap() = app.moving_part(NOTCH).unwrap();
        seen.push(hash(&old));
        assert_eq!(seen.last(), Some(&hash(&app.view(NOTCH, SCREEN))), "at {ms}");
    }
    assert!(seen[0] != seen[1] || seen[1] != seen[2]);
    transition::set_now(None);
    cfg::install(Settings::builtin());
}

#[test]
fn the_bar_turns_to_the_side_it_had() {
    let other = |side: &str, pos: BarPos| {
        let _app = app(side, "en");
        let look = desk::Look::now(pos);
        (look.bar, look.other)
    };
    assert_eq!(other("left", BarPos::Top), (BarPos::Top, BarPos::Left));
    assert_eq!(other("right", BarPos::Top), (BarPos::Top, BarPos::Right));
    assert_eq!(other("right", BarPos::Right), (BarPos::Right, BarPos::Top));
    let look = desk::Look::now(BarPos::Top);
    let s = scenes::script(Scene::Turn, &scenes::usual(Scene::Turn));
    let shot = |t: u32| scenes::film(Scene::Turn, look, &s, t, false, (160, 100), 6.0).unwrap();
    // There and back: it ends as it starts.
    assert!(apart(&shot(0), &shot(s.still)) > 0.02 && apart(&shot(0), &shot(s.ms)) < 0.001);
}

#[test]
fn every_entry_is_drawn() {
    for (pos, lang) in [("left", "en"), ("top", "es")] {
        let mut app = app(pos, lang);
        open(&mut app);
        for w in [360, 900, 1280, 2048] {
            let screen = Screen { width: w, height: 800 };
            for i in 0..app.st.notch.keys.entries.len() {
                app.update(msg(Act::Pick(i)));
                view(&app.st, screen);
                let m = &app.st.notch.keys;
                // The keys that are pressed are among the ones shown.
                let (_, way, script) = m.example(i).unwrap();
                assert!(script.acts.iter().all(|(at, _)| way.keys.iter().any(|(n, _)| n == at || *n == Way::ASIDE)) || way.keys.is_empty(), "{}: {:?}", m.entries[i].id, script.acts);
            }
        }
    }
}

/// The names fit beside their keys.
#[test]
fn no_name_is_cut() {
    FIT.set(Fit::of(SCREEN));
    let wide = Fit::of(SCREEN).cell();
    for lang in ["en", "es"] {
        let mut app = app("left", lang);
        open(&mut app);
        for e in app.st.notch.keys.entries.iter().filter(|e| !e.rare && e.group != Group::Own) {
            let first = e.ways.iter().find(|w| !w.back).unwrap();
            let name = ui::measure(named(&e.name), 900.0).0;
            let room = wide - NAME_AT - END - APART - caps::way_width(Cap::Flat, first, CAP, false);
            assert!(name <= room, "{lang} {}: {name} in {room}", e.name);
        }
    }
}

/// The board is of the screen it opens on, whatever the last one was: the first time after a
/// smaller screen, or bigger letters, it had one column and half of it empty.
#[test]
fn the_board_is_of_the_screen_it_opens_on() {
    let small = Screen { width: 1000, height: 720 };
    assert_eq!((Fit::of(small).cols, Fit::of(SCREEN).cols), (1, 2));
    let after = |last: Screen| {
        FIT.set(Fit::of(last));
        let mut app = app("top", "es");
        open(&mut app);
        let f = Fit::of(SCREEN);
        let mut said = vec![ui::texts(&view(&app.st, SCREEN), f.w, f.h)];
        // And its keys go by the columns that are seen.
        chord(&mut app.st, Chord { key: &KeyPress::Down, sym: 0, mods: 0, field: None, end: true });
        said.push(vec![(app.st.notch.keys.sel.to_string(), (0.0, 0.0, 0.0, 0.0))]);
        said
    };
    assert_eq!(after(small), after(SCREEN));
}

/// Not on the smallest screen either, with every key the bar and GNOME have:
/// the ones of the tiling too, that are there only with it on.
#[test]
fn no_name_is_cut_on_a_small_screen() {
    const TILING: [(&str, &str); 14] = [
        ("mosaico", "Super+Y"),
        ("mosaico-foco-izquierda", "Super+Left"),
        ("mosaico-foco-derecha", "Super+Right"),
        ("mosaico-foco-arriba", "Super+Up"),
        ("mosaico-foco-abajo", "Super+Down"),
        ("mosaico-mover-izquierda", "Super+Shift+Left"),
        ("mosaico-mover-derecha", "Super+Shift+Right"),
        ("mosaico-mover-arriba", "Super+Shift+Up"),
        ("mosaico-mover-abajo", "Super+Shift+Down"),
        ("mosaico-ancho-menos", "Super+Ctrl+Left"),
        ("mosaico-ancho-mas", "Super+Ctrl+Right"),
        ("mosaico-alto-menos", "Super+Ctrl+Up"),
        ("mosaico-alto-mas", "Super+Ctrl+Down"),
        ("mosaico-soltar", "Super+T"),
    ];
    // No screen has less for a name, with one column or two.
    let all = (640..=3840).map(|width| Fit::of(Screen { width, height: 720 }));
    assert!(all.clone().any(|f| f.cols == 1) && all.clone().any(|f| f.cols == 2));
    let least = all.map(|f| f.cell()).fold(f32::MAX, f32::min);
    assert!(least >= NAMED, "{least}");
    FIT.set(Fit::of(Screen { width: 1366, height: 720 }));
    assert_eq!(FIT.get().cols, 2);
    let mut cut = Vec::new();
    for lang in ["en", "es"] {
        let mut app = app("left", lang);
        overview(true);
        for (id, keys) in TILING {
            bind(&mut app, &format!("nuestros/{id}"), keys);
        }
        open(&mut app);
        let m = &app.st.notch.keys;
        assert!(m.entries.iter().any(|e| e.rare) && m.entries.iter().any(|e| e.id == "nuestros/mosaico-mover-izquierda"));
        // Theirs can say anything.
        for (i, e) in m.entries.iter().enumerate().filter(|(_, e)| e.group != Group::Own) {
            let name = ui::measure(named(&e.name), 900.0).0;
            // With a hair to spare: the letters are a bit wider at some scales.
            let wide = least - 1.0;
            let has = ui::boxes(&cell(m, i, wide, false, 0.0, 0.0), wide, ROW, &[&[0]])[0].2;
            if has < name {
                cut.push(format!("{lang} {}: {name} in {has}", e.name));
            }
        }
    }
    assert!(cut.is_empty(), "{cut:#?}");
}

/// The same with the keys of the session of Hyprland, which are others.
#[test]
fn no_name_is_cut_with_the_keys_of_hyprland() {
    let _here = crate::session::pretend(crate::session::Wm::Hyprland);
    let all = crate::services::input_gnome::shortcuts(&crate::services::hypr::atajos::topic());
    let mut cut = Vec::new();
    for screen in [SCREEN, Screen { width: 1366, height: 720 }] {
        FIT.set(Fit::of(screen));
        let wide = FIT.get().cell() - 1.0;
        for lang in ["en", "es"] {
            let mut app = app("left", lang);
            app.st.topics.insert("shortcuts", all.clone());
            topic_came(&mut app);
            open(&mut app);
            let m = &app.st.notch.keys;
            assert!(m.entries.len() > 40, "{}", m.entries.len());
            for (i, e) in m.entries.iter().enumerate() {
                let name = ui::measure(named(&e.name), 900.0).0;
                let has = ui::boxes(&cell(m, i, wide, false, 0.0, 0.0), wide, ROW, &[&[0]])[0].2;
                // It has three modifiers and four arrows, and this screen no
                // room for more: whole when it is picked.
                let long = screen.width == 1366 && ["To next monitor", "A otro monitor"].contains(&e.name.as_str());
                if has < name && !long {
                    cut.push(format!("{lang} {} on {}: {name} in {has}", e.name, screen.width));
                }
            }
        }
    }
    assert!(cut.is_empty(), "{cut:#?}");
}

#[test]
fn the_page_needs_a_list_of_shortcuts() {
    let mut app = app("left", "en");
    assert!(available(&app.st));
    app.st.topics.remove("shortcuts");
    assert!(!available(&app.st));
    let words = |w: &[&str], st: &mut State| super::super::command(st, w).unwrap().is_err();
    assert!(words(&["notch", "keys"], &mut app.st) && words(&["notch", "open", "keys"], &mut app.st));
    // i3's: commands, without the ones of its modes.
    app.st.topics.insert("shortcuts", serde_json::json!({"bindings": [
        {"keys": "Super+3", "command": "workspace number 3", "mode": "default"},
        {"keys": "Super+Shift+q", "command": "kill", "mode": "default"},
        {"keys": "Left", "command": "resize shrink width 10 px", "mode": "resize"},
        {"keys": "Super+Return", "command": "exec kitty", "mode": "default"},
    ]}));
    assert!(available(&app.st) && !words(&["notch", "keys"], &mut app.st));
    open(&mut app);
    assert_eq!(entry(&app, "wm/close").scene, Scene::Close);
    assert!(!app.st.notch.keys.entries.iter().any(|e| e.words_have("resize")));
}

#[test]
#[ignore = "how long a frame takes"]
fn cost() {
    transition::set_motion(Motion::Full);
    let mut app = app("left", "en");
    open(&mut app);
    for id in ["nuestros/lanzador", "wm/move-to-workspace-1", "shell/screenshot"] {
        let i = app.st.notch.keys.entries.iter().position(|e| e.id == id).unwrap();
        app.update(msg(Act::Pick(i)));
        let t = Instant::now();
        for _ in 0..200 {
            std::hint::black_box(view(&app.st, SCREEN));
        }
        let view = t.elapsed() / 200;
        let m = &app.st.notch.keys;
        let (scene, _, s) = m.example(i).unwrap();
        let look = desk::Look::now(BarPos::Left);
        let t = Instant::now();
        for n in 0..100 {
            std::hint::black_box(scenes::film(scene, look, &s, s.ms * n / 100, false, (504, 315), 12.0));
        }
        println!("{id}: view {view:?}, picture {:?}", t.elapsed() / 100);
    }
}

/// Review captures: `SHOTS=dir scripts/dev/cargo-prueba test --lib keys::tests::shots -- --ignored --test-threads 1`.
#[test]
#[ignore = "captures for review"]
fn shots_of_the_scenes() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = std::path::Path::new(&dir);
    let only = std::env::var("SCENE").unwrap_or_default();
    let of: Vec<Scene> = scenes::all().into_iter().filter(|s| format!("{s:?}").contains(&only)).collect();
    for (theme, tag) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        theme::set(theme);
        for (pos, place) in [(BarPos::Left, "left"), (BarPos::Top, "top")] {
            if (tag, place) == ("dark", "top") {
                continue;
            }
            let look = desk::Look::now(pos);
            const N: u32 = 7;
            let (w, h) = (300, 188);
            for (page, scenes) in of.chunks(9).enumerate() {
                let mut sheet = tiny_skia::Pixmap::new((w + 8) * (N + 1), (h + 8) * scenes.len() as u32).unwrap();
                sheet.fill(tiny_skia::Color::from_rgba8(120, 120, 130, 255));
                for (y, scene) in scenes.iter().enumerate() {
                    let way = scenes::usual(*scene);
                    let s = scenes::script(*scene, &way);
                    let start = s.acts[0].1 - 60;
                    let times = (0..N).map(|i| start + (s.ms - start) * i / (N - 1)).chain([s.still]);
                    for (x, t) in times.enumerate() {
                        let pm = scenes::film(*scene, look, &s, t, false, (w, h), 10.0).unwrap();
                        let at = (x as i32 * (w as i32 + 8) + if x == N as usize { 8 } else { 0 }, y as i32 * (h as i32 + 8));
                        sheet.draw_pixmap(at.0, at.1, pm.as_ref(), &Default::default(), Default::default(), None);
                    }
                    println!("{tag}-{place}-{page} row {y}: {scene:?}");
                }
                sheet.save_png(dir.join(format!("{tag}-{place}-{page}.png"))).unwrap();
            }
        }
    }
}

#[test]
#[ignore = "captures for review"]
fn shots_of_the_page() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = std::path::Path::new(&dir);
    transition::set_motion(Motion::Off);
    for (theme, tag, lang, pos) in [(Theme::Light, "light", "en", "left"), (Theme::Dark, "dark", "es", "top")] {
        theme::set(theme);
        let mut app = app(pos, lang);
        open(&mut app);
        for id in ["", "nuestros/espacios", "wm/close", "wm/move-to-workspace-1", "shell/screenshot", "medios/volume-down", "raton/mover", "raton/workspaces", "personal/custom0/", "wm/switch-applications"] {
            if let Some(i) = app.st.notch.keys.entries.iter().position(|e| e.id == id) {
                app.update(msg(Act::Pick(i)));
            }
            let el = frame_view(&app);
            let name = id.replace('/', "-");
            let path = dir.join(format!("page-{tag}{name}.png"));
            ui::render_to_png_scaled(el, 1400, 660, Scale::new(1.25), None, &path).unwrap();
        }
    }
    transition::set_motion(Motion::Full);
}
fn frame_view(app: &ShellApp) -> Element<Msg> {
    super::super::frame::view(&app.st, SCREEN).with(|s| s.background = Some(Color::hex(0x5b7f95)))
}

/// Its states for `pages_glass`.
pub fn in_glass() -> Vec<(String, ShellApp)> {
    ["", "nuestros/espacios", "wm/close", "shell/screenshot", "medios/volume-down", "raton/mover"]
        .map(|id| {
            let mut app = app("top", "en");
            open(&mut app);
            if let Some(i) = app.st.notch.keys.entries.iter().position(|e| e.id == id) {
                app.update(msg(Act::Pick(i)));
            }
            (if id.is_empty() { "keys".to_owned() } else { format!("keys-{}", id.replace('/', "-")) }, app)
        })
        .into()
}
