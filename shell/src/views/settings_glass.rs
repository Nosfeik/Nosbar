//! Ajustes, the first run and the capture bar on glass: every page of them, over
//! what is behind it, is read (the ink of each letter against the real pixels under
//! it), keeps off the rim, and what is pressed is big enough.

use super::settings::{self, SECTIONS, SECTION_KEY, WINDOW};
use super::{settings_p2, Msg, ShellApp};
use crate::settings::{self as cfg, Settings};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::glass::{Behind, Recipe};
use crate::ui::scale::{viewing, Scale};
use crate::ui::{self, tween, App, Color, Element, Screen};
use std::sync::Arc;

/// A 2560x1600 panel at 1.25.
const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const PX: (usize, usize) = (2560, 1600);
const SCALE: f32 = 1.25;

/// What is behind, whole, in pixels.
pub struct Paper {
    pub name: &'static str,
    px: Vec<u32>,
    /// Windows, in the light of a wallpaper that is not seen.
    room: Option<[f32; 3]>,
}

fn paint(name: &'static str, f: impl Fn(f32, f32) -> [f32; 3]) -> Paper {
    let (w, h) = PX;
    let one = |i: usize| {
        let [r, g, b] = f((i % w) as f32 / w as f32, (i / w) as f32 / h as f32).map(|v| v.clamp(0.0, 255.0) as u32);
        r | g << 8 | b << 16 | 0xff00_0000
    };
    Paper { name, px: (0..w * h).map(one).collect(), room: (name == "ventanas").then_some([0.9, 0.5, 0.35]) }
}

/// A calm sky, a bright field of snow, a city at night; and a white page beside a
/// black terminal, both with their lines of text.
pub fn papers() -> Vec<Paper> {
    let noise = |x: f32, y: f32| ((x * 91.7 + (y * 57.3).sin() * 3.0).sin() * (y * 83.1 + x * 11.0).cos()).abs();
    let lines = |x: f32, y: f32| (y * 90.0).fract() < 0.45 && ((x * 260.0).floor() * 12.9898 + (y * 90.0).floor() * 78.233).sin() > -0.3;
    vec![
        paint("sierra", |_, y| [250.0 - 160.0 * y, 150.0 - 90.0 * y, 90.0 + 40.0 * y]),
        paint("nieve", move |x, y| if y < 0.4 { [150.0, 190.0, 240.0] } else { [255.0 - 30.0 * noise(x, y); 3] }),
        paint("ciudad", move |x, y| if noise(x, y) > 0.86 { [255.0, 190.0, 90.0] } else { [12.0, 14.0, 34.0 + 30.0 * y] }),
        paint("ventanas", move |x, y| match (x < 0.52, lines(x, y)) {
            (true, false) => [255.0; 3],
            (true, true) => [30.0; 3],
            (false, false) => [6.0; 3],
            (false, true) => [220.0; 3],
        }),
    ]
}

impl Paper {
    /// One of the test wallpapers, in a file.
    fn read(dir: &str, name: &'static str) -> Paper {
        let paper = image::open(std::path::Path::new(dir).join(format!("{name}.png"))).unwrap().to_rgba8();
        assert_eq!((paper.width() as usize, paper.height() as usize), PX, "{name}");
        Paper { name, px: paper.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect(), room: None }
    }
    /// As it is behind what is read for minutes.
    pub fn behind(&self) -> Arc<Behind> {
        Arc::new(Behind::of(&self.px, PX, (0, 0), SCALE, &frost(Recipe::now().expect("glass")), self.room))
    }
}

/// The frost of Ajustes and of the first run.
fn frost(r: Recipe) -> Recipe {
    Recipe { frost: (r.frost * 2.0).min(40.0), ..r }
}

