use serde_json::json;

use super::*;
use crate::session::{pretend, Wm};
use crate::theme::Theme;
use crate::ui::{probe::Probe, tween, App, Chord, Screen};

const SCREEN: Screen = Screen { width: 1920, height: 1200 };

fn wallpapers(n: usize, active: Option<usize>) -> Value {
    let all: Vec<Value> = (0..n)
        .map(|i| json!({"index": i, "path": format!("/w/{i}.jpg"), "name": format!("{i}.jpg"), "thumb": "", "active": active == Some(i)}))
        .collect();
    json!({"dir": "/w", "count": n, "rows": all.chunks(3).map(|c| c.to_vec()).collect::<Vec<_>>()})
}

/// Someone who has just come, on a desktop with a dock.
fn fresh() -> ShellApp {
    dock::PRETEND.set(true);
    let mut s = Settings::builtin();
    s.set_cli("notch.enabled", "on").unwrap();
    cfg::install(s);
    let mut app = ShellApp::new();
    app.st.screen = SCREEN;
    app.on_command(&["bar", "default", "left"].map(String::from)).0.unwrap();
    app.st.topics.insert("wallpapers", wallpapers(11, Some(2)));
    app
}
fn open(app: &mut ShellApp) {
    app.on_command(&["open", WINDOW].map(String::from)).0.unwrap();
    app.welcome.since = None;
    // The folders of this machine are not of the tests.
    app.welcome.folders = vec!["/w".into()];
}
fn there(app: &ShellApp) -> bool {
    app.windows().iter().any(|w| w.name == WINDOW)
}
fn over(app: &mut ShellApp, i: usize, on: bool) {
    let fx = app.update(act(Act::Over(i, on)));
    assert!(fx.iter().any(|e| matches!(e, Effect::Timer { id: REST, .. })), "it waits first");
    app.on_timer(REST);
}
fn get(key: &str) -> Val {
    cfg::with(|s| s.get(key))
}
fn word(key: &str) -> String {
    cfg::with(|s| s.s(key))
}

#[test]
fn it_opens_by_itself_once_the_bar_is_up_and_only_for_who_is_new() {
    let starts = |fx: &[Effect]| fx.iter().any(|e| matches!(e, Effect::Timer { id: START, .. }));
    let bar = ["bar", "default", "left"].map(String::from);
    let mut app = ShellApp::new();
    assert!(!starts(&app.on_command(&bar).1), "with settings, or done before");
    let mut app = ShellApp::new();
    app.welcome.due = true;
    assert!(starts(&app.on_command(&bar).1));
    assert!(!starts(&app.on_command(&bar).1), "once");
}

#[test]
fn each_choice_writes_its_own() {
    let _here = pretend(Wm::Hyprland);
    let mut app = fresh();
    open(&mut app);
    let mut done = Vec::new();
    for step in [Step::Bar, Step::Theme, Step::Accent, Step::Dock] {
        while app.welcome.step() != step {
            app.update(act(Act::Go(1)));
        }
        let all = choices(&app.welcome, &app.st);
        for (i, c) in all.iter().enumerate() {
            app.update(act(Act::Pick(i)));
            assert_eq!(chosen(&app.welcome, &app.st), Some(i), "{}", c.id);
            for (k, v) in &c.sets {
                assert_eq!(get(k), *v, "{}", c.id);
                done.push((*k, v.to_json().to_string()));
            }
        }
    }
    let has = |k: &str, v: &str| assert!(done.contains(&(cfg::def(k).unwrap().key, json!(v).to_string())), "{k} {v}: {done:?}");
    ["top", "left", "right"].iter().for_each(|v| has("bar.position", v));
    ["dark", "light"].iter().for_each(|v| has("bar.theme", v));
    has("bar.theme_auto", BY_HOUR);
    ["wallpaper", "mono", "blue", "slate"].iter().for_each(|v| has("notch.accent", v));
    ["never", "always"].iter().for_each(|v| has("dock.hide", v));
    assert!(done.contains(&("dock.enabled", "false".into())));
    // A wallpaper without colors gives no accent.
    app.update(act(Act::Go(-1)));
    app.welcome.mute = true;
    app.update(act(Act::Pick(1)));
    assert!(choices(&app.welcome, &app.st).iter().all(|c| c.id != "wallpaper"));
    // The bar went where it was said.
    assert_eq!(app.st.pos, BarPos::Right);
}

