//! What comes by itself, on glass: notices, the osd, the dock and its menu, Super+Tab, the
//! controls of the recorder, the camera's frame and the names. Every one of them is walked
//! here (`each`): what it says is read on the pixels under it, over the worst there is, and
//! the pictures of all are taken with
//! `NOSBAR_PAPERS=folder scripts/dev/cargo-prueba test --profile prueba --lib loose_shots -- --ignored`.

use std::sync::Arc;

use serde_json::{json, Value};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

use super::super::{dock, BarPos, Msg, ShellApp, State};
use super::{cam, note, osd_side, rec, switcher, Page, NOTCH};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::glass::{Behind, Recipe};
use crate::ui::scale::{viewing, Scale};
use crate::ui::{self, tween, Color, Element, Screen};

/// A laptop's: 2560x1600 at 1.25.
const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const ALL: (f32, f32) = (SCREEN.width as f32, SCREEN.height as f32);
const SCALE: f32 = 1.25;

fn beside(pos: &str) -> State {
    let mut s = Settings::builtin();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    s.set("bar.position", Val::Str(pos.into())).unwrap();
    cfg::install(s);
    let mut st = ShellApp::new().st;
    st.pos = BarPos::parse(pos).unwrap();
    st.screen = SCREEN;
    st
}

fn icon(name: &str) -> String {
    crate::services::apps::icon_path(name).unwrap_or_default()
}
fn said(id: i64, app: &str, icon_name: &str, title: &str, body: &str) -> Value {
    json!({"id": id, "app_name": app, "app_icon": icon(icon_name), "summary": title, "body": body, "actions": [], "urgency": "normal",
           "timestamp": chrono::Local::now().timestamp() - 300 * id})
}

/// What is told of each: its name, and what draws it.
type See<'a> = dyn FnMut(&str, &dyn Fn() -> Element<Msg>) + 'a;

