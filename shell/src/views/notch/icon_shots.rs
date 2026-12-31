//! Contact sheets of the icons of the shell (`ui::icons`) and pictures of
//! what uses them, in the colors of both palettes, dark and light:
//! `SHOTS=dir scripts/dev/cargo-prueba test --profile prueba --lib icon_shots -- --ignored --test-threads 1`.
//! `ONLY=mic,webcam` leaves the rest out.
//!
//! `icon_film` and `icon_movie` in place of `icon_shots`: how they move, in a
//! strip of frames and in a video. `FILES="a.svg b.svg"` for ones that are
//! not in the list. `assets/icons/MOTION.md` is how they are written.

use std::path::Path;

use serde_json::json;

use super::super::snip::{self, Device};
use super::super::ShellApp;
use super::kit::{self as k, g, ic};
use super::{capture, note, rec};
use crate::services::recorder::take;
use crate::services::screenshot::record;
use crate::services::screenshot::snip::{Kind, Mode};
use crate::theme::{self, ColorStyle, Palette, Theme};
use crate::ui::{self, icon_motion::Film, scale::Scale, Align, Color, Edges, Element, FontWeight, Radius, Screen};

type E = Element<super::super::Msg>;

const SIZES: [f32; 4] = [16.0, 20.0, 24.0, 32.0];
const COLUMNS: usize = 5;
/// A sheet's cell: the four sizes and two buttons.
const CELL: (f32, f32) = (264.0, 60.0);

/// The size of a button of the capture bar.
fn tile(code: &str, fill: Color, ink: Color) -> E {
    ui::row(vec![k::glyph(code, 22.0).expand(true)]).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(44.0), Some(44.0));
        s.radius = Radius::all(14.0);
        (s.background, s.color) = (Some(fill), Some(ink));
    })
}

fn cell(name: String, code: &str, named: bool) -> E {
    let mut row: Vec<E> = SIZES.iter().map(|s| k::glyph(code, *s)).collect();
    row.extend([tile(code, k::accent(), k::on_accent()), tile(code, k::accent_soft(), k::accent())]);
    let mut col = vec![ui::row(row).spacing(10.0).with(|s| s.height = Some(CELL.1 - 12.0))];
    if named {
        col.push(k::label(name, 11.0, FontWeight::Normal).halign(Align::Start).with(|s| s.color = Some(k::text2())));
    }
    ui::column(col).with(|s| s.width = Some(CELL.0))
}