#[test]
fn what_is_looked_at_goes_away_with_the_pointer() {
    let _here = pretend(Wm::Hyprland);
    let mut app = fresh();
    open(&mut app);
    assert_eq!((app.st.pos, chosen(&app.welcome, &app.st)), (BarPos::Top, Some(0)));
    over(&mut app, 1, true);
    // The bar itself moves, the window stays, and what is chosen is what was.
    assert_eq!((app.st.pos, chosen(&app.welcome, &app.st)), (BarPos::Left, Some(0)));
    assert!(there(&app));
    // From one to the next without going back in between.
    app.update(act(Act::Over(1, false)));
    app.update(act(Act::Over(2, true)));
    assert_eq!(app.st.pos, BarPos::Left);
    app.on_timer(REST);
    assert_eq!(app.st.pos, BarPos::Right);
    over(&mut app, 2, false);
    assert_eq!((app.st.pos, word("bar.side")), (BarPos::Top, "left".into()));
    assert!(!cfg::with(|s| s.is_user_set("bar.position")));
    // Chosen while another is looked at.
    over(&mut app, 2, true);
    app.update(act(Act::Pick(1)));
    over(&mut app, 2, false);
    assert_eq!((app.st.pos, word("bar.position")), (BarPos::Left, "left".into()));
}

/// The pointer was in the middle of the screen, where it opens.
#[test]
fn it_opens_as_things_are_wherever_the_pointer_is() {
    let _here = pretend(Wm::Hyprland);
    let mut app = fresh();
    app.on_command(&["open", WINDOW].map(String::from)).0.unwrap();
    assert!(app.welcome.since.is_some());
    app.update(act(Act::Over(1, true)));
    app.on_timer(REST);
    assert_eq!((app.st.pos, app.welcome.want), (BarPos::Top, None));
    // A click there is a click.
    app.update(act(Act::Pick(1)));
    assert_eq!(app.st.pos, BarPos::Left);
}

#[test]
fn leaving_at_any_moment_keeps_what_was_chosen() {
    let _here = pretend(Wm::Hyprland);
    // However it goes: its own button, Escape, another window that opens.
    let ways: [fn(&mut ShellApp); 3] = [
        |a| drop(a.update(act(Act::Close))),
        |a| drop(a.on_escape(WINDOW)),
        |a| drop(a.on_command(&["settings", "open"].map(String::from))),
    ];
    for leave in ways {
        let mut app = fresh();
        open(&mut app);
        app.update(act(Act::Pick(1)));
        app.update(act(Act::Go(1)));
        over(&mut app, 1, true);
        assert_eq!(word("bar.theme"), "light");
        leave(&mut app);
        assert!(!there(&app) && !app.welcome.on);
        assert_eq!((word("bar.position"), word("bar.theme"), app.st.pos), ("left".into(), "dark".into(), BarPos::Left));
        assert!(cfg::with(|s| s.b(service::DONE)));
        // What it had armed does nothing any more.
        app.on_timer(REST);
        assert_eq!(word("bar.theme"), "dark");
    }
    // A click out of it is not leaving.
    let mut app = fresh();
    open(&mut app);
    app.on_outside_click(WINDOW);
    assert!(there(&app));
}