/// Every one of them, at rest.
fn each(see: &mut See) {
    let plain = said(1, "Files", "org.gnome.Nautilus", "Copy finished", "214 files, 3.2 GB");
    let mut chat = said(2, "Telegram", "firefox", "Ana", "Did you see the match? I saved you a seat, we get there around half past eight, bring something to drink if you can because there is nothing left here");
    chat["actions"] = json!([{"label": "Reply", "index": 0}, {"label": "Mark as read", "index": 1}]);
    let mut battery = said(3, "Power", "", "Battery critical", "4 % left. Plug it in.");
    battery["urgency"] = json!("critical");
    battery["actions"] = json!([{"label": "Power saver", "index": 0}]);
    let mut photo = said(4, "Screenshots", "", "Screenshot saved", "2026-12-29.png");
    (photo["image"], photo["local"], photo["symbol"]) = (json!("/usr/share/pixmaps/archlinux-logo.png"), json!(true), json!("camera"));
    let some = |popups: &[&Value], pos: &str, open: Option<Page>, wm: Value, over: bool| {
        let mut st = beside(pos);
        st.topics.insert("wm", wm);
        st.topics.insert("notifications", json!({"notifications": [], "popups": popups}));
        if let Some(p) = open {
            st.open.insert(NOTCH);
            st.notch.page = Some(p);
        }
        note::topic(&mut st, "notifications");
        if over {
            note::update(&mut st, note::Act::Over(note::id(popups[0]), true));
        }
        st
    };
    let none = || json!({});
    for (name, popups, pos, open, wm, over) in [
        ("notice", vec![&plain], "top", None, none(), false),
        ("notice-actions", vec![&chat], "top", None, none(), false),
        ("notice-pointed", vec![&chat], "top", None, none(), true),
        ("notice-picture", vec![&photo], "top", None, none(), false),
        ("notice-critical", vec![&battery], "top", None, none(), false),
        ("notice-critical-pointed", vec![&battery], "top", None, none(), true),
        ("notice-three", vec![&chat, &battery, &photo, &plain, &plain], "top", None, none(), false),
        ("notice-under-page", vec![&chat], "top", Some(Page::Launcher), none(), false),
        ("notice-fullscreen", vec![&plain], "top", None, json!({"bar_fullscreen": true}), false),
        ("notice-side-bar", vec![&chat], "left", None, none(), false),
    ] {
        let st = some(&popups, pos, open, wm, over);
        see(name, &|| note::view(&st, SCREEN));
    }
    let osds = [
        ("volume", "osd", json!({"kind": "volume", "level": 55, "muted": false})),
        ("muted", "osd", json!({"kind": "volume", "level": 30, "muted": true})),
        ("loud", "osd", json!({"kind": "volume", "level": 130, "muted": false})),
        ("brightness", "osd", json!({"kind": "brightness", "level": 80})),
        ("keyboard", "osd", json!({"kind": "keyboard", "level": 66})),
        ("profile", "osd", json!({"kind": "profile"})),
        ("touchpad", "osd", json!({"kind": "other", "icon": "touchpad-enabled-symbolic", "label": ""})),
        ("touchpad-off", "osd", json!({"kind": "other", "icon": "touchpad-disabled-symbolic", "label": "", "muted": true})),
        ("airplane", "osd", json!({"kind": "other", "icon": "airplane-mode-symbolic", "label": "Airplane mode on"})),
        ("caps", "lock_osd", json!({"caps": true, "kind": "caps", "on": true})),
        ("caps-off", "lock_osd", json!({"caps": false, "kind": "caps", "on": false})),
    ];
    for pos in ["top", "left"] {
        for (name, topic, v) in &osds {
            let mut st = beside(pos);
            st.topics.insert("rog", json!({"profile": 0}));
            st.topics.insert(topic, v.clone());
            note::topic(&mut st, topic);
            let name = format!("osd-{}{name}", if pos == "top" { "" } else { "side-" });
            see(&name, &|| if pos == "top" { note::view(&st, SCREEN) } else { osd_side::view(&st, SCREEN) });
        }
    }
    dock::tests::posed(&mut |name, window, st| see(name, &|| {
        let e = dock::view(st, window, SCREEN).unwrap();
        // Its window is only a strip of its edge.
        let deep = match (window == dock::WINDOW, dock::side(st)) {
            (false, _) => return e,
            (_, side @ (ui::Side::Bottom | ui::Side::Top)) => (Some(SCREEN.width as f32), Some(164.0), side),
            (_, side) => (Some(320.0), Some(SCREEN.height as f32), side),
        };
        let e = ui::overlay(vec![e]).with(|s| (s.width, s.height) = (deep.0, deep.1));
        let e = match deep.2 {
            ui::Side::Bottom => e.valign(ui::Align::End).halign(ui::Align::Start),
            ui::Side::Right => e.halign(ui::Align::End).valign(ui::Align::Start),
            _ => e.halign(ui::Align::Start).valign(ui::Align::Start),
        };
        ui::overlay(vec![e])
    }));
    for (n, chosen) in [(1, 1), (5, 2), (14, 8)] {
        beside("top");
        let app = switcher::tests::posed(n, chosen);
        see(&format!("switcher-{n}"), &|| switcher::view(&app.st, SCREEN));
    }
    let going = json!({"active": true, "elapsed": 65, "paused": false, "project": true, "hidden": false, "marks": 0, "mic": "on", "camera": true, "keys": "shortcuts"});
    for (name, more) in [
        ("recording", json!({})),
        ("paused", json!({"paused": true})),
        ("muted", json!({"mic": "off", "keys": "all"})),
        ("asking", json!({"asking": "discard"})),
        ("saving", json!({"active": false, "saving": true})),
        ("folded", json!({"hidden": true})),
        ("folded-muted", json!({"hidden": true, "mic": "off", "keys": "all"})),
        ("low", json!({"room": 95, "elapsed": 4210})),
    ] {
        let mut st = beside("top");
        let mut v = going.clone();
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        st.topics.insert(crate::services::screenshot::record::TOPIC, v);
        rec::topic(&mut st, crate::services::screenshot::record::TOPIC);
        see(&format!("rec-{name}"), &|| rec::view(&st, SCREEN));
    }
    {
        let mut st = beside("top");
        st.topics.insert(crate::services::recorder::take::look::TOPIC, json!({"on": true, "w": 1280, "h": 720, "n": 1}));
        cam::sync(&mut st);
        cam::update(&mut st, cam::Act::Over(true));
        // The real one is never opened: a picture of colors is under its buttons.
        see("camera", &|| cam::view(&st, SCREEN));
    }
    for (name, text) in [("tooltip", "Do not disturb"), ("tooltip-long", "What is copied stays here until it is taken out of the list, or the session ends")] {
        beside("top");
        let e = || {
            let mut tip = ui::tip::<Msg>(text);
            ui::tip_condensed(&mut tip);
            let tip = tip.halign(ui::Align::Center).valign(ui::Align::Center);
            ui::overlay(vec![tip])
        };
        see(name, &e);
    }
    cfg::install(Settings::builtin());
}