/// Each palette, dark and light.
fn colors(mut f: impl FnMut(&str)) {
    ui::transition::set_motion(ui::transition::Motion::Off);
    for (palette, p) in [(Palette::Nosbar, "nosbar"), (Palette::Midnight, "midnight")] {
        for (theme, t) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            theme::scoped(Some((theme, ColorStyle::Nosbar)));
            theme::scoped_palette(Some(palette));
            f(&format!("{p}-{t}"));
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

fn save(e: E, (w, h): (f32, f32), scale: f32, path: &Path) {
    let page = ui::column(vec![e]).with(|s| {
        s.background = Some(k::bg());
        s.color = Some(k::text());
        s.padding = Edges::all(20.0);
    });
    ui::render_to_png_scaled(page, w as u32 + 40, h as u32 + 40, Scale::new(scale), None, path).unwrap();
}

#[test]
#[ignore = "pictures"]
fn icon_sheets() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    let only = std::env::var("ONLY").unwrap_or_default();
    let icons: Vec<_> = ic::ALL.iter().filter(|i| only.is_empty() || only.split(',').any(|o| o == i.1)).collect();
    colors(|tag| {
        for (named, more) in [(true, "-names"), (false, "")] {
            let rows = icons.chunks(COLUMNS).enumerate().map(|(r, line)| {
                let cell = |(c, i): (usize, &&(&str, &str, &str))| cell(i.1.to_owned(), i.0, named).key(format!("{}", r * COLUMNS + c));
                ui::row(line.iter().enumerate().map(cell).collect()).spacing(16.0)
            });
            let n = icons.len().div_ceil(COLUMNS) as f32;
            let tall = CELL.1 + if named { 16.0 } else { 0.0 };
            let size = (COLUMNS as f32 * (CELL.0 + 16.0), n * tall);
            for (scale, x) in [(4.0 / 3.0, ""), (1.0, "-1x")] {
                let rows = rows.clone().map(|e| e.with(|s| s.height = Some(tall))).collect();
                save(ui::column(rows), size, scale, &dir.join(format!("sheet-{tag}{more}{x}.png")));
            }
        }
        // Between glyphs of the font: they must look like its family.
        let mix = [g::X, ic::PHOTO, g::CHECK, ic::VIDEO, g::LOCK, ic::DISPLAY, g::BELL, ic::MIC, g::IMAGE, ic::RECORD, g::TRASH, ic::AREA, g::CLIPBOARD, ic::PROJECT, g::SUN, ic::COUNTDOWN];
        let line = |size: f32| ui::row(mix.iter().map(|c| k::glyph(c, size)).collect()).spacing(14.0).with(|s| s.height = Some(40.0));
        save(ui::column([16.0, 18.0, 22.0].map(line).into()), (600.0, 120.0), 4.0 / 3.0, &dir.join(format!("family-{tag}.png")));
    });
}

/// The capture bar, the controls while it records and the notice of one that
/// was cut.
#[test]
#[ignore = "pictures"]
fn where_they_are_used() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    let screen = Screen { width: 1280, height: 800 };
    let device = |n: &str| take::Device { name: n.into(), path: String::new() };
    *snip::cameras() = vec![device("a"), device("b")];
    assert_eq!(Device::Camera.all(&ShellApp::new().st).len(), 2);
    colors(|tag| {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        let sources = json!([{"name": "alsa_input.a.analog", "description": "A"}, {"name": "alsa_input.b.analog", "description": "B"}]);
        st.topics.insert("audio_devices", json!({"sources": sources}));
        st.topics.insert(crate::services::screenshot::snip::TOPIC, json!({"ready": true}));
        let bar = |c: &crate::services::screenshot::snip::Config, st: &super::State| {
            ui::row(vec![capture::view_of(st, Screen { width: 1040, height: 800 }, c)]).with(|s| (s.width, s.height) = (Some(1040.0), Some(84.0)))
        };
        let mut c = snip::config(st);
        let mut col = Vec::new();
        for (kind, project, on, delay) in
            [(Kind::Video, true, true, 3), (Kind::Video, true, false, 0), (Kind::Video, false, true, 5), (Kind::Video, false, false, 10), (Kind::Photo, false, true, 0)]
        {
            (c.kind, c.project, c.camera, c.hide, c.cursor, c.adjust, c.delay) = (kind, project, on, !on, on, on, delay);
            c.audio = record::Audio { system: on, mic: on };
            c.mode = if on { Mode::Rectangle } else { Mode::Window };
            col.push(bar(&c, st));
        }
        save(ui::column(col), (1040.0, 5.0 * 84.0), 4.0 / 3.0, &dir.join(format!("capture-{tag}.png")));

        let base = json!({"active": true, "elapsed": 65, "paused": false, "project": true, "hidden": false, "marks": 0});
        for (name, more) in [
            ("rec", json!({})),
            ("rec-marks", json!({"marks": 12})),
            ("rec-paused", json!({"paused": true, "marks": 1})),
            ("rec-mic", json!({"mic": "on"})),
            ("rec-mic-off", json!({"mic": "off"})),
            ("rec-discard", json!({"mic": "on", "asking": "discard"})),
            ("rec-restart", json!({"mic": "on", "asking": "restart"})),
            ("rec-disk", json!({"mic": "on", "room": 95})),
            ("rec-hidden", json!({"hidden": true})),
            ("rec-hidden-discard", json!({"hidden": true, "asking": "discard"})),
            ("rec-hidden-paused", json!({"hidden": true, "paused": true})),
        ] {
            let mut v = base.clone();
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            st.topics.insert("mic_level", json!({"level": 62, "cut": false}));
            ui::tween::forget(crate::views::notch::REC);
            st.topics.insert(record::TOPIC, v);
            rec::topic(st, record::TOPIC);
            let e = rec::view(st, screen).with(|s| s.background = Some(Color::hex(0x5b7f95)));
            let path = dir.join(format!("{name}-{tag}.png"));
            ui::render_to_png_scaled(e, screen.width as u32, 60, Scale::new(4.0 / 3.0), None, &path).unwrap();
        }
        let n = |image: &str| json!({"id": 1, "app_name": "Recorder", "summary": "Recording cut short", "image": image, "symbol": record::CUT, "local": true, "urgency": "normal"});
        let faces = ["", "/usr/share/pixmaps/archlinux-logo.png"].iter().map(|i| note::face(&n(i), 44.0)).collect();
        save(ui::row(faces).spacing(20.0), (300.0, 60.0), 4.0 / 3.0, &dir.join(format!("cut-{tag}.png")));
    });
}