#[test]
fn forward_back_and_done() {
    let _here = pretend(Wm::Hyprland);
    let mut app = fresh();
    open(&mut app);
    let all = [Step::Bar, Step::Theme, Step::Wallpaper, Step::Accent, Step::Dock];
    assert_eq!(app.welcome.steps, all);
    app.update(act(Act::Go(-1)));
    assert_eq!(app.welcome.step(), Step::Bar);
    for step in &all[1..] {
        app.update(act(Act::Go(1)));
        assert_eq!(app.welcome.step(), *step);
    }
    app.update(act(Act::Go(-1)));
    assert_eq!(app.welcome.step(), Step::Accent);
    app.update(act(Act::Go(1)));
    // Nothing is missing: that was it.
    app.update(act(Act::Go(1)));
    assert!(!there(&app) && cfg::with(|s| s.b(service::DONE)));
    // With something missing, that comes last, and there is a way back.
    open(&mut app);
    app.welcome.missing = service::Missing::of(service::NEEDS.iter().take(1).collect(), None);
    all.iter().for_each(|_| drop(app.update(act(Act::Go(1)))));
    assert_eq!((app.welcome.step(), there(&app)), (Step::Missing, true));
    app.update(act(Act::Go(-1)));
    app.update(act(Act::Go(1)));
    assert_eq!(app.welcome.step(), Step::Missing);
    app.update(act(Act::Go(1)));
    assert!(!there(&app));
    // Nothing chosen, nothing changed.
    assert!(cfg::with(|s| s.to_toml()).lines().filter(|l| l.contains(" = ")).all(|l| ["version = 1", "welcomed = true", "enabled = \"on\""].contains(&l)));
    // Without a dock there is no step for it.
    dock::PRETEND.set(false);
    open(&mut app);
    assert_eq!(app.welcome.steps, all[..4]);
}

fn press(app: &mut ShellApp, key: KeyPress) {
    let _ = app.view(WINDOW, SCREEN);
    if app.on_chord(WINDOW, Chord { key: &key, sym: 0, mods: 0, field: None, end: true }).is_none() {
        app.on_key(WINDOW, key);
    }
}

#[test]
fn all_of_it_with_the_keyboard() {
    use KeyPress::*;
    let _here = pretend(Wm::Hyprland);
    let mut app = fresh();
    open(&mut app);
    // The first arrow lands on what is chosen; the next looks at another.
    press(&mut app, Right);
    assert_eq!(app.focus.on(), Some("welcome-choice-0"));
    press(&mut app, Right);
    app.on_timer(REST);
    assert_eq!((app.focus.on(), app.st.pos, chosen(&app.welcome, &app.st)), (Some("welcome-choice-1"), BarPos::Left, Some(0)));
    // Enter chooses it, and again goes on, where what is chosen is marked.
    press(&mut app, Enter);
    assert_eq!((app.welcome.step(), word("bar.position")), (Step::Bar, "left".into()));
    press(&mut app, Enter);
    assert_eq!((app.welcome.step(), app.focus.on()), (Step::Theme, Some("welcome-choice-0")));
    // The next step comes up under the pointer, which is where it was left.
    app.update(act(Act::Over(1, true)));
    app.on_timer(REST);
    assert_eq!((app.focus.on(), word("bar.theme")), (Some("welcome-choice-0"), "dark".into()));
    press(&mut app, Right);
    press(&mut app, Enter);
    press(&mut app, Enter);
    assert_eq!((app.welcome.step(), word("bar.theme")), (Step::Wallpaper, "light".into()));
    assert_eq!(app.focus.on(), Some("welcome-choice-2"));
    // Down, from line to line, and out to the buttons.
    press(&mut app, Down);
    assert_eq!(app.focus.on(), Some("welcome-choice-6"));
    press(&mut app, Enter);
    assert_eq!(chosen(&app.welcome, &app.st), Some(6));
    press(&mut app, Tab);
    assert_eq!(app.focus.on(), Some("welcome-folder-0"));
    let mut seen = Vec::new();
    while app.focus.on() != Some("welcome-next") {
        seen.push(app.focus.on().unwrap().to_owned());
        press(&mut app, Tab);
        assert!(seen.len() < 9, "{seen:?}");
    }
    assert!(seen.contains(&"welcome-browse".into()) && seen.contains(&"welcome-back".into()), "{seen:?}");
    press(&mut app, Enter);
    assert_eq!(app.welcome.step(), Step::Accent);
    press(&mut app, Escape);
    assert!(!there(&app));
    // With nothing marked Enter goes on.
    open(&mut app);
    press(&mut app, Enter);
    assert_eq!(app.welcome.step(), Step::Theme);
}