/// On glass of `t`, at rest.
pub(crate) fn on_glass(t: Theme, f: impl FnOnce()) {
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped_palette(Some(theme::Palette::Glass));
    theme::scoped(Some((t, ColorStyle::Nosbar)));
    theme::set_notch_accent(theme::notch_palette("blue").unwrap());
    f();
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// `view`, `w`x`h`, with its corner at `at` of what is behind.
fn painted<M>(behind: &Arc<Behind>, view: &dyn Fn() -> Element<M>, (w, h): (f32, f32), at: (i32, i32)) -> Pixmap {
    let scale = Scale::output(SCALE);
    // What has no pane under it is on one: the lock, where the screen is.
    let mut all = Pixmap::new((w * SCALE) as u32, (h * SCALE) as u32).unwrap();
    if at != (0, 0) {
        let wide = all.width() as usize;
        for (i, p) in all.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % wide + at.0 as usize, i / wide + at.1 as usize);
            p.copy_from_slice(&behind.deep[y * behind.w + x].to_le_bytes());
        }
    }
    let pm = ui::render_over(viewing(scale, || tween::at_rest(view)), w as u32, h as u32, scale, behind, at).unwrap();
    all.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    all
}

/// The letters of `view` that read the least over that, each with how much: the ink of each
/// against the worst pixel under it.
pub(crate) fn reads<M>(behind: &Arc<Behind>, view: &dyn Fn() -> Element<M>, (w, h): (f32, f32), corner: (i32, i32)) -> Vec<(f64, bool, String)> {
    let scale = Scale::output(SCALE);
    let texts = viewing(scale, || {
        let mut e = tween::at_rest(view);
        scale.element(&mut e);
        ui::texts(&e, scale.px(w), scale.px(h))
    });
    let (seen, bare) = (painted(behind, view, (w, h), corner), ui::paint::without_ink(|| painted(behind, view, (w, h), corner)));
    let at = |pm: &Pixmap, x: u32, y: u32| pm.pixel(x, y).filter(|p| p.alpha() == 255).map(|p| Color::rgb(p.red(), p.green(), p.blue()));
    let mut out = Vec::new();
    for (text, r) in texts {
        let px = |v: f32| v.max(0.0) as u32;
        let under: Vec<_> = (px(r.1)..px(r.1 + r.3).min(seen.height()))
            .flat_map(|y| (px(r.0)..px(r.0 + r.2).min(seen.width())).map(move |x| (x, y)))
            .filter_map(|(x, y)| Some((at(&seen, x, y)?, at(&bare, x, y)?)))
            .filter(|(a, b)| a != b)
            .collect();
        let Some(ink) = under.iter().map(|(a, b)| (*a, theme::contrast(*a, *b))).max_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        let worst = under.iter().map(|(_, b)| theme::contrast(ink.0, *b)).fold(f64::MAX, f64::min);
        let glyph = text.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c as u32 >= 0xf_0000);
        out.push((worst, glyph, text));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// A picture to be behind them that is the worst for the letters: white and black in big
/// patches, a color of each kind, and noise.
pub(crate) fn worst() -> Vec<u32> {
    let (w, h) = (2560usize, 1600usize);
    let colors = [0xffff_ffff, 0xff00_0000, 0xff00_ffff, 0xffff_0000, 0xff00_00ff, 0xff40_c040];
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            match (x / 320 + y / 100) % 7 {
                6 => if (x / 3 + y / 3) % 2 == 0 { 0xffff_ffff } else { 0xff10_1010 },
                n => colors[n],
            }
        })
        .collect()
}

