//! Frames of every transition on the real views, in the three styles.
//! Drives the app like the engine
//! does (a change, then the transitions `with_motion` asks for), renders
//! the frames offscreen every 16 ms and checks them:
//!
//! * start: the first frame is what was on screen (no jump when it starts)
//! * end: the last frame is the new state (no jump when it ends)
//! * see-through: pixels opaque before and after never fade on the way
//!   (a crossfade that flickers)
//! * strips of a few frames, `target/motion/<style>-<case>.png`
//!
//! `scripts/dev/cargo-prueba test --lib motion_shots -- --ignored --nocapture`.

use tiny_skia::Pixmap;

use super::stability::{rich_app, Pinned};
use super::{BarPos, Msg, ShellApp};
use crate::theme::{ColorStyle, Theme};
use crate::ui::transition::{preview, Transition};
use crate::ui::{self, App, Effect, Element, Screen};

const W: u32 = 1600;
const H: u32 = 1000;
/// Frames kept for the strips (ms).
const STRIP: [u64; 7] = [0, 33, 66, 100, 150, 200, 300];

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// A popup in `st.open`.
    Open,
    /// The bar: always there.
    Bar,
    /// The volume osd.
    Osd,
    /// The toasts: there while there are popups.
    Toasts,
}

struct Case {
    name: &'static str,
    window: &'static str,
    shown: Shown,
    change: fn(&mut ShellApp),
}

fn visible(app: &ShellApp, window: &str, shown: Shown) -> bool {
    match shown {
        Shown::Open => app.st.open.contains(window),
        Shown::Bar => true,
        Shown::Osd => app.osd_visible,
        Shown::Toasts => !app.st.topic("notifications")["popups"].as_array().is_none_or(|l| l.is_empty()),
    }
}

fn toggle(app: &mut ShellApp, window: &'static str) {
    if !app.st.open.remove(window) {
        app.st.open.insert(window);
    }
}

macro_rules! popup {
    ($name:literal, $window:literal) => {
        Case { name: $name, window: $window, shown: Shown::Open, change: |a| toggle(a, $window) }
    };
}

fn cases() -> Vec<Case> {
    vec![
        popup!("quicksettings-open", "quicksettings"),
        Case {
            name: "qs-page-wifi",
            window: "quicksettings",
            shown: Shown::Open,
            change: |a| {
                a.st.ui.insert(super::wifi_menu::OPEN, 1);
            },
        },
        Case {
            name: "qs-page-back",
            window: "quicksettings",
            shown: Shown::Open,
            change: |a| {
                a.st.ui.remove(super::wifi_menu::OPEN);
            },
        },
        Case {
            name: "qs-toggle-bluetooth",
            window: "quicksettings",
            shown: Shown::Open,
            change: |a| a.st.topics.get_mut("bluetooth").unwrap()["powered"] = serde_json::json!(true),
        },
        popup!("quicksettings-close", "quicksettings"),
        popup!("media-open", "media"),
        Case {
            name: "media-next-track",
            window: "media",
            shown: Shown::Open,
            change: |a| {
                let m = a.st.topics.get_mut("media").unwrap();
                m["preferred"]["title"] = serde_json::json!("Otra canción");
                m["players"][0]["title"] = serde_json::json!("Otra canción");
            },
        },
        Case {
            name: "media-volume-out",
            window: "media",
            shown: Shown::Open,
            change: |a| a.st.topics.get_mut("media").unwrap()["players"][0]["volumeWritable"] = serde_json::json!(false),
        },
        Case {
            name: "media-volume-in",
            window: "media",
            shown: Shown::Open,
            change: |a| {
                let p = &mut a.st.topics.get_mut("media").unwrap()["players"][0];
                p["volume"] = serde_json::json!(60);
                p["volumeWritable"] = serde_json::json!(true);
            },
        },
        popup!("media-close", "media"),
        popup!("calendar-open", "calendar"),
        Case {
            name: "calendar-month",
            window: "calendar",
            shown: Shown::Open,
            change: |a| {
                a.st.ui.insert("calendar_month", 1);
            },
        },
        popup!("calendar-close", "calendar"),
        popup!("powermenu-open", "powermenu"),
        popup!("powermenu-close", "powermenu"),
        popup!("launcher-open", "app_launcher"),
        popup!("launcher-close", "app_launcher"),
        popup!("clipboard-open", "clipboard"),
        popup!("clipboard-close", "clipboard"),
        popup!("wallpapers-open", "wallpapers"),
        popup!("wallpapers-close", "wallpapers"),
        popup!("display-open", "display"),
        popup!("display-close", "display"),
        popup!("keyboard-open", "keyboard"),
        popup!("keyboard-close", "keyboard"),
        popup!("systray-open", "systray"),
        popup!("systray-close", "systray"),
        popup!("tray-menu-open", "tray_menu"),
        popup!("tray-menu-close", "tray_menu"),
        popup!("rog-open", "rog"),
        popup!("rog-close", "rog"),
        popup!("settings-open", "settings"),
        popup!("settings-close", "settings"),
        Case {
            name: "ws-active",
            window: "<bar>",
            shown: Shown::Bar,
            change: |a| a.st.topics.get_mut("wm").unwrap()["active"] = serde_json::json!(5),
        },
        Case {
            name: "ws-active-back",
            window: "<bar>",
            shown: Shown::Bar,
            change: |a| a.st.topics.get_mut("wm").unwrap()["active"] = serde_json::json!(1),
        },
        Case {
            name: "bar-music-paused",
            window: "<bar>",
            shown: Shown::Bar,
            change: |a| {
                let m = a.st.topics.get_mut("media").unwrap();
                m["preferred"]["status"] = serde_json::json!("Paused");
                m["players"][0]["status"] = serde_json::json!("Paused");
            },
        },
        Case {
            name: "bar-music-gone",
            window: "<bar>",
            shown: Shown::Bar,
            change: |a| {
                a.st.topics.insert("media", serde_json::json!({"players": [], "preferred": {}}));
            },
        },
        Case {
            name: "toast-in",
            window: "notifications_popup",
            shown: Shown::Toasts,
            change: |a| {
                let n = a.st.topics.get_mut("notifications").unwrap();
                let note = serde_json::json!({"id": 21, "app_name": "Archivos", "app_icon": "", "summary": "Copia terminada",
                    "body": "214 archivos en https://192.0.2.142", "actions": [], "time": {"hour": "20", "minute": "50"}, "local": true});
                n["popups"].as_array_mut().unwrap().insert(0, note);
            },
        },
        Case {
            name: "toasts-out",
            window: "notifications_popup",
            shown: Shown::Toasts,
            change: |a| a.st.topics.get_mut("notifications").unwrap()["popups"] = serde_json::json!([]),
        },
        Case { name: "osd-in", window: "osd", shown: Shown::Osd, change: |a| a.osd_visible = true },
        Case {
            name: "osd-mute",
            window: "osd",
            shown: Shown::Osd,
            change: |a| a.st.topics.get_mut("volume").unwrap()["muted"] = serde_json::json!(true),
        },
        Case { name: "osd-out", window: "osd", shown: Shown::Osd, change: |a| a.osd_visible = false },
    ]
}