/// With less motion (`notch::still_tests`): the window that comes and goes, its
/// steps, and the desktop that shows what the pointer is on.
#[test]
fn it_does_not_move_with_less_motion() {
    use super::super::notch::still_tests::{look, most, Scene};
    use crate::ui::transition::{self, Motion};
    let _here = pretend(Wm::Hyprland);
    look(Theme::Dark);
    let mut clock = Instant::now();
    for motion in [Motion::Reduced, Motion::Off] {
        transition::set_motion(motion);
        let mut s = Scene::of(fresh(), clock);
        let mut out = Vec::new();
        let mut done = |s: &mut Scene, what: String| {
            let (asked, moved) = s.count();
            out.push((what, asked, moved));
        };
        open(&mut s.app);
        let fx = App::take_effects(&mut s.app);
        s.run("open", fx);
        done(&mut s, "open".into());
        for at in 0..s.app.welcome.steps.len() {
            let step = s.app.welcome.step();
            assert_eq!(s.app.welcome.at, at);
            // The other two change the theme and the accent of the process.
            for i in 0..if matches!(step, Step::Bar | Step::Dock) { 3 } else { 0 } {
                let _ = s.app.update(act(Act::Over(i, true)));
                s.timer(&format!("{step:?} {i}"), REST);
                done(&mut s, format!("{step:?} {i}"));
            }
            s.act("away", act(Act::Over(2, false)));
            s.timer("back", REST);
            done(&mut s, format!("{step:?} as it was"));
            if at + 1 < s.app.welcome.steps.len() {
                s.act("next", act(Act::Go(1)));
                done(&mut s, format!("after {step:?}"));
            }
        }
        s.act("before", act(Act::Go(-1)));
        done(&mut s, "one back".into());
        s.act("close", act(Act::Close));
        done(&mut s, "close".into());
        assert!(!there(&s.app) && s.odd.is_empty(), "{motion:?}: {}", s.odd.join("\n"));
        // What hangs from a bar that goes to another side fades there and here.
        let most = if motion == Motion::Off { 0 } else { 2 * most() };
        let more: Vec<_> = out.iter().filter(|(_, asked, moved)| *asked > most || *moved > 0).collect();
        assert!(more.is_empty(), "{motion:?}, {most} at most: {more:?}");
        clock = s.now;
    }
    transition::set_now(None);
    transition::set_motion(Motion::Full);
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// Each step in each language, and the page of what is missing.
fn each(mut f: impl FnMut(&str, &ShellApp)) {
    for lang in ["es", "en"] {
        let mut app = fresh();
        let mut s = cfg::current();
        s.set_cli("general.language", lang).unwrap();
        cfg::install(s);
        open(&mut app);
        for at in 0..app.welcome.steps.len() {
            f(&format!("{lang}-{}-{:?}", at + 1, app.welcome.step()).to_lowercase(), &app);
            if at + 1 < app.welcome.steps.len() {
                app.update(act(Act::Go(1)));
                app.welcome.folders = ["/usr/share/backgrounds", "/usr/share/hypr", "/w"].map(Into::into).to_vec();
            }
        }
        app.welcome.missing = service::Missing::of(service::NEEDS.iter().take(10).collect(), Some(0));
        app.welcome.steps.push(Step::Missing);
        app.welcome.at = app.welcome.steps.len() - 1;
        f(&format!("{lang}-6-missing"), &app);
    }
}

#[test]
fn everything_is_big_enough_to_click_and_inside_the_window() {
    let _here = pretend(Wm::Hyprland);
    for (w, h) in [(1920.0, 1200.0), (1280.0, 720.0)] {
        let screen = Screen { width: w as u32, height: h as u32 };
        each(|name, app| {
            for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 2.0] {
                let small = super::super::focus::clicks::small(|| tween::at_rest(|| app.view(WINDOW, screen)), (w, h), scale);
                assert!(small.is_empty(), "{name} at {scale}: {small:?}");
            }
            // The main ones are 48, and all of it has its room.
            let el = tween::at_rest(|| app.view(WINDOW, screen));
            let mut probe = Probe::new();
            let stage = ui::locate(&el, w, h, STAGE_KEY);
            for key in ["welcome-next", "welcome-close", "welcome-choice-0", "welcome-choice-1", "welcome-choice-2"] {
                if let Some(r) = probe.rect_of(&el, w, h, key) {
                    assert!(r.2.min(r.3) >= size::MAIN, "{name}: {key} {r:?}");
                    let of = stage.filter(|_| key.starts_with("welcome-choice")).unwrap_or((0.0, 0.0, w, h));
                    assert!(r.0 >= of.0 - 0.5 && r.0 + r.2 <= of.0 + of.2 + 0.5 && r.1 >= of.1 - 0.5 && r.1 + r.3 <= of.1 + of.3 + 0.5, "{name}: {key} {r:?} in {of:?}");
                }
            }
        });
    }
}