/// 4.5 to 1 for what is read and 3 for a glyph, on the pixels under each letter, in each of
/// them, over the worst there is.
#[test]
fn what_comes_by_itself_reads_on_glass() {
    let px = worst();
    let mut wrong = Vec::new();
    for t in [Theme::Dark, Theme::Light] {
        on_glass(t, || {
            let behind = Arc::new(Behind::of(&px, (2560, 1600), (0, 0), SCALE, &Recipe::now().unwrap(), None));
            each(&mut |name, view| {
                // (The picture under the buttons of the camera is not the shell's.)
                for (c, glyph, text) in reads(&behind, view, ALL, (0, 0)) {
                    if c < if glyph { 3.0 } else { 4.5 } {
                        wrong.push(format!("{t:?} {name}: «{text}» {c:.2}"));
                    }
                }
            });
        });
    }
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// Nothing that is read is in the outer half of the rim of its pane, the one that is a mirror.
#[test]
fn nothing_is_said_in_the_rim() {
    on_glass(Theme::Dark, || {
        let mut wrong = Vec::new();
        each(&mut |name, view| {
            let e = viewing(Scale::output(1.0), || tween::at_rest(view));
            let (w, h) = (SCREEN.width as f32, SCREEN.height as f32);
            let texts = ui::texts(&e, w, h);
            for ((x, y, pw, ph), from, rim) in ui::panes(&e, w, h) {
                // (A name is its own pane: it has 10 and 6 of air, and a rim of 14.)
                let rim = rim * 0.5;
                for (text, r) in texts.iter().filter(|(_, r)| *r != (x, y, pw, ph) && r.0 >= x && r.1 >= y && r.0 + r.2 <= x + pw && r.1 + r.3 <= y + ph) {
                    let air = [
                        (ui::Side::Left, r.0 - x), (ui::Side::Top, r.1 - y), (ui::Side::Right, x + pw - r.0 - r.2), (ui::Side::Bottom, y + ph - r.1 - r.3),
                    ];
                    // The box of a line has air of its own over and under the letters.
                    let least = air.iter().filter(|(s, _)| Some(*s) != from).map(|(s, a)| if matches!(s, ui::Side::Top | ui::Side::Bottom) { a + 3.0 } else { *a }).fold(f32::MAX, f32::min);
                    if least < rim - 0.5 {
                        wrong.push(format!("{name}: «{text}» {least:.1} of {rim}"));
                    }
                }
            }
        });
        assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
    });
}

/// A white page and a terminal over the wallpaper, as wide as the screen.
fn windows(px: &[u32]) -> Vec<u32> {
    let mut all = px.to_vec();
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, c: u32| (y0..y1).for_each(|y| all[y * 2560 + x0..y * 2560 + x1].fill(c));
    fill(10, 70, 1275, 1590, 0xffff_ffff);
    fill(1285, 70, 2550, 1590, 0xff1a_1410);
    let mut seed = 7u32;
    let mut next = |n: u32| { seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345); (seed >> 16) % n };
    for line in 0..58 {
        let y = 92 + line * 26;
        let (mut a, mut b) = (60, 1310);
        while a < 1100 {
            let w = 20 + next(90) as usize;
            (0..9).filter(|i| i % 3 != 1).for_each(|i| fill(a, y + i, a + w, y + i + 1, 0xff30_2a28));
            a += w + 9;
        }
        while b < 2300 {
            let w = 16 + next(110) as usize;
            let c = [0xffd0_c8c8, 0xff60_d080, 0xffe0_9060, 0xff50_b0f0][next(4) as usize];
            (0..10).filter(|i| i % 3 != 1).for_each(|i| fill(b, y + i, b + w, y + i + 1, c));
            b += w + 11;
        }
    }
    all
}

