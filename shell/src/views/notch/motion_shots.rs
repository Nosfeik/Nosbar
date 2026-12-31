//! What slides and unfolds in Ajustes, the tabs and the controls, frame by
//! frame: checks, and strips of them to look at, dark and light, with
//! `scripts/dev/cargo-prueba test --profile prueba --lib notch::motion_shots -- --ignored --test-threads 1`
//! (writes `target/visual/motion/`).

use std::time::{Duration, Instant};

use serde_json::json;
use tiny_skia::Pixmap;

use super::super::motion_shots::strip;
use super::super::{settings, settings_p2, Msg, ShellApp};
use super::kit as k;
use super::pop_controls::{Act as Controls, Detail, Side as Sound};
use super::{pop_clock, pop_shots, widgets, Act, Page, Pop, NOTCH, POP};
use crate::settings::{self as cfg, Settings};
use crate::theme::{scoped, ColorStyle, Theme};
use crate::ui::transition::{motion, preview, preview_interrupted, set_now, Motion};
use crate::ui::{self, tween, App, Color, Effect, Element, Screen, Transition};

const SCREEN: Screen = Screen { width: 1280, height: 860 };
const MS: [u64; 7] = [0, 20, 40, 60, 80, 110, 170];

fn setup(theme: Theme, notch: bool) -> ShellApp {
    scoped(Some((theme, ColorStyle::parse(if notch { "ambxst" } else { "aylur" }).unwrap())));
    let mut s = Settings::builtin();
    for (k, v) in [("notch.enabled", if notch { "on" } else { "off" }), ("bar.position", "top"), ("general.language", "en")] {
        s.set_cli(k, v).unwrap();
    }
    cfg::install(s);
    let mut app = ShellApp::new();
    app.st.screen = SCREEN;
    pop_shots::sample(&mut app);
    pop_shots::laptop(&mut app);
    app
}

fn done() {
    set_now(None);
    tween::forget(NOTCH);
    tween::forget(POP);
    tween::forget(settings::WINDOW);
    scoped(None);
    cfg::install(Settings::builtin());
}

/// The transition of `window` that a change asks for.
fn asked(fx: Vec<Effect>, window: &str) -> Transition {
    let all = fx.into_iter().filter_map(|f| match f {
        Effect::Transition { window: w, transition } if w == window => Some(transition),
        _ => None,
    });
    all.last().expect("a transition")
}

fn go(app: &mut ShellApp, window: &str, msg: Msg) -> (Element<Msg>, Transition) {
    let t = asked(app.update(msg), window);
    (app.view(window, SCREEN), t)
}

fn section(i: i64) -> Msg {
    Msg::SetUi(settings::SECTION_KEY, i)
}

fn save(name: &str, theme: Theme, frames: &[Pixmap]) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/motion");
    std::fs::create_dir_all(&out).unwrap();
    strip(frames, &out.join(format!("{name}-{}.png", if theme == Theme::Light { "light" } else { "dark" })));
}

/// The controls opened, settled.
fn controls(app: &mut ShellApp, t0: Instant) {
    set_now(Some(t0));
    super::update(&mut app.st, Act::Pop(Pop::Controls));
    app.st.open.insert(POP);
    app.view(POP, SCREEN);
}

/// Frames of what a change sets off by itself, `ms` after `t0`.
fn glides(app: &ShellApp, t0: Instant, ms: &[u64]) -> Vec<Pixmap> {
    let frame = |m: &u64| {
        set_now(Some(t0 + Duration::from_millis(*m)));
        ui::render_pixmap_scaled(app.view(POP, SCREEN), SCREEN.width, SCREEN.height, ui::scale::Scale::new(1.0)).unwrap()
    };
    ms.iter().map(frame).collect()
}

/// Height of the box of the popup on screen now.
fn tall(app: &ShellApp) -> f32 {
    let e = app.view(POP, SCREEN);
    let ui::Kind::Box { children, .. } = e.kind else { panic!() };
    children[0].style.height.unwrap()
}