#[test]
fn it_says_it_whole_in_both_languages() {
    let _here = pretend(Wm::Hyprland);
    let mut found = Vec::new();
    each(|name, app| {
        for scale in [1.0, 1.25] {
            // The folders and the programs are names; what is typed scrolls.
            let tight = ui::fit::tight(|| tween::at_rest(|| app.view(WINDOW, SCREEN)), (1920.0, 1200.0), scale);
            found.extend(tight.into_iter().filter(|(t, _)| !t.starts_with("sudo") && !t.starts_with("curl")).map(|(t, by)| format!("{name} at {scale}: {t:?} by {by:.0}")));
        }
    });
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Who comes from a system in Spanish reads it in Spanish, and so does the rest
/// of the bar from then on; anybody else, in English.
#[test]
fn it_is_in_the_language_of_the_system() {
    let _here = pretend(Wm::Hyprland);
    for (spanish, says) in [(false, "Top"), (true, "Arriba")] {
        crate::i18n::PRETEND.set(spanish);
        let mut app = fresh();
        let mut s = cfg::current();
        service::start(&mut s, crate::i18n::system_spanish(), false);
        cfg::install(s);
        open(&mut app);
        assert!(choices(&app.welcome, &app.st).iter().any(|c| c.name == says), "{says}");
        app.update(act(Act::Close));
        assert_eq!(word("general.language"), if spanish { "auto" } else { "en" });
        assert_eq!(word("notch.outline"), "auto");
    }
    crate::i18n::PRETEND.set(false);
}

/// `scripts/dev/cargo-prueba test --profile prueba --lib welcome_shots -- --ignored --test-threads 1`
/// (writes `target/visual/welcome/`).
#[test]
#[ignore = "changes the global theme; writes target/visual/welcome"]
fn welcome_shots() {
    let _here = pretend(Wm::Hyprland);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/welcome");
    std::fs::create_dir_all(&out).unwrap();
    for t in [Theme::Dark, Theme::Light] {
        theme::set(t);
        each(|name, app| {
            theme::set(t);
            let wall = ui::spacer().with(|s| s.background = Some(Color::hex(if theme::is_light() { 0x9fc3b1 } else { 0x4a7a66 })));
            let el = tween::at_rest(|| app.view(WINDOW, Screen { width: 760, height: 460 }));
            let pm = ui::render_pixmap_scaled(ui::overlay(vec![wall, el]), 1520, 920, ui::scale::Scale::new(2.0)).unwrap();
            pm.save_png(out.join(format!("{name}-{}.png", if theme::is_light() { "claro" } else { "oscuro" }))).unwrap();
        });
    }
    theme::set(Theme::Dark);
}
