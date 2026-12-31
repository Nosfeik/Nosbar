//! The bar and every small menu in glass, dark and light: each of them with its bar on a
//! wallpaper as it is on a screen of 2560x1600 at 1.25, and on the worst body there can be.
//!
//! `contrast_on_glass_of_the_bar` runs with the other tests. To look at them:
//! `NOSBAR_PAPERS=<folder of png> scripts/dev/cargo-prueba test --profile prueba --lib bar_glass_shots -- --ignored`
//! (writes `target/visual/barra/`, or in `NOSBAR_SHOTS`; `NOSBAR_ONLY=wifi` for some of them).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::json;

use super::super::{left_dock, BarPos, Msg, ShellApp};
use super::{pop_shots, radio_tests, scales, sound_tests, BAR, LIVE, POP};
use crate::settings as cfg;
use crate::theme::{self, ColorStyle, Palette, Theme};
use crate::ui::glass::{Behind, Recipe};
use crate::ui::scale::{viewing, Scale};
use crate::ui::{self, tween, Align, App, Color, Element, Kind, Made, Screen};
use crate::views::focus::clicks;

const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const FACTOR: f32 = 1.25;
const PX: (usize, usize) = (2560, 1600);

/// The window of the bar that is there.
fn of(pos: BarPos) -> &'static str {
    if pos == BarPos::Top { BAR } else { pos.window() }
}