#[test]
fn a_list_of_the_controls_unfolds_without_jumps_and_then_rests() {
    if motion() != Motion::Full {
        return;
    }
    let mut app = setup(Theme::Dark, true);
    let t0 = Instant::now();
    controls(&mut app, t0);
    let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
    let folded = tall(&app);
    assert!(!app.animating(POP));
    // Open, shut and open again before it gets there; then the other one.
    let mut last = folded;
    let mut ms = 0;
    for (side, until) in [(Sound::Output, 40), (Sound::Output, 90), (Sound::Output, 600), (Sound::Output, 1200)] {
        app.update(Msg::Notch(Act::PopControls(Controls::Pick(side))));
        while ms < until {
            at(ms);
            let h = tall(&app);
            assert!((h - last).abs() < 14.0, "{ms} ms: {last} -> {h}");
            last = h;
            ms += 4;
        }
        assert!(app.animating(POP) == (until < 600), "{until}");
        if until == 600 {
            // The one in use and the two to choose from.
            assert_eq!(last, folded + 2.0 * super::pop_controls::step());
        }
    }
    assert_eq!(last, folded);
    done();
}

#[test]
fn a_choice_slides_and_then_rests() {
    if motion() != Motion::Full {
        return;
    }
    let mut app = setup(Theme::Light, true);
    let t0 = Instant::now();
    controls(&mut app, t0);
    super::update(&mut app.st, Act::PopControls(Controls::Detail(Some(Detail::Keyboard))));
    glides(&app, t0, &[0]);
    let layouts = &mut app.st.topics.get_mut("keyboard").unwrap()["layouts"];
    (layouts[0]["active"], layouts[1]["active"]) = (json!(false), json!(true));
    let f = glides(&app, t0, &[0, 60, 400]);
    assert!(f[0].data() != f[1].data() && f[1].data() != f[2].data());
    assert!(!app.animating(POP));
    done();
}

/// The tabs of the dashboard: the accent goes to its tab over the ones between
/// while the page goes by under them, and in no frame is it missing or cut, nor
/// is an icon it does not touch.
#[test]
fn going_to_another_tab_moves_the_accent_under_the_icons() {
    for side in [false, true] {
        let mut app = setup(Theme::Dark, true);
        if side {
            let mut s = crate::settings::with(|s| s.clone());
            s.set("bar.position", crate::settings::Val::Str("left".into())).unwrap();
            crate::settings::install(s);
            app.st.pos = crate::views::BarPos::Left;
        }
        app.st.open.insert(NOTCH);
        app.st.notch.page = Some(Page::Wallpapers);
        app.update(Msg::Many(Vec::new()));
        let was = app.view(NOTCH, SCREEN);
        let fx = app.update(Msg::Notch(Act::Open(Page::Kanban)));
        let (t, is) = (asked(fx, NOTCH), app.view(NOTCH, SCREEN));
        assert!(t.through && t.label().starts_with("slide-from-right"), "{}", t.label());
        let (_, back) = go(&mut app, NOTCH, Msg::Notch(Act::Open(Page::Widgets)));
        assert!(back.label().starts_with("slide-from-left"));
        let mut all = Vec::new();
        names(&was, &mut all);
        for name in ["notch-tabs", "notch-tabs-mark", "notch-dash"] {
            assert_eq!(all.iter().filter(|n| *n == name).count(), 1, "{name}");
        }
        let at = |n: &str| ui::locate(&is, SCREEN.width as f32, SCREEN.height as f32, n).unwrap();
        let (from, to) = (at("notch-tab-wallpapers"), at("notch-tab-kanban"));
        let (first, last) = (at("notch-tab-widgets"), at("notch-tabs-gear"));
        let frames = preview(Some(&was), &is, SCREEN.width, SCREEN.height, &t, true, &[0, 20, 40, 60, 80, 120, 160, 200, 300]);
        let (mut x0, accent, pane) = (0.0, k::accent(), k::pane());
        for (n, f) in frames.iter().enumerate() {
            let row = |y: f32, h: f32| (y as u32..(y + h) as u32).flat_map(|y| (first.0 as u32..last.0 as u32).map(move |x| (x, y)));
            let near = |(x, y): &(u32, u32), c: Color| {
                let p = f.pixel(*x, *y).unwrap();
                p.red().abs_diff(c.r) < 24 && p.green().abs_diff(c.g) < 24 && p.blue().abs_diff(c.b) < 24
            };
            let lit: Vec<_> = row(first.1, first.3).filter(|p| near(p, accent)).collect();
            // Whole, and always further on.
            assert!(lit.len() as f32 > from.2 * from.3 * 0.8, "frame {n}: {} px of the accent", lit.len());
            let x = lit.iter().map(|p| p.0 as f32).sum::<f32>() / lit.len() as f32;
            assert!(x + 1.0 >= x0, "frame {n}: {x0} -> {x}");
            x0 = x;
            // The one before both tabs is never touched, and nothing of the
            // page shows between two of them.
            let still = row(first.1, first.3).filter(|p| p.0 < (first.0 + first.2) as u32 && near(p, k::text())).count();
            assert!(still > 18, "frame {n}: {still} px of the first icon");
            let gap = (first.0 + first.2 + 2.0) as u32;
            let clear = (first.1 as u32..(first.1 + first.3) as u32).all(|y| near(&(gap, y), k::bg()) || near(&(gap, y), pane));
            assert!(clear, "frame {n}: something is seen between two tabs");
            let out = |r: (f32, f32, f32, f32)| (x - (r.0 + r.2 / 2.0)).abs();
            assert!(n > 0 || out(from) < 2.5, "it leaves from its place");
            assert!(n + 1 < frames.len() || out(to) < 2.5, "and gets there");
        }
        done();
    }
}