/// `f` in the theme of glass, dark and light.
pub fn worn(f: impl Fn(Theme)) {
    worn_of(theme::Palette::Glass, f)
}
/// The same in another glass.
fn worn_of(palette: theme::Palette, f: impl Fn(Theme)) {
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped_palette(Some(palette));
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        f(t);
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// A desktop with every page: the windows' and the dock's are of some.
fn whole_desktop() {
    crate::services::dock::PRETEND.set(true);
    crate::services::hypr::pretend(&["aspecto", "captura.abrir", "reglas.poner"]);
}

/// `f` with everything this thread paints on glass, in the dark.
pub fn over_snow(f: impl Fn()) {
    over_paper("nieve", f)
}
/// The same, over that one.
pub fn over_paper(name: &str, f: impl Fn()) {
    theme::scoped_palette(Some(theme::Palette::Glass));
    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
    let snow = papers().into_iter().find(|p| p.name == name).unwrap().behind();
    ui::over_glass(Some((snow, SCALE)));
    f();
    ui::over_glass(None);
    theme::scoped(None);
    theme::scoped_palette(None);
}

pub fn app(words: &str, t: Theme) -> ShellApp {
    whole_desktop();
    let mut s = Settings::builtin();
    // The first one floats too, so that it has its size.
    let rules: Vec<String> = (0..12).map(|i| format!("org.example.App{i}.desktop|App {i}|app{i}={}{}", i % 9 + 1, if i == 0 { " float large" } else { "" })).collect();
    let all = [("notch.enabled", "on"), ("bar.position", "top"), ("general.language", "en"), ("notch.palette", "glass"), ("bar.theme", t.as_str()), ("windows.rules", &rules.join(", "))];
    for (key, value) in all {
        s.set_cli(key, value).unwrap();
    }
    cfg::install(s);
    let mut app = ShellApp::new();
    app.st.screen = SCREEN;
    settings_p2::shots::sample(&mut app.st);
    app.st.open.insert(WINDOW);
    tween::forget(WINDOW);
    settings::reset_ui();
    settings::set_query(words.into());
    app
}

fn icon(text: &str) -> bool {
    text.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c as u32 >= 0xf_0000)
}

/// What there is to read in a view, over a paper: the worst contrast of a text and of an
/// icon, and the ones that don't read.
#[derive(Default)]
pub struct Read {
    pub text: f64,
    pub icon: f64,
    pub worst: String,
    pub wrong: Vec<String>,
}

pub fn read(view: &dyn Fn() -> Element<Msg>, behind: &Arc<Behind>) -> Read {
    let scale = Scale::output(SCALE);
    let texts = viewing(scale, || {
        let mut e = view();
        // What is under a question is darkened on purpose.
        let asks = ui::locate(&e, SCREEN.width as f32, SCREEN.height as f32, "settings_modal_card").map(|r| [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| v * SCALE));
        let on = |r: &(f32, f32, f32, f32)| asks.is_none_or(|a| r.0 >= a[0] && r.1 >= a[1] && r.0 + r.2 <= a[2] && r.1 + r.3 <= a[3]);
        // A question is a pane that shows the page it is on: what is written there is under it, as a
        // blur, and not to be read.
        if asks.is_some() {
            only(&mut e, "settings_modal_card");
        }
        scale.element(&mut e);
        // What is off is faint on purpose, and of what the list cuts there is not a letter.
        ui::marks(&e, PX.0 as f32, PX.1 as f32).into_iter().filter(|(text, r, seen)| !text.is_empty() && *seen > 0.99 && r.3 > 14.0 && on(r)).map(|(text, r, _)| (text, r)).collect::<Vec<_>>()
    });
    ui::over_glass(Some((behind.clone(), SCALE)));
    let shot = |e: Element<Msg>| ui::render_pixmap_scaled(e, SCREEN.width, SCREEN.height, scale).unwrap();
    let (seen, bare) = (shot(viewing(scale, view)), ui::paint::without_ink(|| shot(viewing(scale, view))));
    ui::over_glass(None);
    let at = |pm: &tiny_skia::Pixmap, x: u32, y: u32| pm.pixel(x, y).filter(|p| p.alpha() == 255).map(|p| Color::rgb(p.red(), p.green(), p.blue()));
    let mut out = Read { text: 21.0, icon: 21.0, ..Read::default() };
    for (text, r) in texts {
        let px = |v: f32| v.max(0.0) as u32;
        let under: Vec<_> = (px(r.1)..px(r.1 + r.3).min(seen.height()))
            .flat_map(|y| (px(r.0)..px(r.0 + r.2).min(seen.width())).map(move |x| (x, y)))
            .filter_map(|(x, y)| Some((at(&seen, x, y)?, at(&bare, x, y)?)))
            .filter(|(a, b)| a != b)
            .collect();
        let Some(ink) = under.iter().map(|(a, b)| (*a, theme::contrast(*a, *b))).max_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        let worst = under.iter().map(|(_, b)| theme::contrast(ink.0, *b)).fold(f64::MAX, f64::min);
        let (least, limit) = if icon(&text) { (&mut out.icon, 3.0) } else { (&mut out.text, 4.45) };
        if worst < *least {
            *least = worst;
            if limit > 4.0 {
                out.worst = text.clone();
            }
        }
        if worst < limit {
            out.wrong.push(format!("«{text}» {:?} at {:.0},{:.0}: {worst:.2}", ink.0, r.0, r.1));
        }
    }
    out
}