/// Each surface: its name, the app, the window of the bar it is with, and if a menu is open.
fn all(mut see: impl FnMut(&str, &ShellApp, &'static str, bool)) {
    // The bars, with all that comes and goes in them.
    scales::each_on(SCREEN, |name, app, window, _| {
        let what = name.splitn(3, ' ').nth(2).unwrap_or(name);
        let bar = of(app.st.pos);
        match (window, what) {
            (POP, _) if name.starts_with("es") => see(&format!("menu {what}"), app, bar, true),
            (LIVE, _) if bar != BAR && name.starts_with("en") => see("live notch", app, LIVE, false),
            _ if window == bar && what != "bar, workspace 10" && name.starts_with("en") => see(what, app, bar, false),
            _ => {}
        }
    });
    for pos in ["top", "left", "right"] {
        bars(pos, &mut see);
    }
    scales::inside(|what, app, window| {
        if window == POP {
            see(&format!("menu {what}"), app, of(app.st.pos), true);
        }
    });
    for pos in ["top", "left"] {
        radio_tests::settings(&[("bar.position", pos), ("general.language", "es")]);
        radio_tests::states(|name, app| see(&format!("menu {name}"), app, of(BarPos::parse(pos).unwrap()), true));
        pops(pos, &mut see);
    }
    radio_tests::done();
}

/// The bar at rest, with music, a timer, a recording, a countdown, ten workspaces.
fn bars(pos: &str, see: &mut impl FnMut(&str, &ShellApp, &'static str, bool)) {
    let bar = of(BarPos::parse(pos).unwrap());
    let with = |more: &[(&str, &str)]| radio_tests::settings(&[&[("bar.position", pos), ("general.language", "en"), ("bar.clock_format", "%I:%M %p")], more].concat());
    let app = || {
        let mut a = sound_tests::sounds(3);
        a.st.screen = SCREEN;
        pop_shots::sample(&mut a);
        a.on_topic("notifications", &json!({"count": 0, "dnd": {"enabled": false}}));
        a.on_topic("wm", &json!({"workspaces": [{"id": 1, "windows": 1}, {"id": 2, "windows": 2}, {"id": 3, "windows": 0}, {"id": 4, "windows": 1, "urgent": true}], "active": 2}));
        a.on_topic("sys", &json!({"clock": {"hour": "21", "minutes": "57"}, "battery": {"percent": 74, "status": "Discharging", "on_ac": false},
            "network": {"type": "wifi", "style": "high", "ssid": "Casa 5G"}}));
        a
    };
    with(&[]);
    let mut a = app();
    see("bar at rest", &a, bar, false);
    a.on_topic("media", &json!({"preferred": super::bar_shots::song(super::bar_shots::COVER), "players": []}));
    a.on_topic("notifications", &json!({"count": 3, "dnd": {"enabled": false}}));
    see("bar with music", &a, bar, false);
    a.on_topic("media", &json!({"preferred": super::bar_shots::song(""), "players": []}));
    let until = chrono::Utc::now().timestamp_millis() + 754_000;
    a.on_topic("activity", &json!({"items": [{"id": "timer", "icon": "\u{e492}", "until": until, "tint": "pink"}, {"id": "copy", "icon": "\u{e196}", "progress": 0.6, "tint": "green"}]}));
    a.on_topic("sys", &json!({"clock": {"hour": "21", "minutes": "57"}, "battery": {"percent": 62, "status": "Charging", "on_ac": true}}));
    see("bar with a timer, no cover", &a, bar, false);
    a.on_topic("recording", &json!({"active": true, "elapsed": 61}));
    a.on_topic("privacy", &json!({"mic": ["Zoom"], "camera": true, "screen": true}));
    a.on_topic("sys", &json!({"clock": {"hour": "21", "minutes": "57"}, "battery": {"percent": 9, "status": "Discharging"}}));
    a.on_topic("notifications", &json!({"count": 0, "dnd": {"enabled": true}}));
    see("bar recording, low battery", &a, bar, false);
    a.on_topic("recording", &json!({"active": false, "countdown": 3}));
    see("bar counting down", &a, bar, false);
    let spaces: Vec<_> = (1..=10).map(|n| json!({"id": n, "windows": n % 3, "apps": [], "urgent": n == 4})).collect();
    let mut a = app();
    a.on_topic("wm", &json!({"workspaces": spaces, "active": 7}));
    for style in ["circles", "dots", "numbers", "kanji", "glyphs", "icons"] {
        for current in ["ghost", "fill", "line"] {
            with(&[("workspaces.style", style), ("workspaces.current", current)]);
            see(&format!("workspaces {style}, {current}"), &a, bar, false);
        }
    }
}

/// The menus with a normal day in them.
fn pops(pos: &str, see: &mut impl FnMut(&str, &ShellApp, &'static str, bool)) {
    use super::{pop_presets, Act, Pop};
    let bar = of(BarPos::parse(pos).unwrap());
    let mut a = ShellApp::new();
    a.bar_open = true;
    a.st.screen = SCREEN;
    pop_shots::sample(&mut a);
    pop_shots::laptop(&mut a);
    drop(super::topic(&mut a.st, "presets"));
    let mut open = |a: &mut ShellApp, pop: Pop, act: Option<Act>, what: &str| {
        a.st.open.remove(POP);
        let _ = super::update(&mut a.st, Act::Pop(pop));
        a.st.open.insert(POP);
        a.st.notch.pop = Some(pop);
        if let Some(act) = act {
            let _ = super::update(&mut a.st, act);
        }
        see(&format!("menu {what}"), a, bar, true);
    };
    open(&mut a, Pop::Clock, None, "clock, a timer");
    open(&mut a, Pop::Presets, Some(Act::PopPresets(pop_presets::Act::Edit("focus".into()))), "presets, one edited");
    open(&mut a, Pop::Battery, None, "battery, on the laptop");
    // Some of the icons are behind the arrow.
    radio_tests::settings(&[("bar.position", pos), ("general.language", "es"), ("notch.tray_hidden", "steam|blueman|Telegram")]);
    open(&mut a, Pop::Tray, None, "tray, the ones behind");
    a.st.topics.insert("updates", json!({"count": 0, "checking": false, "failed": [], "list": []}));
    open(&mut a, Pop::Updates, None, "updates, none");
    a.st.topics.insert("updates", json!({"count": 0, "checking": false, "failed": [{"from": "aur", "why": "timed out"}], "list": []}));
    open(&mut a, Pop::Updates, None, "updates, it failed");
    a.st.topics.insert("claude", json!(null));
    open(&mut a, Pop::Claude, None, "claude, none");
}

/// The bar of the monitor and its menu, as they are on the screen: two surfaces.
fn scene(app: &ShellApp, window: &'static str, menu: bool) -> [Option<Element<Msg>>; 2] {
    tween::at_rest(|| {
        let bar = match window {
            BAR | LIVE => App::view(app, window, SCREEN),
            _ => App::view(app, window, SCREEN).halign(if window == "bar_left" { Align::Start } else { Align::End }).with(|s| s.width = Some(left_dock())),
        };
        [Some(ui::overlay(vec![bar])), menu.then(|| App::view(app, POP, SCREEN))]
    })
}
/// Both of them, one on the other: what is in them, and where.
fn both(app: &ShellApp, window: &'static str, menu: bool) -> Element<Msg> {
    ui::overlay(scene(app, window, menu).into_iter().flatten().collect())
}

fn is_glyph(text: &str) -> bool {
    text.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c as u32 >= 0xf_0000)
}

/// Where the panes of a scene are, in px, and the edge each one hangs from (its square side).
fn panes(e: &Element<Msg>, scale: Scale) -> Vec<([f32; 4], [bool; 4])> {
    fn walk(e: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, [bool; 4])>) {
        if e.style.made == Made::Glass && e.visible {
            let r = e.style.radius;
            // Top, right, bottom, left: whether it is free there.
            let square = |a: f32, b: f32| e.style.joint > 0.0 && a == 0.0 && b == 0.0;
            out.push((path.clone(), [!square(r.tl, r.tr), !square(r.tr, r.br), !square(r.bl, r.br), !square(r.tl, r.bl)]));
        }
        let mut go = |i: usize, c: &Element<Msg>| {
            path.push(i as u32);
            walk(c, path, out);
            path.pop();
        };
        match &e.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().enumerate().for_each(|(i, c)| go(i, c)),
            Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().enumerate().for_each(|(i, c)| {
                if let Some(c) = c {
                    go(i, c);
                }
            }),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(e, &mut Vec::new(), &mut found);
    let paths: Vec<&[u32]> = found.iter().map(|f| f.0.as_slice()).collect();
    let f = scale.factor();
    let boxes = ui::boxes(e, SCREEN.width as f32, SCREEN.height as f32, &paths);
    boxes.into_iter().zip(&found).map(|((x, y, w, h), (_, free))| ([x * f, y * f, (x + w) * f, (y + h) * f], *free)).collect()
}

/// What was found of one surface over one body.
#[derive(Default)]
struct Look {
    /// The hardest text to read and the hardest glyph: what it says, and how it reads.
    text: Option<(f64, String)>,
    glyph: Option<(f64, String)>,
    /// How far from a free edge the nearest of what is read is, logical px.
    rim: Option<(f32, String)>,
}

/// `with` draws the scene; `picture` is it, with what is under it as it is seen.
fn look(app: &ShellApp, window: &'static str, menu: bool, behind: &Arc<Behind>) -> (tiny_skia::Pixmap, Look, Vec<([f32; 4], [bool; 4])>) {
    let scale = Scale::output(FACTOR);
    let (w, h) = (SCREEN.width as f32, SCREEN.height as f32);
    let (marks, panes) = viewing(scale, || {
        let mut e = both(app, window, menu);
        let panes = panes(&e, scale);
        scale.element(&mut e);
        (ui::marks(&e, scale.px(w), scale.px(h)), panes)
    });
    let paint = |silent: bool| {
        let [bar, menu] = viewing(scale, || scene(app, window, menu));
        let mut all = tiny_skia::Pixmap::new(PX.0 as u32, PX.1 as u32).unwrap();
        ui::over_glass(Some((behind.clone(), scale.factor())));
        // The bar has no rim where the menu hangs from it.
        let hung = viewing(scale, || menu.as_ref().map(|m| ui::hung(m, w, h)).unwrap_or_default());
        for (e, beside) in [(bar, Some(hung)), (menu, None)] {
            let Some(e) = e else { continue };
            let is_bar = beside.is_some() && window != LIVE;
            ui::beside(beside.unwrap_or_default());
            let mut pm = {
                let paint = || ui::render_pixmap_scaled(e, SCREEN.width, SCREEN.height, scale).unwrap();
                if silent { ui::paint::without_ink(paint) } else { paint() }
            };
            if is_bar {
                let pos = if window == BAR { BarPos::Top } else if window == "bar_left" { BarPos::Left } else { BarPos::Right };
                super::seam_tests::of_its_window(&mut pm, pos, scale);
            }
            all.draw_pixmap(0, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        ui::beside(Vec::new());
        ui::over_glass(None);
        all
    };
    let (seen, bare) = (paint(false), paint(true));
    let at = |pm: &tiny_skia::Pixmap, x: u32, y: u32| pm.pixel(x, y).map(|p| Color::rgb(p.red(), p.green(), p.blue())).unwrap();
    let mut out = Look::default();
    // What is written eight times around itself is its edge, and what is under it says nothing.
    let said: Vec<_> = marks.into_iter().filter(|m| !m.0.trim().is_empty()).collect();
    let edge = |i: usize| said.get(i + 1).is_some_and(|n| n.0 == said[i].0 && (n.1 .0 - said[i].1 .0).abs() < 8.0 && (n.1 .1 - said[i].1 .1).abs() < 8.0);
    // (What is half gone is off, or on its way.)
    let last: Vec<_> = (0..said.len()).filter(|i| !edge(*i) && !(*i > 0 && edge(*i - 1)) && said[*i].2 > 0.99).map(|i| said[i].clone()).collect();
    for (text, r, _) in last {
        let px = |v: f32| v.max(0.0) as u32;
        let under: Vec<_> = (px(r.1)..px(r.1 + r.3).min(seen.height()))
            .flat_map(|y| (px(r.0)..px(r.0 + r.2).min(seen.width())).map(move |x| (x, y)))
            .map(|(x, y)| ((x, y), at(&seen, x, y), at(&bare, x, y)))
            .filter(|(_, a, b)| a != b)
            .collect();
        // The ink is the pixel that is most of it.
        let far = |a: &Color, b: &Color| [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>();
        let Some(ink) = under.iter().max_by_key(|(_, a, b)| far(a, b)).map(|u| u.1) else { continue };
        // Where it is most of the pixel: under something else, or at its edge, it is not what is read.
        let is = |a: &Color, b: &Color| far(a, b) * 20 > far(&ink, b) * 17;
        let mut all: Vec<f64> = under.iter().filter(|(_, a, b)| is(a, b)).map(|(_, _, b)| theme::contrast(ink, *b)).collect();
        all.sort_by(f64::total_cmp);
        // Some glyphs have a dot on a corner, and around the dot it is neither one nor the other.
        let Some(worst) = all.get(if is_glyph(&text) { all.len() / 12 } else { 0 }).copied() else { continue };
        let place = if is_glyph(&text) { &mut out.glyph } else { &mut out.text };
        if place.as_ref().is_none_or(|p| worst < p.0) {
            *place = Some((worst, format!("«{text}» #{:02x}{:02x}{:02x} at {:.0},{:.0}", ink.r, ink.g, ink.b, r.0, r.1)));
        }
        for (x, y) in under.iter().filter(|(_, a, b)| far(a, b) > 60).map(|u| u.0) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            // The pane it is on: the smallest that has it.
            let on = panes.iter().filter(|(b, _)| x >= b[0] && x < b[2] && y >= b[1] && y < b[3]);
            let Some((b, free)) = on.min_by(|a, b| ((a.0[2] - a.0[0]) * (a.0[3] - a.0[1])).total_cmp(&((b.0[2] - b.0[0]) * (b.0[3] - b.0[1])))) else { continue };
            let off = [y - b[1], b[2] - x, b[3] - y, x - b[0]];
            let near = off.iter().zip(free).filter(|(_, free)| **free).map(|(d, _)| d / FACTOR).fold(f32::MAX, f32::min);
            if out.rim.as_ref().is_none_or(|r| near < r.0) {
                out.rim = Some((near, format!("«{text}»")));
            }
        }
    }
    (seen, out, panes)
}

fn themed<T>(t: Theme, with: impl FnOnce() -> T) -> T {
    theme::scoped(Some((t, ColorStyle::Nosbar)));
    theme::scoped_palette(Some(Palette::Glass));
    theme::set_notch_accent(theme::notch_palette("blue").unwrap());
    let out = with();
    theme::scoped_palette(None);
    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
    out
}

/// What is hardest to read over, all over the screen: a white wall in the dark, a black one
/// in light.
fn worst() -> Arc<Behind> {
    let px = if theme::is_light() { 0xff00_0000 } else { 0xffff_ffff };
    Arc::new(Behind::flat(px, PX, (0, 0), &Recipe::now().unwrap(), None))
}

/// All that the bar and the menus say reads 4.5 to 1 on the pixels under it, with the worst
/// body there can be behind, its glyphs 3, and none of it is in the light of a rim.
#[test]
fn contrast_on_glass_of_the_bar() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    let bodies = [Theme::Dark, Theme::Light].map(|t| (t, themed(t, worst)));
    let (mut wrong, mut seen) = (Vec::new(), 0);
    all(|name, app, window, menu| {
        for (t, body) in &bodies {
            let (_, l, _) = themed(*t, || look(app, window, menu, body));
            seen += 1;
            for (what, least) in [(l.text, 4.45), (l.glyph, 3.0)] {
                wrong.extend(what.filter(|w| w.0 < least).map(|w| format!("{t:?} {window} {name}: {:.2} {}", w.0, w.1)));
            }
            // A bar on a side is as wide as its pieces: 9 there, where the rim is a tenth of what it is.
            let least = if window == BAR || window == LIVE { 11.0 } else { 9.0 };
            wrong.extend(l.rim.filter(|r| r.0 < least - 0.1).map(|r| format!("{t:?} {window} {name}: {:.1} from the edge {}", r.0, r.1)));
        }
    });
    theme::scoped(None);
    assert!(seen > 200, "{seen}");
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// A page on white and a terminal, with a bit of the wallpaper around, as windows behind a menu.
fn windows(paper: &[u32], page: bool) -> Vec<u32> {
    let mut px = paper.to_vec();
    let (back, ink) = if page { (0xffff_ffff, 0xff20_2020) } else { (0xff1e_1413, 0xffc8_d0d8u32) };
    let ink2 = if page { 0xffd0_6a1a } else { 0xff78_c850u32 };
    for y in 70..1540 {
        for x in 24..2536 {
            let (line, col) = ((y - 70) / 26, (x - 24) / 11);
            let word = (line * 7 + col / 9 * 13) % 11;
            let on = (y - 70) % 26 > 8 && (y - 70) % 26 < 20 && col % 9 < 7 && word < 8 && (x - 24) % 11 < 7 && ((x * 7 + y * 3) % 5 < 3);
            px[y * PX.0 + x] = if !on { back } else if word == 3 { ink2 } else { ink };
        }
    }
    px
}

/// Each of them over the wallpapers and over windows, dark above and light below, and a table.
#[test]
#[ignore = "writes target/visual/barra"]
fn bar_glass_shots() {
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/barra"), Into::into);
    std::fs::create_dir_all(&out).unwrap();
    let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    let only = std::env::var("NOSBAR_ONLY").unwrap_or_default();
    ui::transition::set_motion(ui::transition::Motion::Off);
    let names = ["sierra", "nieve", "ciudad", "gris"];
    let pixels = |name: &str| -> Vec<u32> {
        let p = image::open(papers.join(format!("{name}.png"))).unwrap().to_rgba8();
        assert_eq!((p.width() as usize, p.height() as usize), PX);
        p.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect()
    };
    let mut all_px: Vec<(&str, Vec<u32>)> = names.iter().map(|n| (*n, pixels(n))).collect();
    let (page, term) = (windows(&all_px[0].1, true), windows(&all_px[0].1, false));
    all_px.extend([("page", page), ("terminal", term)]);
    let room = crate::ui::glass::ambient(&all_px[0].1);
    let mut bodies = Vec::new();
    for t in [Theme::Dark, Theme::Light] {
        for (name, px) in &all_px {
            let own = matches!(*name, "page" | "terminal").then_some(room);
            bodies.push((t, *name, px, themed(t, || Arc::new(Behind::of(px, PX, (0, 0), FACTOR, &Recipe::now().unwrap(), own)))));
        }
    }
    let mut table: BTreeMap<String, String> = BTreeMap::new();
    // `NOSBAR_PART=1/4`: some of them, for several at once.
    let part = std::env::var("NOSBAR_PART").unwrap_or("0/1".into());
    let parts = part.split_once('/').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap();
    let mut turn = 0;
    all(|name, app, window, menu| {
        let file = format!("{window}-{}", name.replace([' ', ',', '/', '?'], "-"));
        turn += 1;
        if !file.contains(&only) || turn % parts.1 != parts.0 {
            return;
        }
        let bar = matches!(window, BAR);
        // The bars are never over a window.
        let rows: Vec<_> = bodies.iter().filter(|b| menu || !matches!(b.1, "page" | "terminal")).collect();
        let mut cuts: Vec<(Theme, tiny_skia::Pixmap)> = Vec::new();
        let mut worst: BTreeMap<&str, (f64, String)> = BTreeMap::new();
        let mut rim: Option<(f32, String)> = None;
        for (t, on, px, behind) in &rows {
            let (seen, l, panes) = themed(*t, || look(app, window, menu, behind));
            for (what, k) in [(l.text, if *t == Theme::Dark { "dark" } else { "light" }), (l.glyph, if *t == Theme::Dark { "dark glyph" } else { "light glyph" })] {
                if let Some((c, said)) = what {
                    if worst.get(k).is_none_or(|w| c < w.0) {
                        worst.insert(k, (c, format!("{said} on {on}")));
                    }
                }
            }
            if let Some(r) = l.rim.filter(|r| rim.as_ref().is_none_or(|w| r.0 < w.0)) {
                rim = Some(r);
            }
            // What is around the menu, or all of the bar.
            let (x0, y0, x1, y1) = if menu {
                let b = panes.last().map_or([0.0; 4], |p| p.0);
                let m = 56.0;
                if bar { ((b[0] - m).max(0.0), 0.0, (b[2] + m).min(2560.0), (b[3] + m).min(1600.0)) } else { (0.0, (b[1] - m).max(0.0), b[2] + m, (b[3] + m).min(1600.0)) }
            } else if bar || window == LIVE {
                (0.0, 0.0, 2560.0, 72.0)
            } else if window == "bar_left" {
                (0.0, 0.0, 84.0, 1600.0)
            } else {
                (2476.0, 0.0, 2560.0, 1600.0)
            };
            let (x0, y0, w, h) = (x0 as i32, y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32);
            let mut cut = tiny_skia::Pixmap::new(w, h).unwrap();
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = px[(y + y0 as usize) * PX.0 + x + x0 as usize].to_le_bytes();
                    cut.data_mut()[(y * w as usize + x) * 4..][..4].copy_from_slice(&p);
                }
            }
            cut.draw_pixmap(-x0, -y0, seen.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            cuts.push((*t, cut));
        }
        // Dark in a row, light in another; the bar on top, one under another.
        let flat = bar && !menu || window == LIVE;
        let (w, h) = (cuts[0].1.width() + 8, cuts[0].1.height() + 8);
        let half = cuts.len() as u32 / 2;
        let (cols, lines) = if flat { (1, cuts.len() as u32) } else { (half, 2) };
        let mut sheet = tiny_skia::Pixmap::new(w * cols, h * lines).unwrap();
        for (i, (_, cut)) in cuts.iter().enumerate() {
            let (c, r) = if flat { (0, i as u32) } else { (i as u32 % half, i as u32 / half) };
            sheet.draw_pixmap((c * w) as i32, (r * h) as i32, cut.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        sheet.save_png(out.join(format!("{file}.png"))).unwrap();
        let own = || scene(app, window, menu).into_iter().flatten().last().unwrap();
        let least = themed(Theme::Dark, || clicks::sizes(own, (2048.0, 1280.0), FACTOR));
        let least = least.into_iter().min_by(|a, b| a.1.min(a.2).total_cmp(&b.1.min(b.2)));
        let say = |k: &str| worst.get(k).map_or("-".into(), |(c, s)| format!("{c:.2} {s}"));
        let least = least.map_or("-".into(), |(n, w, h)| format!("{w:.0}x{h:.0} {n}"));
        let rim = rim.map_or("-".into(), |(d, s)| format!("{d:.1} {s}"));
        table.insert(file, format!("{} | {} | {} | {} | {rim} | {least}", say("dark"), say("light"), say("dark glyph"), say("light glyph")));
    });
    theme::scoped(None);
    cfg::install(cfg::Settings::builtin());
    let text: String = table.iter().map(|(k, v)| format!("{k} | {v}\n")).collect();
    std::fs::write(out.join(format!("tabla-{}.txt", parts.0)), text).unwrap();
}