/// Premultiplied pixels of `el` at rest, laid out in `w`x`h`.
fn still(el: Option<&Element<Msg>>, w: u32, h: u32) -> Pixmap {
    let frames = match el {
        Some(el) => preview(None, el, w, h, &Transition::fade().ms(0), true, &[0]),
        None => Vec::new(),
    };
    frames.into_iter().next().unwrap_or_else(|| Pixmap::new(w, h).unwrap())
}

/// Pixels that differ by more than 48 in any channel.
fn differing(a: &Pixmap, b: &Pixmap) -> usize {
    if a.width() != b.width() || a.height() != b.height() {
        return usize::MAX;
    }
    a.data()
        .chunks_exact(4)
        .zip(b.data().chunks_exact(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 48))
        .count()
}

/// Lowest alpha, over the frames, of the pixels opaque in both stills
/// (the 1st percentile, so antialiased seams don't count).
fn see_through(old: &Pixmap, new: &Pixmap, frames: &[Pixmap]) -> u8 {
    let both: Vec<usize> = (0..old.data().len() / 4)
        .filter(|&i| old.data()[i * 4 + 3] == 255 && new.data()[i * 4 + 3] == 255)
        .step_by(7)
        .collect();
    if both.is_empty() {
        return 255;
    }
    let mut worst = 255;
    for f in frames.iter().filter(|f| f.width() == old.width() && f.height() == old.height()) {
        let mut a: Vec<u8> = both.iter().map(|&i| f.data()[i * 4 + 3]).collect();
        a.sort_unstable();
        worst = worst.min(a[a.len() / 100]);
    }
    worst
}