/// Of all of it, only what is in the one of that key is there to be read.
fn only(e: &mut Element<Msg>, key: &str) -> bool {
    if e.key.as_deref() == Some(key) {
        return true;
    }
    let (ui::Kind::Box { children, .. } | ui::Kind::Overlay { children }) = &mut e.kind else { return false };
    let has: Vec<bool> = children.iter_mut().map(|c| only(c, key)).collect();
    if !has.contains(&true) {
        return false;
    }
    children.iter_mut().zip(has).filter(|(_, has)| !has).for_each(|(c, _)| c.style.opacity = 0.0);
    true
}

fn page(id: &str) -> usize {
    SECTIONS.iter().position(|s| s.id == id).unwrap()
}

fn goes_to(app: &mut ShellApp, section: usize, off: i64) {
    app.st.ui.insert(SECTION_KEY, section as i64);
    settings::scroll_to(&mut app.st, section, off);
}

/// What Ajustes asks over itself.
fn questions() -> [(&'static str, &'static str, serde_json::Value); 3] {
    [
        ("outputs", "pending", serde_json::json!({"seconds": 7})),
        ("wifi", "need_password", serde_json::json!("Vecino 5G")),
        ("bluetooth", "request", serde_json::json!({"id": 3, "kind": "confirm", "address": "AA:01", "name": "Phone 5 Pro Max", "code": "042917", "entered": 0, "service": null})),
    ]
}