/// How many of the pixels an icon inks are solid (the median of all of them)
/// at each size and scale, with the box in as many pixels as it comes, and as
/// `icons` fits it; and `sharp.png`, both between glyphs of the font.
#[test]
#[ignore = "measure"]
fn how_sharp() {
    use crate::ui::icons::covers;
    let share = |code: &str, size: f32, live: Option<f32>| {
        let img = covers(code, size, live, size.ceil() as u32);
        let count = |least: u8| img.iter().filter(|a| **a >= least).count() as f32;
        count(250) / count(8) * 100.0
    };
    let median = |size: f32, live: Option<f32>| {
        let mut all: Vec<f32> = ic::ALL.iter().map(|i| share(i.0, size, live)).collect();
        all.sort_by(f32::total_cmp);
        all[all.len() / 2]
    };
    let plain = |size: f32| (size * 0.75).round();
    for (scale, name) in [(1.0, "1"), (4.0f32 / 3.0, "4/3")] {
        println!("scale {name}, {} icons: pt, box before and now, solid pixels before and now", ic::ALL.len());
        for pt in [12, 14, 15, 16, 17, 18, 20, 21, 22, 24, 32] {
            let size = pt as f32 * scale;
            println!("{pt:>4}  {:>2}  {:3.0} % {:3.0} %   at 16: {:3.0} %", plain(size), median(size, Some(plain(size))), median(size, None), median(size, Some(16.0)));
        }
    }
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    colors(|tag| {
        if tag != "nosbar-dark" {
            return;
        }
        let ours = [ic::DISPLAY, ic::PHOTO, ic::WINDOW, ic::MIC, ic::VIDEO, ic::PROJECT];
        let font = [g::IMAGE, g::LOCK, g::CLIPBOARD, g::BELL, g::TRASH, g::X];
        let cases = [(16.0f32, 4.0f32 / 3.0), (17.0, 4.0 / 3.0), (18.0, 4.0 / 3.0), (16.0, 1.0), (20.0, 1.0), (24.0, 1.0)];
        let kinds: [(&str, fn(f32) -> Option<f32>); 3] = [("before", |s| Some((s * 0.75).round())), ("now", |_| None), ("always 16", |_| Some(16.0))];
        const BIG: u32 = 5;
        let (left, wide, tall) = (190u32, 12 * 34 * BIG, 34 * BIG);
        let rows = (cases.len() * kinds.len()) as u32;
        let names = cases.iter().flat_map(|(pt, scale)| kinds.iter().map(move |(k, _)| (pt, scale, k))).map(|(pt, scale, kind)| {
            let of = if *scale == 1.0 { "x1" } else { "x4/3" };
            ui::row(vec![k::label(format!("{pt} pt {of}, {kind}"), 16.0, FontWeight::Normal).halign(Align::Start).valign(Align::Center)]).with(|s| s.height = Some(tall as f32))
        });
        let page = ui::column(names.collect()).with(|s| {
            (s.background, s.color) = (Some(k::bg()), Some(k::text2()));
            s.padding = Edges { top: 0.0, right: 0.0, bottom: 0.0, left: 12.0 };
        });
        let mut pm = ui::render_pixmap_scaled(page, left + wide, tall * rows, Scale::new(1.0)).unwrap();
        for (r, ((pt, scale), (_, live))) in cases.iter().flat_map(|c| kinds.iter().map(move |k| (*c, k))).enumerate() {
            let size = pt * scale;
            let mut small = tiny_skia::Pixmap::new(12 * 34, 34).unwrap();
            for i in 0..6 {
                let n = size.ceil() as u32;
                let y = (34 - n) / 2;
                stamp(&mut small, &covers(ours[i], size, live(size), n), n, (i as u32 * 68 + 4, y), k::text());
                let glyph = ui::render_pixmap_scaled(k::glyph(font[i], size).with(|s| s.color = Some(k::text())), 34, 34, Scale::new(1.0)).unwrap();
                small.draw_pixmap(i as i32 * 68 + 34, 0, glyph.as_ref(), &Default::default(), tiny_skia::Transform::identity(), None);
            }
            let to = tiny_skia::Transform::from_row(BIG as f32, 0.0, 0.0, BIG as f32, left as f32, (r as u32 * tall) as f32);
            pm.draw_pixmap(0, 0, small.as_ref(), &Default::default(), to, None);
        }
        pm.save_png(Path::new(&dir).join("sharp.png")).unwrap();
    });
}