/// The calendar under the clock.
fn calendar() -> (ShellApp, Instant) {
    let mut app = setup(Theme::Dark, true);
    let t0 = Instant::now();
    set_now(Some(t0));
    super::update(&mut app.st, Act::Pop(Pop::Clock));
    app.st.open.insert(POP);
    app.view(POP, SCREEN);
    (app, t0)
}
fn later(by: i32) -> Msg {
    Msg::Notch(Act::PopClock(pop_clock::Act::Month(by)))
}
type Texts = Vec<(String, (f32, f32, f32, f32))>;
/// What the calendar says now: its days, and the names of the months.
fn month_texts(app: &ShellApp) -> (Texts, Texts) {
    let e = app.view(POP, SCREEN);
    let (w, h) = (SCREEN.width as f32, SCREEN.height as f32);
    let next = ui::locate(&e, w, h, "clock-month1").unwrap();
    // All of its card, but the border.
    let (left, right, top) = (next.0 + next.2 - super::widgets::calendar::wide() + 12.0, next.0 + next.2, next.1 + next.3 / 2.0);
    let all: Texts = ui::texts(&e, w, h).into_iter().filter(|(_, r)| r.0 >= left && r.0 < right && (0.0..360.0).contains(&(r.1 + 24.0 - top))).collect();
    let days = all.iter().filter(|(t, r)| r.1 > top + 40.0 && t.parse::<u32>().is_ok_and(|d| d < 32)).cloned().collect();
    (days, all.into_iter().filter(|(t, _)| t.contains(" 20")).collect())
}