/// Every page of Ajustes and a search with results and without, whatever there is behind.
#[test]
fn contrast_on_glass_in_every_page() {
    every_page(theme::Palette::Glass, 8);
}
/// The same on a glass of a person's at the clear end of its slider: the start of each page.
#[test]
fn contrast_on_glass_in_every_page_at_its_clear_end() {
    let (_here, lens) = theme::store::tests::lens("settings-lens");
    every_page(lens, 2);
}
/// `most`: how many windows of each list.
fn every_page(palette: theme::Palette, most: i64) {
    let mut wrong = Vec::new();
    let papers = papers();
    let table = std::cell::RefCell::new(&mut wrong);
    worn_of(palette, |t| {
        let behind: Vec<_> = papers.iter().map(|p| (p.name, p.behind())).collect();
        let one = |what: String, app: &ShellApp| {
            let mut line = format!("{what:>24} {:>5}", t.as_str());
            for (name, b) in &behind {
                let r = read(&|| settings::view_on(&app.st, SCREEN), b);
                line += &format!("  {name} {:.2} {:.2}", r.text, r.icon);
                table.borrow_mut().extend(r.wrong.into_iter().map(|w| format!("{what} {t:?} {name}: {w}")));
            }
            println!("{line}");
        };
        let mut a = app("", t);
        for (i, s) in SECTIONS.iter().enumerate() {
            // To its end, a window of the list each time.
            let mut last = Vec::new();
            for at in 0..most {
                goes_to(&mut a, i, at * 600);
                let here = ui::texts(&settings::view_on(&a.st, SCREEN), SCREEN.width as f32, SCREEN.height as f32);
                if here == last {
                    break;
                }
                last = here;
                one(if at == 0 { s.id.into() } else { format!("{} {at}", s.id) }, &a);
            }
        }
        for key in RULES {
            unfold(&mut a, key);
            one(key[15..].into(), &a);
        }
        super::settings_rules::reset_ui();
        for (topic, key, value) in questions() {
            let mut a = app("", t);
            a.st.topics.get_mut(topic).unwrap()[key] = value;
            one(format!("question {topic}"), &a);
        }
        for words in ["a", "zzzz"] {
            one(format!("search {words}"), &app(words, t));
        }
        others(t, &mut |name, view| {
            let mut line = format!("{name:>24} {:>5}", t.as_str());
            for (paper, b) in &behind {
                let r = read(view, b);
                line += &format!("  {paper} {:.2} {:.2}", r.text, r.icon);
                table.borrow_mut().extend(r.wrong.into_iter().map(|w| format!("{name} {t:?} {paper}: {w}")));
            }
            println!("{line}");
        });
    });
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// The same as in the pages of the notch (`no_blot_in_any_page`), in Ajustes to the end of each of
/// its pages, the first run and the capture.
#[test]
fn no_blot_in_ajustes() {
    let (mut wrong, mut was, mut n) = (Vec::new(), Vec::new(), 0);
    let table = std::cell::RefCell::new((&mut wrong, &mut was, &mut n));
    worn(|t| {
        let c = if t == Theme::Dark { 255.0 } else { 0.0 };
        let behind = paint("flat", move |_, _| [c; 3]).behind();
        let look = |what: &str, view: &dyn Fn() -> Element<Msg>| {
            let scale = Scale::output(SCALE);
            let texts = viewing(scale, || {
                let mut e = view();
                scale.element(&mut e);
                ui::marks(&e, PX.0 as f32, PX.1 as f32).into_iter().filter(|(text, r, seen)| !text.is_empty() && *seen > 0.99 && r.3 > 14.0).map(|(text, r, _)| (text, r)).collect::<Vec<_>>()
            });
            let shot = || {
                ui::over_glass(Some((behind.clone(), SCALE)));
                let pm = ui::paint::without_ink(|| ui::render_pixmap_scaled(viewing(scale, view), SCREEN.width, SCREEN.height, scale).unwrap());
                ui::over_glass(None);
                pm
            };
            let blots = || {
                let (with, none) = (shot(), ui::glass::without_shades(shot));
                let mut out = Vec::new();
                for (text, r) in &texts {
                    let px = |v: f32| v.max(0.0) as u32;
                    let all = (px(r.1)..px(r.1 + r.3).min(with.height())).flat_map(|y| (px(r.0)..px(r.0 + r.2).min(with.width())).map(move |x| (x, y)));
                    let blot = all.filter_map(|(x, y)| Some(with.pixel(x, y)?.green().abs_diff(none.pixel(x, y)?.green()))).max().unwrap_or(0);
                    if blot > 3 {
                        out.push(format!("{what} {t:?}: «{text}» at {:.0},{:.0}: {blot}", r.0 / SCALE, r.1 / SCALE));
                    }
                }
                out
            };
            let mut all = table.borrow_mut();
            *all.2 += texts.len();
            all.0.extend(blots());
            all.1.extend(ui::paint::as_it_says(blots));
        };
        let mut a = app("", t);
        for (i, s) in SECTIONS.iter().enumerate() {
            let mut last = Vec::new();
            for at in 0..8 {
                goes_to(&mut a, i, at * 600);
                let here = ui::texts(&settings::view_on(&a.st, SCREEN), SCREEN.width as f32, SCREEN.height as f32);
                if here == last {
                    break;
                }
                last = here;
                look(s.id, &|| settings::view_on(&a.st, SCREEN));
            }
        }
        others(t, &mut |name, view| look(name, view));
    });
    wrong.dedup();
    was.dedup();
    if std::env::var_os("NOSBAR_READS").is_some() {
        println!("{n} seen; {} had a blot, {} have:\n{}\n-- now:\n{}", was.len(), wrong.len(), was.join("\n"), wrong.join("\n"));
    }
    assert!(wrong.is_empty(), "{} of {n}:\n{}", wrong.len(), wrong.join("\n"));
}

/// What there is to press in the rules of Windows: one is unfolded at a time, and the list
/// of the apps is the last, over all of them.
const RULES: [&str; 4] = ["settings_rules_space_", "settings_rules_size_", "settings_rules_float_", "settings_rules_add"];

/// Presses that one of the rules, wherever it is down the page: only what is in view is there.
fn unfold(a: &mut ShellApp, key: &str) {
    let found = (0..40).find_map(|at| {
        goes_to(a, page("windows"), at * 120);
        press(&settings::view_on(&a.st, SCREEN), key)
    });
    App::update(a, found.unwrap_or_else(|| panic!("nothing to press: {key}")));
}

/// The message of what is pressed there.
fn press(el: &Element<Msg>, key: &str) -> Option<Msg> {
    fn first(el: &Element<Msg>) -> Option<Msg> {
        el.on_click.clone().or_else(|| (0..ui::child_count(el)).find_map(|i| first(ui::child_at(el, i)?)))
    }
    if el.key.as_deref().is_some_and(|k| k == key || key.ends_with('_') && k.starts_with(key)) {
        return first(el);
    }
    (0..ui::child_count(el)).find_map(|i| press(ui::child_at(el, i)?, key))
}

/// The first run at each of its steps, and the capture bar with its lists: their names, and
/// the app that shows them.
fn others(t: Theme, f: &mut dyn FnMut(&str, &dyn Fn() -> Element<Msg>)) {
    let mut a = app("", t);
    a.st.open.remove(WINDOW);
    let _ = App::on_command(&mut a, &["open".into(), "welcome".into()]);
    for step in 0..6 {
        let view = || App::view(&a, "welcome", SCREEN);
        f(&format!("welcome-{step}"), &view);
        let Some(next) = press(&view(), "welcome-next") else { break };
        App::update(&mut a, next);
        if !a.st.open.contains("welcome") {
            break;
        }
    }
    let mut a = app("", t);
    a.st.open.remove(WINDOW);
    a.st.open.insert(super::snip::WINDOW);
    let more = serde_json::json!({"name": "i2", "description": "WH-1000XM4", "volume": 33, "muted": false, "bluetooth": true});
    a.st.topics.get_mut("audio_devices").unwrap()["sources"].as_array_mut().unwrap().push(more);
    for (name, keys) in [("capture-photo", &[][..]), ("capture-video", &["snip_video", "snip_project"][..]), ("capture-list", &["snip_mics"][..])] {
        for key in keys {
            let m = press(&App::view(&a, super::snip::WINDOW, SCREEN), key);
            m.map(|m| App::update(&mut a, m));
        }
        f(name, &|| App::view(&a, super::snip::WINDOW, SCREEN));
    }
}

/// The smallest of what is pressed in each page, and that nothing is written in the rim.
#[test]
fn what_is_pressed_and_the_rim() {
    let scale = Scale::output(SCALE);
    let mut wrong = Vec::new();
    let table = std::cell::RefCell::new(&mut wrong);
    worn(|t| {
        let mut a = app("", t);
        for (i, s) in SECTIONS.iter().enumerate() {
            for off in [0, 100_000] {
                goes_to(&mut a, i, off);
                let el = viewing(scale, || settings::view_on(&a.st, SCREEN));
                let (x, y, w, h) = ui::locate(&el, SCREEN.width as f32, SCREEN.height as f32, "settings_panel").unwrap();
                let inside = |r: &(f32, f32, f32, f32)| r.0 >= x + 11.0 && r.1 >= y + 11.0 && r.0 + r.2 <= x + w - 11.0 && r.1 + r.3 <= y + h - 11.0;
                for (text, r) in ui::texts(&el, SCREEN.width as f32, SCREEN.height as f32) {
                    if !inside(&r) && r.2 > 0.0 && r.3 > 0.0 {
                        table.borrow_mut().push(format!("{} {t:?}: «{text}» at {r:?} of {:?}", s.id, (x, y, w, h)));
                    }
                }
                let mut paths = Vec::new();
                clicked(&el, &mut Vec::new(), &mut paths);
                let refs: Vec<&[u32]> = paths.iter().map(|p| &p.0[..]).collect();
                let boxes = ui::boxes(&el, SCREEN.width as f32, SCREEN.height as f32, &refs);
                let least = boxes.iter().zip(&paths).filter(|(r, _)| r.2 > 0.0 && r.3 > 0.0).min_by(|a, b| a.0.2.min(a.0.3).total_cmp(&b.0.2.min(b.0.3)));
                if let Some((r, p)) = least.filter(|_| t == Theme::Dark && off == 0) {
                    println!("{:>14}: {:.0}x{:.0} {}", s.id, r.2, r.3, p.1);
                }
            }
        }
    });
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// Where what can be clicked is, and its key.
fn clicked(el: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, String)>) {
    if el.on_click.is_some() && el.visible {
        out.push((path.clone(), el.key.as_deref().unwrap_or("").to_owned()));
    }
    for i in 0..ui::child_count(el) {
        if let Some(c) = ui::child_at(el, i) {
            path.push(i as u32);
            clicked(c, path, out);
            path.pop();
        }
    }
}

/// The pictures to look at, in `NOSBAR_SHOTS`, over the wallpapers of `NOSBAR_PAPERS`:
/// `NOSBAR_PAGES` says which ones.
#[test]
#[ignore = "writes pictures"]
fn settings_glass_shots() {
    let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let out = std::path::PathBuf::from(var("NOSBAR_SHOTS", "target/visual/settings-glass"));
    std::fs::create_dir_all(&out).unwrap();
    let dir = var("NOSBAR_PAPERS", "");
    let mut all: Vec<Paper> = if dir.is_empty() { papers() } else { ["sierra", "nieve", "ciudad"].map(|n| Paper::read(&dir, n)).into() };
    all.extend(papers().pop().filter(|_| !dir.is_empty()));
    let which = var("NOSBAR_PAPER", "");
    all.retain(|p| which.is_empty() || which.split(',').any(|w| w == p.name));
    let pages = var("NOSBAR_PAGES", "");
    let wanted = |id: &str| pages.is_empty() || pages.split(',').any(|p| p == id);
    let off: i64 = var("NOSBAR_AT", "0").parse().unwrap();
    worn(|t| {
        let behind: Vec<_> = all.iter().map(|p| (p, p.behind())).collect();
        let shot = |name: &str, view: &dyn Fn() -> Element<Msg>| {
            for (p, b) in &behind {
                over(p, b, view).save_png(out.join(format!("{name}-{}-{}.png", t.as_str(), p.name))).unwrap();
            }
        };
        let mut a = app("", t);
        for (i, s) in SECTIONS.iter().enumerate().filter(|(_, s)| wanted(s.id)) {
            goes_to(&mut a, i, off);
            shot(s.id, &|| settings::view_on(&a.st, SCREEN));
        }
        for key in RULES.into_iter().filter(|_| wanted("rules")) {
            unfold(&mut a, key);
            shot(key[9..].trim_end_matches('_'), &|| settings::view_on(&a.st, SCREEN));
        }
        super::settings_rules::reset_ui();
        for words in ["display", "zzzz"].into_iter().filter(|w| wanted(w)) {
            let a = app(words, t);
            shot(&format!("search-{words}"), &|| settings::view_on(&a.st, SCREEN));
        }
        others(t, &mut |name, view| {
            if wanted("others") {
                shot(name, view);
            }
        });
        for (topic, key, value) in questions() {
            if wanted("dialogs") {
                let mut a = app("", t);
                a.st.topics.get_mut(topic).unwrap()[key] = value;
                shot(&format!("dialog-{topic}"), &|| settings::view_on(&a.st, SCREEN));
            }
        }
    });
}

/// Moments of a choice and of a switch on their way, in `NOSBAR_SHOTS`: one under the other,
/// and what a frame of them costs.
#[test]
#[ignore = "writes pictures"]
fn settings_glass_moves() {
    use super::settings_look::{self as look, Choice};
    let out = std::path::PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap_or_else(|_| "target/visual/settings-glass".into()));
    std::fs::create_dir_all(&out).unwrap();
    let scale = Scale::output(SCALE);
    let (w, h) = (640, 64);
    worn(|t| {
        let _ = app("", t);
        ui::transition::set_motion(ui::transition::Motion::Full);
        let row = |at: usize| {
            let one = |(i, name): (usize, &str)| Choice::new(name, i == at, Msg::Many(Vec::new()), format!("c{i}"));
            let all = ["Slow", "Normal", "A longer one", "Very fast"].into_iter().enumerate().map(one).collect();
            theme::in_notch_look(true, || {
                let line = ui::row(vec![look::segments("glass-moves", all, 480.0), look::switch(at > 1, Msg::Many(Vec::new()), "glass-moves-switch".into())]);
                look::row(line.spacing(24.0)).with(|s| s.margin = ui::Edges::all(4.0))
            })
        };
        let body = Color::hex(if t == Theme::Light { 0xdce6ee } else { 0x3a2c34 });
        let moments = [0, 16, 33, 50, 80, 110, 150, 200, 260, 320, 420, 700];
        let mut all = tiny_skia::Pixmap::new(800, 80 * moments.len() as u32).unwrap();
        all.fill(tiny_skia::Color::from_rgba8(body.r, body.g, body.b, 255));
        let start = std::time::Instant::now();
        ui::transition::set_now(Some(start));
        let _ = viewing(scale, || row(0));
        for (i, ms) in moments.into_iter().enumerate() {
            ui::transition::set_now(Some(start + std::time::Duration::from_millis(ms + 1)));
            let pm = ui::render_pixmap_scaled(viewing(scale, || row(3)), w, h, scale).unwrap();
            all.draw_pixmap(0, i as i32 * 80, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        ui::transition::set_now(None);
        ui::transition::set_motion(ui::transition::Motion::Off);
        all.save_png(out.join(format!("choice-{}.png", t.as_str()))).unwrap();
    });
}

/// A view on glass over a paper, cut to what it has.
fn over(p: &Paper, b: &Arc<Behind>, view: &dyn Fn() -> Element<Msg>) -> tiny_skia::Pixmap {
    let scale = Scale::output(SCALE);
    ui::over_glass(Some((b.clone(), SCALE)));
    let glass = ui::render_pixmap_scaled(viewing(scale, view), SCREEN.width, SCREEN.height, scale).unwrap();
    ui::over_glass(None);
    let mut all = tiny_skia::Pixmap::new(PX.0 as u32, PX.1 as u32).unwrap();
    for (to, p) in all.data_mut().chunks_exact_mut(4).zip(&p.px) {
        to.copy_from_slice(&p.to_le_bytes());
    }
    all.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    let used = |i: &usize| glass.pixels()[*i].alpha() > 0;
    let (w, n) = (PX.0, PX.0 * PX.1);
    let rows = ((0..n).find(used).unwrap_or(0) / w, (0..n).rfind(used).unwrap_or(n - 1) / w);
    let has = |x: usize| (rows.0..=rows.1).any(|y| used(&(y * w + x)));
    let cols = ((0..w).find(|x| has(*x)).unwrap_or(0), (0..w).rfind(|x| has(*x)).unwrap_or(w - 1));
    let around = |v: usize, by: i32, most: usize| (v as i32 + by).clamp(0, most as i32);
    let (x0, y0) = (around(cols.0, -20, w), around(rows.0, -20, PX.1));
    let (x1, y1) = (around(cols.1, 20, w), around(rows.1, 20, PX.1));
    all.clone_rect(tiny_skia::IntRect::from_ltrb(x0, y0, x1, y1).unwrap()).unwrap()
}