// ---------------------------------------------------------------- how they move

/// The ones asked for (`FILES`, `ONLY`, or all that move), with what is wrong
/// with each one said out loud.
fn films() -> Vec<(String, Film)> {
    let files = std::env::var("FILES").unwrap_or_default();
    let only = std::env::var("ONLY").unwrap_or_default();
    let all: Vec<(String, String)> = if files.is_empty() {
        ic::ALL.iter().filter(|i| only.is_empty() || only.split(',').any(|o| o == i.1)).map(|i| (i.1.to_owned(), i.2.to_owned())).collect()
    } else {
        let read = |f: &str| (Path::new(f).file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(f).unwrap_or_else(|e| panic!("{f}: {e}")));
        files.split_whitespace().map(read).collect()
    };
    let asked = !files.is_empty() || !only.is_empty();
    let mut out = Vec::new();
    for (name, svg) in all {
        match Film::new(&svg) {
            Err(e) => println!("{name}: WRONG: {e}"),
            Ok(film) if film.lasts().0 == 0 => {
                if asked {
                    println!("{name}: it has no movement");
                }
            }
            Ok(film) => {
                let wrong = film.wrong();
                let (on, off) = film.lasts();
                println!("{name}: {}", if wrong.is_empty() { format!("right, {on} ms{}", if off > 0 { format!(" and {off} back") } else { String::new() }) } else { format!("WRONG: {}", wrong.join("; ")) });
                out.push((name, film));
            }
        }
    }
    out
}

/// Coverage in `ink`, premultiplied, its top left at `(x, y)` of `pm`.
fn stamp(pm: &mut tiny_skia::Pixmap, cover: &[u8], w: u32, (x, y): (u32, u32), ink: Color) {
    let wide = pm.width();
    for (i, a) in cover.iter().enumerate() {
        let (px, py) = (x + i as u32 % w, y + i as u32 / w);
        if *a == 0 || px >= wide || py >= pm.height() {
            continue;
        }
        let at = ((py * wide + px) * 4) as usize;
        for (d, c) in pm.data_mut()[at..at + 4].iter_mut().zip([ink.r, ink.g, ink.b, 255]) {
            *d = ((u32::from(c) * u32::from(*a) + u32::from(*d) * (255 - u32::from(*a)) + 127) / 255) as u8;
        }
    }
}

/// The moments of a strip: the pointer coming in, and leaving.
const IN: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const OUT: [f32; 3] = [0.25, 0.5, 1.0];
const STRIP: usize = 24;