/// The pictures of all of them, dark and light, over each wallpaper and over windows, with
/// the number that reads the least, the smallest thing that is clicked, and what a paint takes.
#[test]
#[ignore = "writes target/visual/loose"]
fn loose_shots() {
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/loose"), Into::into);
    std::fs::create_dir_all(&out).unwrap();
    let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    let only = std::env::var("NOSBAR_ONLY").unwrap_or_default();
    let names = std::env::var("NOSBAR_PAPER").unwrap_or_else(|_| "sierra,nieve,ciudad,windows".into());
    for name in names.split(',') {
        let file = if name == "windows" { "sierra" } else { name };
        let paper = image::open(papers.join(format!("{file}.png"))).unwrap().resize_to_fill(2560, 1600, image::imageops::FilterType::Triangle).to_rgb8();
        let mut px: Vec<u32> = paper.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
        if name == "windows" {
            px = windows(&px);
        }
        for t in [Theme::Dark, Theme::Light] {
            let side = if t == Theme::Dark { "dark" } else { "light" };
            on_glass(t, || {
                let behind = Arc::new(Behind::of(&px, (2560, 1600), (0, 0), SCALE, &Recipe::now().unwrap(), None));
                each(&mut |what, view| {
                    if !what.contains(&only) {
                        return;
                    }
                    let began = std::time::Instant::now();
                    let pm = painted(&behind, view, ALL, (0, 0));
                    let took = began.elapsed();
                    let worst = reads(&behind, view, ALL, (0, 0));
                    let least = |g: bool| worst.iter().find(|w| w.1 == g).map_or("-".into(), |w| format!("{:.2} «{}»", w.0, w.2.chars().take(24).collect::<String>()));
                    let small = crate::views::focus::clicks::small(|| tween::at_rest(view), (2048.0, 1280.0), SCALE);
                    let small = small.iter().map(|s| format!("{} {:.0}x{:.0}", s.0, s.1, s.2)).collect::<Vec<_>>().join(", ");
                    println!("{what}|{side}|{name}|{}|{}|{:.1} ms|{small}", least(false), least(true).replace(|c: char| c as u32 > 0xdfff, "glyph"), took.as_secs_f64() * 1e3);
                    let Some((x0, y0, x1, y1)) = bounds(&pm) else { return println!("{what}: nothing painted") };
                    let (x0, y0, x1, y1) = (x0.saturating_sub(70), y0.saturating_sub(70), (x1 + 70).min(2560), (y1 + 70).min(1600));
                    let mut all = Pixmap::new(2560, 1600).unwrap();
                    for (to, p) in all.data_mut().chunks_exact_mut(4).zip(&px) {
                        to.copy_from_slice(&p.to_le_bytes());
                    }
                    all.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    let cut = all.clone_rect(tiny_skia::IntRect::from_ltrb(x0 as i32, y0 as i32, x1 as i32, y1 as i32).unwrap()).unwrap();
                    cut.save_png(out.join(format!("{what}-{side}-{name}.png"))).unwrap();
                });
            });
        }
    }
}

fn bounds(pm: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let w = pm.width();
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for (i, _) in pm.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 40) {
        let (x, y) = (i as u32 % w, i as u32 / w);
        b = Some(b.map_or((x, y, x + 1, y + 1), |b| (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1))));
    }
    b
}