/// Nothing that is read in a calendar is ever over something else, its name
/// is never blank, and the days go one way without a jump, however fast it
/// is asked for more.
#[test]
fn months_push_one_another_and_no_day_is_over_another() {
    if motion() != Motion::Full {
        return;
    }
    for every in [300, 88] {
        let (mut app, t0) = calendar();
        let mut last: Option<f32> = None;
        for ms in (0..1400).step_by(4) {
            set_now(Some(t0 + Duration::from_millis(ms)));
            if ms % every == 0 && ms / every < 4 {
                app.update(later(1));
            }
            if ms % every == 16 {
                // What the new month has comes on the way.
                let from = (chrono::Local::now().timestamp() + ms as i64 * 86_400, 3600);
                app.st.topics.insert("agenda", json!([{"title": "x", "from": from.0, "to": from.0 + from.1}]));
                let cuts = super::topic(&mut app.st, "agenda").into_iter().any(|m| matches!(m, Msg::Motion(..)));
                assert!(!cuts, "it cuts the way of the month");
            }
            let (days, names) = month_texts(&app);
            assert!(days.len() >= 36, "{ms}: {} days", days.len());
            for (i, (a, r)) in days.iter().enumerate() {
                for (b, q) in &days[i + 1..] {
                    let (w, h) = ((r.0 + r.2).min(q.0 + q.2) - r.0.max(q.0), (r.1 + r.3).min(q.1 + q.3) - r.1.max(q.1));
                    assert!(w <= 0.0 || h <= 0.0, "{ms} ms: {a} over {b}, {w}x{h}");
                }
            }
            let shown: f32 = names.iter().map(|(_, r)| r.2).sum();
            assert!((1..=2).contains(&names.len()) && shown > 20.0, "{ms} ms: {names:?}");
            assert!(names.len() == 1 || names[0].1 .0 + names[0].1 .2 <= names[1].1 .0 || names[1].1 .0 + names[1].1 .2 <= names[0].1 .0);
            let v = tween::shown("notch_pop/month").unwrap();
            assert!(last.is_none_or(|l| v >= l && v - l < 0.17), "{ms} ms: {last:?} -> {v}");
            last = Some(v);
        }
        assert_eq!(last, Some(4.0));
        assert!(!app.animating(POP));
        assert_eq!(month_texts(&app).0.len(), 42);
        done();
    }
}

/// Back before it gets there: the same month comes back from where it was.
#[test]
fn a_month_comes_back_the_way_it_went() {
    if motion() != Motion::Full {
        return;
    }
    let (mut app, t0) = calendar();
    let first = month_texts(&app);
    app.update(later(1));
    set_now(Some(t0 + Duration::from_millis(40)));
    let half = month_texts(&app);
    app.update(later(-1));
    let sorted = |mut t: Texts| {
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        t
    };
    assert_eq!(sorted(month_texts(&app).0), sorted(half.0));
    set_now(Some(t0 + Duration::from_millis(400)));
    assert_eq!(month_texts(&app), first);
    done();
}

fn names(el: &Element<Msg>, out: &mut Vec<String>) {
    out.extend(el.transition.as_deref().map(str::to_owned));
    (0..ui::child_count(el)).filter_map(|i| ui::child_at(el, i)).for_each(|c| names(c, out));
}