/// A row for each one: its name, and its frames at 16 and 24 px (and at 48, to
/// see what it does).
#[test]
#[ignore = "pictures"]
fn icon_film() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let (dir, films) = (Path::new(&dir), films());
    std::fs::create_dir_all(dir).unwrap();
    colors(|tag| {
        if !tag.starts_with("nosbar") {
            return;
        }
        for (page, films) in films.chunks(STRIP).enumerate() {
            for (scale, x) in [(4.0f32 / 3.0, ""), (1.0, "-1x")] {
                let px = |v: f32| (v * scale).round() as u32;
                let sizes = [48.0f32, 24.0, 16.0];
                let n = (IN.len() + OUT.len()) as f32;
                let wide = |s: f32| n * (s + 8.0) + 24.0;
                let (left, tall) = (150.0, 60.0);
                let (w, h) = (left + sizes.iter().map(|s| wide(*s)).sum::<f32>(), 24.0 + tall * films.len() as f32);
                let name = |f: &(String, Film)| k::label(f.0.clone(), 12.0, FontWeight::Normal).halign(Align::Start).valign(Align::Center);
                let names = films.iter().map(|f| ui::row(vec![name(f)]).with(|s| s.height = Some(tall))).collect();
                let sheet = ui::column(names).with(|s| {
                    (s.background, s.color) = (Some(k::bg()), Some(k::text2()));
                    s.padding = Edges { top: 12.0, right: 0.0, bottom: 12.0, left: 12.0 };
                });
                let mut pm = ui::render_pixmap_scaled(sheet, w as u32, h as u32, Scale::new(scale)).unwrap();
                for (r, (_, film)) in films.iter().enumerate() {
                    let (on, off) = film.lasts();
                    let mut x = left;
                    for s in sizes {
                        for (i, t) in IN.iter().map(|t| (*t, None)).chain(OUT.iter().map(|t| (1.0, Some(*t)))).enumerate() {
                            if t.1.is_some() && off == 0 {
                                continue;
                            }
                            let gap = if i >= IN.len() { 12.0 } else { 0.0 };
                            let n = (s * scale).ceil() as u32;
                            let cover = film.frame(t.0 * on as f32, t.1.map(|t| t * off as f32), s * scale, (n, n));
                            let y = 12.0 + tall * r as f32 + (tall - s) / 2.0;
                            stamp(&mut pm, &cover, n, (px(x + i as f32 * (s + 8.0) + gap), px(y)), k::text());
                        }
                        x += wide(s);
                    }
                }
                let part = if page > 0 { format!("-{}", page + 1) } else { String::new() };
                let path = dir.join(format!("film-{}{x}{part}.png", tag.trim_start_matches("nosbar-")));
                pm.save_png(&path).unwrap();
                println!("{}", path.display());
            }
        }
    });
}