/// Bounding box of what any of the pictures shows.
fn ink(pms: &[&Pixmap]) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for pm in pms {
        let w = pm.width();
        for (i, px) in pm.data().chunks_exact(4).enumerate() {
            if px[3] > 8 {
                let (x, y) = (i as u32 % w, i as u32 / w);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x1 > x0).then_some((x0, y0, x1, y1))
}

/// The strip: each frame cropped to what moves, side by side over a
/// desktop color, 8 px apart.
pub(super) fn strip(frames: &[Pixmap], path: &std::path::Path) {
    let refs: Vec<&Pixmap> = frames.iter().collect();
    let Some((x0, y0, x1, y1)) = ink(&refs) else { return };
    let pad = 16;
    let (x0, y0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (x1, y1) = ((x1 + pad).min(frames[0].width()), (y1 + pad).min(frames[0].height()));
    let (cw, ch) = (x1 - x0, y1 - y0);
    let n = frames.len() as u32;
    let mut out = Pixmap::new(n * cw + (n - 1) * 8, ch).unwrap();
    out.fill(tiny_skia::Color::from_rgba8(0x3a, 0x3d, 0x44, 255));
    for (k, f) in frames.iter().enumerate() {
        let Some(crop) = f.clone_rect(tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, cw, ch).unwrap()) else { continue };
        out.draw_pixmap(
            (k as u32 * (cw + 8)) as i32,
            0,
            crop.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }
    out.save_png(path).unwrap();
}

fn transition_for(fx: &[Effect], window: &str) -> Option<Transition> {
    fx.iter().find_map(|f| match f {
        Effect::Transition { window: w, transition } if w == window => Some(transition.clone()),
        _ => None,
    })
}

#[test]
#[ignore = "writes target/motion; slow in debug"]
fn motion_frames() {
    let only = std::env::var("MOTION_ONLY").ok();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/motion");
    std::fs::create_dir_all(&out).unwrap();
    let mut report = Vec::new();
    let styles = [ColorStyle::Pildora, ColorStyle::Aylur, ColorStyle::Midnight];
    for style in styles {
        let pin = Pinned::style(style, Theme::Dark);
        for pos in [BarPos::Left, BarPos::Top] {
            let mut app = rich_app();
            app.bar_open = true;
            app.st.pos = pos;
            app.st.topics.get_mut("notifications").unwrap()["popups"] = serde_json::json!([]);
            app.with_motion(Vec::new());
            for case in cases() {
                let tag = format!("{}-{}-{}", style.as_str(), pos.as_str(), case.name);
                if only.as_deref().is_some_and(|o| !tag.contains(o)) {
                    (case.change)(&mut app);
                    app.with_motion(Vec::new());
                    continue;
                }
                let window = if case.window == "<bar>" { pos.window() } else { case.window };
                let (w, h) = match case.shown {
                    Shown::Bar if pos.horizontal() => (W, super::top_dock() as u32),
                    Shown::Bar => (super::left_dock() as u32, H),
                    _ => (W, H),
                };
                let screen = Screen { width: W, height: H };
                let before = visible(&app, window, case.shown).then(|| App::view(&app, window, screen));
                (case.change)(&mut app);
                let fx = app.with_motion(Vec::new());
                let after = visible(&app, window, case.shown).then(|| App::view(&app, window, screen));
                let Some(t) = transition_for(&fx, window) else {
                    report.push(format!("{tag}: no transition (instant)"));
                    continue;
                };
                let composited = case.shown != Shown::Bar;
                let empty = ui::row(vec![]);
                let new = after.as_ref().unwrap_or(&empty);
                let end = t.ms as u64 + 8 * t.stagger_ms.max(t.stagger_out_ms) as u64;
                let times: Vec<u64> = (0..=end + 16).step_by(16).collect();
                let frames = preview(before.as_ref(), new, w, h, &t, composited, &times);
                let (s_old, s_new) = (still(before.as_ref(), w, h), still(after.as_ref(), w, h));
                let first = frames.first().map_or(usize::MAX, |f| differing(f, &s_old));
                let last = frames.last().map_or(usize::MAX, |f| differing(f, &s_new));
                let through = see_through(&s_old, &s_new, &frames);
                let flag = if first > 40 || last > 40 || through < 200 { "  <-- CHECK" } else { "" };
                if std::env::var_os("MOTION_DUMP").is_some() {
                    // The ends next to their stills, to see what differs.
                    for (k, pm) in [frames.first(), Some(&s_old), frames.last(), Some(&s_new)].into_iter().enumerate() {
                        if let Some(pm) = pm {
                            pm.save_png(out.join(format!("dump-{tag}-{k}.png"))).unwrap();
                        }
                    }
                }
                report.push(format!(
                    "{tag}: {} {}ms, start {first} px, end {last} px, opaque min alpha {through}{flag}",
                    t.label(),
                    t.ms
                ));
                let keep: Vec<Pixmap> = STRIP
                    .iter()
                    .filter_map(|ms| times.iter().position(|t| t == ms || (*t > *ms && *t < ms + 16)))
                    .filter_map(|i| frames.get(i).cloned())
                    .chain(std::iter::once(s_new.clone()))
                    .collect();
                strip(&keep, &out.join(format!("{tag}.png")));
            }
        }
        drop(pin);
    }
    let text = report.join("\n");
    std::fs::write(out.join("report.txt"), &text).unwrap();
    println!("{text}");
}