/// A film of what moves, frame by frame as it is at 240 Hz (one of each `STEP`), over a
/// wallpaper: `<name>-<dark|light>/NNNN.png`.
#[test]
#[ignore = "writes target/visual/loose/films"]
fn loose_films() {
    use crate::ui::transition::{set_motion, set_now, Motion};
    use std::time::{Duration, Instant};
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/loose"), std::path::PathBuf::from).join("films");
    let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    let paper = image::open(papers.join("sierra.png")).unwrap().resize_to_fill(2560, 1600, image::imageops::FilterType::Triangle).to_rgb8();
    let px: Vec<u32> = paper.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
    let scale = Scale::output(SCALE);
    for t in [Theme::Dark, Theme::Light] {
        let side = if t == Theme::Dark { "dark" } else { "light" };
        on_glass(t, || {
            set_motion(Motion::Full);
            let behind = Arc::new(Behind::of(&px, (2560, 1600), (0, 0), SCALE, &Recipe::now().unwrap(), None));
            let t0 = Instant::now();
            let at = |ms: f32| set_now(Some(t0 + Duration::from_secs_f32(ms / 1000.0)));
            let film = |name: &str, (cx, cy, cw, ch): (u32, u32, u32, u32), from: f32, to: f32, step: f32, view: &dyn Fn() -> Element<Msg>| {
                let dir = out.join(format!("{name}-{side}"));
                std::fs::create_dir_all(&dir).unwrap();
                let mut took = Vec::new();
                let mut i = 0;
                let mut ms = from;
                while ms <= to {
                    at(ms);
                    let began = Instant::now();
                    let pm = ui::render_over(viewing(scale, view), SCREEN.width, SCREEN.height, scale, &behind, (0, 0)).unwrap();
                    took.push(began.elapsed().as_secs_f32() * 1000.0);
                    let mut all = Pixmap::new(cw, ch).unwrap();
                    for (y, row) in all.data_mut().chunks_exact_mut(cw as usize * 4).enumerate() {
                        for (x, to) in row.chunks_exact_mut(4).enumerate() {
                            to.copy_from_slice(&px[(cy as usize + y) * 2560 + cx as usize + x].to_le_bytes());
                        }
                    }
                    all.draw_pixmap(-(cx as i32), -(cy as i32), pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    all.save_png(dir.join(format!("{i:04}.png"))).unwrap();
                    i += 1;
                    ms += step;
                }
                took.sort_by(f32::total_cmp);
                println!("{name} {side}: {} frames, whole view and paint {:.1} / {:.1} ms", took.len(), took[took.len() / 2], took[took.len() - 1]);
            };
            let top = (930, 0, 700, 330);
            let n = |id: i64, critical: bool| {
                let mut n = said(id, "Telegram", "firefox", "Ana", "Did you see the match? I saved you a seat, we get there around half past eight");
                n["actions"] = json!([{"label": "Reply", "index": 0}, {"label": "Mark as read", "index": 1}]);
                n["urgency"] = json!(if critical { "critical" } else { "normal" });
                n
            };
            at(0.0);
            let mut st = beside("top");
            tween::forget(super::NOTE);
            let set = |st: &mut State, popups: Vec<Value>| {
                st.topics.insert("notifications", json!({"notifications": [], "popups": popups}));
                note::topic(st, "notifications")
            };
            set(&mut st, vec![n(1, false)]);
            film("notice-comes", top, 0.0, 900.0, 25.0, &|| note::view(&st, SCREEN));
            at(1000.0);
            set(&mut st, vec![n(1, false), n(2, true)]);
            film("notice-another", (930, 0, 700, 520), 1000.0, 1700.0, 25.0, &|| note::view(&st, SCREEN));
            at(3000.0);
            set(&mut st, vec![]);
            film("notice-goes", (930, 0, 700, 520), 3000.0, 3460.0, 20.0, &|| note::view(&st, SCREEN));
            at(5000.0);
            let app = std::cell::RefCell::new(switcher::tests::posed(5, 2));
            tween::forget(switcher::WINDOW);
            let _ = viewing(scale, || switcher::view(&app.borrow().st, SCREEN));
            *app.borrow_mut() = switcher::tests::posed(5, 5);
            film("switcher-moves", (0, 560, 2560, 480), 5000.0, 5600.0, 25.0, &|| switcher::view(&app.borrow().st, SCREEN));
            set_now(None);
        });
    }
    set_motion(Motion::Off);
}