/// Each one plays in its turn as if the pointer went over it, big and at its
/// real size: `movie.mp4` in `SHOTS`, for a phone. `GIF=1`: a GIF too.
/// `THEME=light` for the light one.
#[test]
#[ignore = "a video"]
fn icon_movie() {
    use std::io::Write;
    use std::process::Stdio;

    use crate::services::util::command;
    const FPS: u32 = 60;
    const COLUMNS: usize = 4;
    const ROWS: usize = 6;
    /// A cell, the icon in it, and the one of its real size.
    const CELL: u32 = 270;
    const BIG: f32 = 96.0;
    const REAL: f32 = 16.0 * 4.0 / 3.0;
    /// Held a while, and still a while.
    const HOLD: u32 = 260;
    const REST: u32 = 200;

    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let (dir, films) = (Path::new(&dir), films());
    if films.is_empty() {
        return;
    }
    std::fs::create_dir_all(dir).unwrap();
    let light = std::env::var("THEME").is_ok_and(|t| t == "light");
    let mut done = false;
    colors(|tag| {
        if done || tag != if light { "nosbar-light" } else { "nosbar-dark" } {
            return;
        }
        done = true;
        let rows = films.len().div_ceil(COLUMNS).min(ROWS) as u32;
        let (w, h) = (CELL * COLUMNS as u32, CELL * rows);
        let out = dir.join("movie.mp4");
        let mut ffmpeg = command("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "medium", "-crf", "16", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(&out)
            .stdin(Stdio::piped())
            .spawn()
            .expect("ffmpeg");
        let mut to = ffmpeg.stdin.take().unwrap();
        for page in films.chunks(COLUMNS * ROWS) {
            // A cell with nobody over it, and the one the pointer is on.
            let cell = |i: usize, on: bool| {
                let name = page.get(i).map_or(String::new(), |f| f.0.clone());
                let tile = ui::column(vec![
                    ui::spacer(),
                    k::label(name, 19.0, FontWeight::Normal).halign(Align::Center).with(|s| s.color = Some(if on { k::text() } else { k::text2() })),
                ])
                .expand(true)
                .with(|s| {
                    s.background = Some(if on { k::pane() } else { Color::TRANSPARENT });
                    s.radius = Radius::all(28.0);
                    s.padding = Edges::all(20.0);
                    s.margin = Edges::all(8.0);
                });
                ui::row(vec![tile]).with(|s| (s.width, s.height) = (Some(CELL as f32), Some(CELL as f32)))
            };
            let sheet = |on: bool| {
                let line = |r: usize| ui::row((0..COLUMNS).map(|c| cell(r * COLUMNS + c, on)).collect());
                let all = ui::column((0..rows as usize).map(line).collect()).with(|s| s.background = Some(k::bg()));
                ui::render_pixmap_scaled(all, w, h, Scale::new(1.0)).unwrap()
            };
            let (off_sheet, on_sheet) = (sheet(false), sheet(true));
            let place = |i: usize| ((i % COLUMNS) as u32 * CELL, (i / COLUMNS) as u32 * CELL);
            // Only the cell that plays is drawn again.
            let paint = |pm: &mut tiny_skia::Pixmap, i: usize, t: Option<(f32, Option<f32>)>| {
                let (x, y) = place(i);
                let from = if t.is_some_and(|t| t.1.is_none()) { &on_sheet } else { &off_sheet };
                for row in y..y + CELL {
                    let at = ((row * w + x) * 4) as usize..((row * w + x + CELL) * 4) as usize;
                    pm.data_mut()[at.clone()].copy_from_slice(&from.data()[at]);
                }
                let (on, off) = t.unwrap_or((0.0, Some(1e6)));
                let film = &page[i].1;
                let n = BIG as u32;
                stamp(pm, &film.frame(on, off, BIG, (n, n)), n, (x + 60, y + 72), k::text());
                let n = REAL.ceil() as u32;
                stamp(pm, &film.frame(on, off, REAL, (n, n)), n, (x + 188, y + 109), k::text());
            };
            let mut pm = off_sheet.clone();
            for i in 0..page.len() {
                paint(&mut pm, i, None);
            }
            for i in 0..page.len() {
                let (on, off) = page[i].1.lasts();
                let stay = on.max(300) + HOLD;
                let frames = (stay + off + REST) * FPS / 1000;
                for f in 0..frames {
                    let ms = f as f32 * 1000.0 / FPS as f32;
                    let t = if ms < stay as f32 { (ms, None) } else { (stay as f32, Some(ms - stay as f32)) };
                    paint(&mut pm, i, Some(t));
                    to.write_all(pm.data()).unwrap();
                }
                paint(&mut pm, i, None);
            }
        }
        drop(to);
        assert!(ffmpeg.wait().unwrap().success());
        println!("{}", out.display());
        if std::env::var_os("GIF").is_some() {
            let gif = dir.join("movie.gif");
            let how = "fps=30,scale=720:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=32[p];[b][p]paletteuse=dither=none";
            assert!(command("ffmpeg").args(["-y", "-loglevel", "error", "-i"]).arg(&out).args(["-vf", how]).arg(&gif).status().unwrap().success());
            println!("{}", gif.display());
        }
    });
}