#[test]
#[ignore = "changes the global theme; writes target/visual/motion"]
fn motion_strips() {
    let (w, h) = (SCREEN.width, SCREEN.height);
    for theme in [Theme::Dark, Theme::Light] {
        for notch in [true, false] {
            let look = if notch { "notch" } else { "aylur" };
            let mut app = setup(theme, notch);
            settings_p2::shots::sample(&mut app.st);
            app.st.open.insert(settings::WINDOW);
            app.update(section(0));
            let a = app.view(settings::WINDOW, SCREEN);
            let (b, t) = go(&mut app, settings::WINDOW, section(5));
            save(&format!("settings-{look}"), theme, &preview(Some(&a), &b, w, h, &t, true, &MS));
            let (c, t) = go(&mut app, settings::WINDOW, section(1));
            save(&format!("settings-{look}-again"), theme, &preview_interrupted(&a, &b, &c, w, h, &t, true, 70, &MS));
            let small = Screen { width: 760, height: 640 };
            let view = |app: &ShellApp| app.view(settings::WINDOW, small);
            app.st.screen = small;
            let a = view(&app);
            let t = asked(app.update(section(6)), settings::WINDOW);
            save(&format!("settings-{look}-narrow"), theme, &preview(Some(&a), &view(&app), small.width, small.height, &t, true, &MS));
            done();
        }
        let mut app = setup(theme, true);
        app.st.open.insert(NOTCH);
        app.st.notch.page = Some(Page::Widgets);
        app.update(Msg::Many(Vec::new()));
        let a = app.view(NOTCH, SCREEN);
        let (b, t) = go(&mut app, NOTCH, Msg::Notch(Act::Open(Page::Kanban)));
        save("dash", theme, &preview(Some(&a), &b, w, h, &t, true, &MS));
        let (c, t) = go(&mut app, NOTCH, Msg::Notch(Act::Open(Page::Metrics)));
        save("dash-again", theme, &preview_interrupted(&a, &b, &c, w, h, &t, true, 70, &MS));
        app.st.open.remove(NOTCH);

        let mut t0 = Instant::now();
        let mut next = || {
            t0 += Duration::from_secs(5);
            t0
        };
        controls(&mut app, next());
        app.update(Msg::Notch(Act::PopControls(Controls::Pick(Sound::Output))));
        save("controls-unfold", theme, &glides(&app, next(), &MS));
        app.st.topics.get_mut("audio_devices").unwrap()["default_sink"] = json!("Sony WH-1000XM4");
        save("controls-output", theme, &glides(&app, next(), &MS));
        app.update(Msg::Notch(Act::PopControls(Controls::Pick(Sound::Output))));
        save("controls-fold", theme, &glides(&app, next(), &MS));
        let a = app.view(POP, SCREEN);
        let (b, t) = go(&mut app, POP, Msg::Notch(Act::PopControls(Controls::Detail(Some(Detail::Display)))));
        save("controls-page", theme, &preview(Some(&a), &b, w, h, &t, true, &MS));
        glides(&app, next(), &[0, 900]);
        let o = &mut app.st.topics.get_mut("outputs").unwrap()["outputs"][0];
        (o["scale"], o["rate"], o["mode"]) = (json!(1.5), json!(60.0), json!("1920x1080"));
        save("controls-screen", theme, &glides(&app, next(), &MS));
        let o = &mut app.st.topics.get_mut("outputs").unwrap()["outputs"][0];
        (o["scale"], o["rate"], o["mode"]) = (json!(1.0), json!(240.0), json!("2560x1600"));
        glides(&app, next(), &[0, 900]);
        let t0 = next();
        set_now(Some(t0));
        app.update(Msg::Notch(Act::PopControls(Controls::Output("HDMI-1".into()))));
        save("controls-monitor", theme, &glides(&app, t0, &MS));
        app.st.topics.get_mut("outputs").unwrap()["pending"] = json!({"seconds": 9});
        save("controls-keep", theme, &glides(&app, next(), &MS));
        app.st.topics.get_mut("outputs").unwrap()["pending"] = json!(null);
        app.update(Msg::Notch(Act::PopControls(Controls::Detail(Some(Detail::Keyboard)))));
        glides(&app, next(), &[0, 900]);
        let k = app.st.topics.get_mut("keyboard").unwrap();
        (k["layouts"][0]["active"], k["layouts"][1]["active"]) = (json!(false), json!(true));
        (k["caps"], k["num"]) = (json!(false), json!(true));
        save("controls-keyboard", theme, &glides(&app, next(), &MS));
        done();
    }
}
/// The rest of what changes in the notch and its popups, half way.
#[test]
#[ignore = "changes the global theme; writes target/visual/motion"]
fn change_strips() {
    use super::pop_presets::Act as Presets;
    use super::pop_tray::Act as Tray;
    use super::widgets::{nets, Detail as Card};
    const MS: [u64; 6] = [0, 30, 60, 90, 120, 180];
    let (w, h) = (SCREEN.width, SCREEN.height);
    let theme = Theme::Dark;
    let mut app = setup(theme, true);
    // What `msgs` change in `window`, with the transition they ask for.
    let play = |app: &mut ShellApp, window: &'static str, name: &str, act: &mut dyn FnMut(&mut ShellApp) -> Vec<Msg>| {
        let a = app.view(window, SCREEN);
        let msgs = act(app);
        let fx = app.update(Msg::Many(msgs));
        if !fx.iter().any(|f| matches!(f, Effect::Transition { window: w, .. } if w == window)) {
            return println!("{name}: none");
        }
        let t = asked(fx, window);
        println!("{name}: {} {}", t.label(), t.ms);
        save(name, theme, &preview(Some(&a), &app.view(window, SCREEN), w, h, &t, true, &MS));
    };
    app.st.topics.extend(widgets::shots::app().st.topics);
    let pop = |app: &mut ShellApp, p: Pop| {
        app.st.open.remove(POP);
        app.st.notch.pop = None;
        super::update(&mut app.st, Act::Pop(p));
        app.st.open.insert(POP);
        app.update(Msg::Many(Vec::new()));
        app.view(POP, SCREEN);
    };
    pop(&mut app, Pop::Presets);
    drop(super::topic(&mut app.st, "presets"));
    let own: Vec<String> = k_items(&app.st.topic("presets")["presets"]).iter().map(|p| p["id"].as_str().unwrap().to_owned()).collect();
    println!("{own:?}");
    play(&mut app, POP, "presets-edit", &mut |a| super::update(&mut a.st, Act::PopPresets(Presets::Edit(own[0].clone()))));
    play(&mut app, POP, "presets-done", &mut |a| super::update(&mut a.st, Act::PopPresets(Presets::Done)));
    pop(&mut app, Pop::Tray);
    play(&mut app, POP, "tray-edit", &mut |a| super::update(&mut a.st, Act::PopTray(Tray::Edit)));
    play(&mut app, POP, "tray-back", &mut |a| super::update(&mut a.st, Act::PopTray(Tray::Back)));
    super::update(&mut app.st, Act::PopTray(Tray::Menu(":1.Vesktop/x".into())));
    play(&mut app, POP, "tray-menu", &mut |a| super::topic(&mut a.st, "tray_tree"));
    play(&mut app, POP, "tray-enter", &mut |a| super::update(&mut a.st, Act::PopTray(Tray::Enter(5))));
    play(&mut app, POP, "tray-out", &mut |a| super::update(&mut a.st, Act::PopTray(Tray::Back)));
    pop(&mut app, Pop::Wifi);
    drop(super::topic(&mut app.st, "wifi"));
    play(&mut app, POP, "wifi-more", &mut |a| super::update(&mut a.st, Act::Nets(nets::Act::More("wifi-Oficina".into()))));
    play(&mut app, POP, "wifi-sure", &mut |a| super::update(&mut a.st, Act::Nets(nets::Act::Sure(true))));
    play(&mut app, POP, "wifi-less", &mut |a| super::update(&mut a.st, Act::Nets(nets::Act::More("wifi-Oficina".into()))));
    play(&mut app, POP, "wifi-busy", &mut |a| {
        a.st.topics.get_mut("wifi").unwrap()["busy"] = json!("Oficina");
        super::topic(&mut a.st, "wifi")
    });
    play(&mut app, POP, "wifi-done", &mut |a| {
        let v = a.st.topics.get_mut("wifi").unwrap();
        v["busy"] = json!(null);
        v["networks"].as_array_mut().unwrap().swap(0, 1);
        (v["networks"][0]["active"], v["networks"][1]["active"]) = (json!(true), json!(false));
        super::topic(&mut a.st, "wifi")
    });
    play(&mut app, POP, "wifi-gone", &mut |a| {
        a.st.topics.get_mut("wifi").unwrap()["networks"].as_array_mut().unwrap().remove(2);
        super::topic(&mut a.st, "wifi")
    });
    app.st.open.remove(POP);
    app.st.open.insert(NOTCH);
    app.st.notch.page = Some(Page::Widgets);
    app.update(Msg::Many(Vec::new()));
    let card = |d| move |a: &mut ShellApp| super::update(&mut a.st, Act::Widgets(widgets::Act::Detail(d)));
    play(&mut app, NOTCH, "detail-night", &mut card(Some(Card::Night)));
    play(&mut app, NOTCH, "detail-wifi", &mut card(Some(Card::Wifi)));
    play(&mut app, NOTCH, "detail-outputs", &mut card(Some(Card::Output)));
    play(&mut app, NOTCH, "detail-none", &mut card(None));
    app.st.notch.page = Some(Page::Metrics);
    app.update(Msg::Many(Vec::new()));
    for tab in [super::metrics::Tab::Sensors, super::metrics::Tab::Procs] {
        play(&mut app, NOTCH, &format!("metrics-{tab:?}"), &mut |a| super::update(&mut a.st, Act::Metrics(super::metrics::Act::Tab(tab))));
    }
    app.st.notch.page = Some(Page::Rog);
    app.update(Msg::Many(Vec::new()));
    for tab in [super::rog::Tab::Limits, super::rog::Tab::Fans] {
        play(&mut app, NOTCH, &format!("rog-{tab:?}"), &mut |a| super::update(&mut a.st, Act::Rog(super::rog::Act::Tab(tab))));
    }
    done();
}
fn k_items(v: &serde_json::Value) -> &[serde_json::Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The tab under the pointer stays there when the page changes.
#[test]
fn the_dots_stand_still_from_one_page_to_the_next() {
    let mut app = setup(Theme::Dark, true);
    app.st.open.insert(NOTCH);
    let at = [Page::Widgets, Page::Wallpapers, Page::Metrics, Page::Rog, Page::Kanban].map(|p| {
        app.st.notch.page = Some(p);
        app.update(Msg::Many(Vec::new()));
        ui::locate(&app.view(NOTCH, SCREEN), SCREEN.width as f32, SCREEN.height as f32, "notch-tab-widgets")
    });
    let at = at.map(|r| r.unwrap().0);
    assert!(at.windows(2).all(|w| w[0] == w[1]), "{at:?}");
    done();
}
/// The capture bar grows for a video: its box goes there, and each choice
/// keeps its ink on it.
#[test]
fn the_capture_bar_grows_with_its_choices() {
    use crate::services::screenshot::snip::Kind;
    use crate::views::snip::{Act, BAR_NAME};
    let mut app = setup(Theme::Light, true);
    let screen = Screen { width: 900, height: 120 };
    let mut view = |kind| {
        app.update(Msg::Snip(Act::Kind(kind)));
        super::capture::view(&app.st, screen)
    };
    let (a, b) = (view(Kind::Photo), view(Kind::Video));
    view(Kind::Photo);
    let t = Transition::fade().stagger(16).resize(BAR_NAME);
    let frames = preview(Some(&a), &b, 900, 120, &t, true, &[0, 60, 200]);
    let line = |f: &tiny_skia::Pixmap| (0..900).filter(|x| f.pixel(*x, 70).is_some_and(|p| p.alpha() == 255)).count() as f32;
    let (from, half, to) = (line(&frames[0]), line(&frames[1]), line(&frames[2]));
    assert!(from + 10.0 < half && half + 10.0 < to, "{from} {half} {to}");
    for (f, e, on) in [(&frames[0], &a, "snip_photo"), (&frames[2], &b, "snip_video")] {
        let (x, y, w, _) = ui::locate(e, 900.0, 120.0, on).unwrap();
        // The middle of the button, where only its icon can be white.
        let white = |i: u32| f.pixel(x as u32 + 12 + i % 24, y as u32 + 12 + i / 24).is_some_and(|p| p.red() > 250);
        assert!(w > 24.0 && (0..24 * 24).filter(|i| white(*i)).count() > 20, "{on}");
    }
    done();
}
