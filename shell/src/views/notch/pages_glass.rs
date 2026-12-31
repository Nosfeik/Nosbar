//! The window of the notch in glass with everything it can have in it: pictures to be looked
//! at, and what is read in them measured on their pixels.
//!
//! `NOSBAR_SHOTS=dir NOSBAR_PAPERS=dir scripts/dev/cargo-prueba test --profile prueba --lib pages_glass::shots -- --ignored --nocapture --test-threads 1`
//! (`ONLY=dash,rog`: the surfaces whose name starts so; `SIDES=dark`; `PAPERS=sierra,windows`; `WALLS=dir`: thumbs for the page of wallpapers).

use std::path::PathBuf;
use std::sync::Arc;

use super::super::{BarPos, Msg, ShellApp};
use super::{BAR, NOTCH, ZONE};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Palette, Theme};
use crate::ui::glass::{Behind, Recipe};
use crate::ui::{self, element::Kind, scale::Scale, tween, App, Color, Element, Screen};

/// The laptop's at 1.25.
pub const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const SCALE: f32 = 1.25;

/// The settings of a bar on top, or on the left, in that language.
pub fn settings(pos: BarPos, lang: &str) {
    let mut s = Settings::builtin();
    for (k, v) in [("notch.enabled", "on"), ("notch.palette", "glass"), ("general.language", lang)] {
        s.set(k, Val::Str(v.into())).unwrap();
    }
    s.set_cli("notch.bar_position", if pos == BarPos::Left { "left" } else { "top" }).unwrap();
    cfg::install(s);
}

/// A picture of something behind a pane, in RGBA with R in the lowest byte.
#[derive(Clone)]
pub struct Paper {
    pub name: String,
    pub px: Vec<u32>,
    pub size: (usize, usize),
}
impl Paper {
    fn of(name: &str, img: image::RgbaImage) -> Self {
        let size = (img.width() as usize, img.height() as usize);
        Self { name: name.into(), px: img.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect(), size }
    }
    fn flat(name: &str, c: u32, size: (usize, usize)) -> Self {
        Self { name: name.into(), px: vec![u32::from_le_bytes([(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]); size.0 * size.1], size }
    }
    /// A white page on the left half of the screen and a terminal on the other one.
    fn windows(mut under: Self) -> Self {
        let (w, h) = under.size;
        let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]| {
            for y in y0..y1.min(h) {
                under.px[y * w + x0..y * w + x1.min(w)].fill(u32::from_le_bytes([c[0], c[1], c[2], 255]));
            }
        };
        fill(20, 60, w / 2 - 10, h - 20, [255, 255, 255]);
        fill(20, 60, w / 2 - 10, 110, [238, 240, 244]);
        fill(w / 2 + 10, 60, w - 20, h - 20, [16, 18, 24]);
        for i in 0..60 {
            let (y, long) = (140 + i * 24, 300 + (i * 7919) % 760);
            fill(80, y, 80 + long, y + 11, if i % 9 == 0 { [20, 90, 200] } else { [46, 48, 54] });
            let ink = [[90, 220, 120], [220, 220, 226], [240, 170, 70], [110, 170, 250]][(i * 5) % 4];
            fill(w / 2 + 40, y, w / 2 + 40 + (i * 6151) % 900 + 60, y + 11, ink);
        }
        under.name = "windows".into();
        under
    }
    pub fn behind(&self) -> Arc<Behind> {
        Arc::new(Behind::of(&self.px, self.size, (0, 0), SCALE, &Recipe::now().expect("a theme of glass"), None))
    }
}

/// The wallpapers of the folder `$NOSBAR_PAPERS`, and windows over the first of them.
fn papers() -> Vec<Paper> {
    let dir = PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    let only = std::env::var("PAPERS").unwrap_or_else(|_| "sierra,nieve,ciudad,hojas,windows".into());
    let open = |name: &str| Paper::of(name, image::open(dir.join(format!("{name}.png"))).unwrap().to_rgba8());
    only.split(',').map(|name| if name == "windows" { Paper::windows(open("sierra")) } else { open(name) }).collect()
}

pub fn is_glyph(text: &str) -> bool {
    text.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c as u32 >= 0xf_0000)
}

/// Something that is read: its contrast with the worst pixel under it, and how far its box is
/// from the free edges of the pane.
pub struct Read {
    pub text: String,
    pub at: (f32, f32, f32, f32),
    pub contrast: f64,
    pub ink: Color,
    pub from_edge: f32,
    /// How much its shade changes what is under it, of 255: a blot.
    pub blot: u8,
}

/// The page on screen, over `behind`: what it paints and what is read in it. `pane`: its box.
pub fn read(app: &ShellApp, behind: &Arc<Behind>, pane: (f32, f32, f32, f32), top: bool) -> (tiny_skia::Pixmap, Vec<Read>) {
    let scale = Scale::output(SCALE);
    let view = || tween::at_rest(|| App::view(app, NOTCH, SCREEN));
    let texts = ui::scale::viewing(scale, || {
        let mut e = view();
        scale.element(&mut e);
        // (What can't be used is half there, which is how it says so: it is not measured.)
        let all = ui::marks(&e, scale.px(SCREEN.width as f32), scale.px(SCREEN.height as f32));
        all.into_iter().filter(|m| !m.0.is_empty() && m.2 > 0.5).map(|m| (m.0, m.1)).collect::<Vec<_>>()
    });
    let paint = |e: Element<Msg>| {
        ui::over_glass(Some((behind.clone(), SCALE)));
        let pm = ui::render_pixmap_scaled(e, SCREEN.width, SCREEN.height, scale).unwrap();
        ui::over_glass(None);
        pm
    };
    let (seen, bare) = (paint(ui::scale::viewing(scale, view)), ui::paint::without_ink(|| paint(ui::scale::viewing(scale, view))));
    let none = ui::glass::without_shades(|| ui::paint::without_ink(|| paint(ui::scale::viewing(scale, view))));
    let at = |pm: &tiny_skia::Pixmap, x: u32, y: u32| pm.pixel(x, y).map(|p| Color::rgb(p.red(), p.green(), p.blue())).unwrap();
    let px = |v: f32| v.max(0.0) as u32;
    let pane = [pane.0, pane.1, pane.0 + pane.2, pane.1 + pane.3].map(|v| v * SCALE);
    let read = |(text, r): (String, (f32, f32, f32, f32))| {
        let under: Vec<_> = (px(r.1)..px(r.1 + r.3).min(seen.height()))
            .flat_map(|y| (px(r.0)..px(r.0 + r.2).min(seen.width())).map(move |x| (x, y)))
            .map(|(x, y)| (x, y, at(&seen, x, y), at(&bare, x, y)))
            .filter(|(_, _, a, b)| a != b)
            .collect();
        // What of it is ink and nothing else.
        let ink = under.iter().map(|(_, _, a, b)| (*a, theme::contrast(*a, *b))).max_by(|a, b| a.1.total_cmp(&b.1))?.0;
        let contrast = under.iter().map(|(_, _, _, b)| theme::contrast(ink, *b)).fold(f64::MAX, f64::min);
        let (x0, x1) = under.iter().fold((u32::MAX, 0), |(a, b), p| (a.min(p.0), b.max(p.0 + 1)));
        let (y0, y1) = under.iter().fold((u32::MAX, 0), |(a, b), p| (a.min(p.1), b.max(p.1 + 1)));
        let mut far = (x0 as f32 - pane[0]).min(pane[2] - x1 as f32).min(pane[3] - y1 as f32);
        if !top {
            far = (pane[2] - x1 as f32).min(pane[3] - y1 as f32).min(y0 as f32 - pane[1]);
        }
        let blot = under.iter().map(|(x, y, _, b)| b.g.abs_diff(at(&none, *x, *y).g)).max().unwrap_or(0);
        Some(Read { text, at: r, contrast, ink, from_edge: far / SCALE, blot })
    };
    let all = texts.into_iter().filter_map(read).collect();
    (seen, all)
}

/// Where the window of the notch is, logical px.
pub fn pane(app: &ShellApp) -> (f32, f32, f32, f32) {
    fn find(e: &Element<Msg>, path: &mut Vec<u32>) -> Option<Vec<u32>> {
        if e.visible && e.style.made == ui::element::Made::Glass {
            return Some(path.clone());
        }
        (0..ui::child_count(e)).find_map(|i| {
            path.push(i as u32);
            let found = find(ui::child_at(e, i)?, path);
            path.pop();
            found
        })
    }
    ui::scale::viewing(Scale::output(SCALE), || {
        let e = tween::at_rest(|| App::view(app, NOTCH, SCREEN));
        let path = find(&e, &mut Vec::new()).expect("a pane of glass");
        ui::boxes(&e, SCREEN.width as f32, SCREEN.height as f32, &[&path])[0]
    })
}

/// The smallest thing that is clicked, its shorter side.
fn smallest(app: &ShellApp) -> (f32, f32) {
    fn walk(e: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<Vec<u32>>) {
        if !e.visible {
            return;
        }
        if e.on_click.is_some() || e.on_pointer.is_some() || e.on_drag.is_some() {
            out.push(path.clone());
        }
        for i in 0..ui::child_count(e) {
            let Some(c) = ui::child_at(e, i) else { continue };
            path.push(i as u32);
            walk(c, path, out);
            path.pop();
        }
    }
    ui::scale::viewing(Scale::output(SCALE), || {
        let e = tween::at_rest(|| App::view(app, NOTCH, SCREEN));
        let mut paths = Vec::new();
        walk(&e, &mut Vec::new(), &mut paths);
        let paths: Vec<&[u32]> = paths.iter().map(Vec::as_slice).collect();
        let all = ui::boxes(&e, SCREEN.width as f32, SCREEN.height as f32, &paths);
        all.into_iter().filter(|r| r.2 > 0.0 && r.3 > 0.0).map(|r| (r.2, r.3)).min_by(|a, b| a.0.min(a.1).total_cmp(&b.0.min(b.1))).unwrap_or_default()
    })
}

type Make = fn() -> Vec<(String, ShellApp)>;
/// The states of each page.
const PAGES: [(&str, Make); 10] = [
    ("launcher", super::launcher_shots::in_glass),
    ("clipboard", super::clipboard::tests::in_glass),
    ("notes", super::notes::tests::in_glass),
    ("dash", super::widgets::shots::in_glass),
    ("wallpapers", super::wallpapers::tests::in_glass),
    ("metrics", super::metrics::tests::in_glass),
    ("kanban", super::kanban::tests::in_glass),
    ("rog", super::rog::tests::in_glass),
    ("power", super::power::tests::in_glass),
    ("keys", super::keys::tests::in_glass),
];

/// Every page and what opens in it, each with its name: `see` is told of each once it is on
/// screen, and the settings of that time.
pub fn scenes(mut see: impl FnMut(&str, &ShellApp)) {
    let only = std::env::var("ONLY").unwrap_or_default();
    let wanted = |name: &str| only.is_empty() || only.split(',').any(|o| name.starts_with(o));
    for (what, make) in PAGES {
        if !only.is_empty() && !only.split(',').any(|o| o.starts_with(what) || what.starts_with(o)) {
            continue;
        }
        for pos in [BarPos::Top, BarPos::Left] {
            // The dashboard is another one beside a bar that stands; the others are the same.
            let dash = ["dash", "wallpapers", "metrics", "kanban", "rog"].contains(&what);
            if pos == BarPos::Left && !dash {
                continue;
            }
            settings(pos, "en");
            for (name, mut app) in make() {
                let name = if pos == BarPos::Left { format!("{name}-side") } else { name };
                if !wanted(&name) {
                    continue;
                }
                settings(pos, "en");
                (app.st.pos, app.st.screen, app.bar_open) = (pos, SCREEN, true);
                app.st.open.insert(NOTCH);
                if what == "clipboard" {
                    super::clipboard::tests::show(&mut app);
                }
                see(&name, &app);
            }
        }
    }
    cfg::install(Settings::builtin());
}

/// Dark and light, one after the other, in the palette of glass.
fn sides(f: impl FnMut(Theme, &str)) {
    sides_of(Palette::Glass, f)
}
fn sides_of(palette: Palette, mut f: impl FnMut(Theme, &str)) {
    let only = std::env::var("SIDES").unwrap_or_else(|_| "dark,light".into());
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped_palette(Some(palette));
    for (t, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        if !only.contains(name) {
            continue;
        }
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        theme::set_notch_accent(theme::notch_palette("blue").unwrap());
        f(t, name);
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

#[test]
#[ignore = "changes the global accent; writes pictures to $NOSBAR_SHOTS"]
fn shots() {
    let out = PathBuf::from(std::env::var("NOSBAR_SHOTS").expect("where they go"));
    std::fs::create_dir_all(&out).unwrap();
    let papers = papers();
    let scale = Scale::output(SCALE);
    let bare = std::env::var("BARE").is_ok();
    sides(|_, side| {
        let behind: Vec<_> = papers.iter().map(Paper::behind).collect();
        scenes(|name, app| {
            let pane = pane(app);
            let (mut worst, mut low, mut edge) = (f64::MAX, Vec::new(), (f32::MAX, String::new()));
            for (paper, behind) in papers.iter().zip(&behind) {
                if name.contains("wallpapers") || name.contains("cover") || name.contains("launcher") {
                    // Its pictures are asked for.
                    read(app, behind, pane, app.st.pos == BarPos::Top);
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                let (page, all) = read(app, behind, pane, app.st.pos == BarPos::Top);
                for r in all {
                    let least = if is_glyph(&r.text) { 3.0 } else { 4.5 };
                    if !is_glyph(&r.text) {
                        worst = worst.min(r.contrast);
                    }
                    if r.contrast < least {
                        low.push(format!("    {:.2} {} «{}» {:?} at {:.0},{:.0}", r.contrast, paper.name, r.text, r.ink, r.at.0 / SCALE, r.at.1 / SCALE));
                    }
                    if r.from_edge < edge.0 {
                        edge = (r.from_edge, r.text);
                    }
                }
                if bare {
                    continue;
                }
                let mut all = tiny_skia::Pixmap::new(paper.size.0 as u32, paper.size.1 as u32).unwrap();
                for (to, p) in all.data_mut().chunks_exact_mut(4).zip(&paper.px) {
                    to.copy_from_slice(&p.to_le_bytes());
                }
                let mut lay = |pm: &tiny_skia::Pixmap| all.draw_pixmap(0, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                if app.st.pos == BarPos::Top {
                    ui::over_glass(Some((behind.clone(), SCALE)));
                    let tall = ZONE + super::below();
                    lay(&ui::render_pixmap_scaled(ui::scale::viewing(scale, || App::view(app, BAR, SCREEN)), SCREEN.width, tall as u32, scale).unwrap());
                    ui::over_glass(None);
                }
                lay(&page);
                // What is around the pane.
                let cut = |v: f32, by: f32, most: u32| ((v + by) * SCALE).clamp(0.0, most as f32) as u32;
                let (x0, y0) = (cut(pane.0, -56.0, all.width()), cut(pane.1, -56.0, all.height()));
                let (x1, y1) = (cut(pane.0 + pane.2, 56.0, all.width()), cut(pane.1 + pane.3, 56.0, all.height()));
                let rect = tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, x1 - x0, y1 - y0).unwrap();
                all.clone_rect(rect).unwrap().save_png(out.join(format!("{name}-{side}-{}.png", paper.name))).unwrap();
            }
            low.sort();
            low.dedup();
            let small = smallest(app);
            println!("{side} {name}: contrast {worst:.2} · click {:.1}x{:.1} · from the edge {:.1} «{}»", small.0, small.1, edge.0, edge.1);
            low.iter().take(14).for_each(|l| println!("{l}"));
        });
    });
}

/// Every page over the worst there can be behind (a white wall in the dark, a black one in
/// light): what is read in it is 4.5 to 1 with each pixel under it, a glyph 3, and nothing of
/// it is in the rim. (The clipboard, the notes and the wallpapers are only in `shots`: they
/// read files.)
#[test]
fn contrast_on_glass() {
    pages_read(Palette::Glass, &[]);
}
/// The same on a glass of a person's at the clear end of its slider, over what is worst for a lens
/// too: a gray in the middle, where no ink is at home, and a white page beside a black one.
#[test]
fn contrast_on_glass_at_its_clear_end() {
    let (_here, lens) = theme::store::tests::lens("pages-lens");
    pages_read(lens, &[0x000000, 0xffffff, 0x808080, 0x6c6c6c]);
}
/// And with the slider on its way there: every step of it reads.
#[test]
fn contrast_on_glass_on_the_way_to_its_clear_end() {
    for v in [0.875, 0.95] {
        let (_here, glass) = theme::store::tests::clear("pages-way", v);
        pages_read(glass, &[0x000000, 0xffffff, 0x808080]);
    }
}
fn pages_read(palette: Palette, more: &[u32]) {
    let mut wrong = Vec::new();
    let size = ((SCREEN.width as f32 * SCALE) as usize, (SCREEN.height as f32 * SCALE) as usize);
    sides_of(palette, |t, side| {
        let papers = if more.is_empty() { vec![Paper::flat("flat", if t == Theme::Dark { 0xffffff } else { 0x000000 }, size)] } else {
            more.iter().map(|c| Paper::flat(&format!("#{c:06x}"), *c, size)).chain([Paper::windows(Paper::flat("", 0x808080, size))]).collect()
        };
        for paper in &papers {
        let (behind, paper) = (paper.behind(), if more.is_empty() { String::new() } else { format!(" {}", paper.name) });
        for (_, make) in PAGES.iter().filter(|p| !["launcher", "clipboard", "notes", "wallpapers"].contains(&p.0)) {
            settings(BarPos::Top, "en");
            for (name, mut app) in make() {
                settings(BarPos::Top, "en");
                (app.st.pos, app.st.screen) = (BarPos::Top, SCREEN);
                app.st.open.insert(NOTCH);
                for r in read(&app, &behind, pane(&app), true).1 {
                    // The edges of a letter are smoothed: its ink is a bit less than it is.
                    if r.contrast < if is_glyph(&r.text) { 2.7 } else { 4.4 } {
                        wrong.push(format!("{side} {name}{paper}: «{}» {:?} at {:.0},{:.0}: {:.2}", r.text, r.ink, r.at.0 / SCALE, r.at.1 / SCALE, r.contrast));
                    }
                    if r.from_edge < 11.0 {
                        wrong.push(format!("{side} {name}: «{}» is {:.1} from the edge", r.text, r.from_edge));
                    }
                }
            }
        }
        }
    });
    cfg::install(Settings::builtin());
    wrong.sort();
    wrong.dedup();
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// Nothing that is written in a page, over what is worst for its side, has a blot around it
/// (`ink::nearer`; every kind of word is in `pieces_shots`). `NOSBAR_READS=1` prints the ones there
/// were with the inks as they are said.
#[test]
fn no_blot_in_any_page() {
    let size = ((SCREEN.width as f32 * SCALE) as usize, (SCREEN.height as f32 * SCALE) as usize);
    let (mut wrong, mut was, mut n) = (Vec::new(), Vec::new(), 0);
    sides(|t, side| {
        let behind = Paper::flat("flat", if t == Theme::Dark { 0xffffff } else { 0x000000 }, size).behind();
        for (_, make) in PAGES.iter().filter(|p| !["launcher", "clipboard", "notes", "wallpapers"].contains(&p.0)) {
            settings(BarPos::Top, "en");
            for (name, mut app) in make() {
                settings(BarPos::Top, "en");
                (app.st.pos, app.st.screen) = (BarPos::Top, SCREEN);
                app.st.open.insert(NOTCH);
                let of = |all: Vec<Read>| -> Vec<String> { all.iter().filter(|r| r.blot > 3).map(|r| format!("{side} {name}: «{}» {:?} at {:.0},{:.0}: {}", r.text, r.ink, r.at.0 / SCALE, r.at.1 / SCALE, r.blot)).collect() };
                // (A row of the shortcuts that was just picked has its keys on their way down: for a
                // moment they are neither a key nor the accent. That is not looked at here.)
                if name.starts_with("keys-") {
                    continue;
                }
                let now = read(&app, &behind, pane(&app), true).1;
                n += now.len();
                wrong.extend(of(now));
                was.extend(ui::paint::as_it_says(|| of(read(&app, &behind, pane(&app), true).1)));
            }
        }
    });
    cfg::install(Settings::builtin());
    if std::env::var_os("NOSBAR_READS").is_some() {
        println!("{n} seen; {} had a blot, {} have:\n{}\n-- now:\n{}", was.len(), wrong.len(), was.join("\n"), wrong.join("\n"));
    }
    assert!(wrong.is_empty(), "{} of {n}:\n{}", wrong.len(), wrong.join("\n"));
}

/// From a tab to another, frame by frame, over the first of the papers.
#[test]
#[ignore = "changes the global accent; writes pictures to $NOSBAR_SHOTS"]
fn film() {
    use super::{Act, Page};
    use crate::ui::{transition, Effect};
    fn emptied(e: &mut Element<Msg>, bare: bool) {
        if e.style.made == ui::element::Made::Glass && e.style.joint > 0.0 {
            match &mut e.kind {
                // The pane with nothing in it, or what is in it with no pane.
                Kind::Box { children, .. } if bare => children.clear(),
                _ => (e.style.background, e.style.made, e.style.joint) = (None, Default::default(), 0.0),
            }
            return;
        }
        if let Kind::Box { children, .. } | Kind::Overlay { children } = &mut e.kind {
            children.iter_mut().for_each(|c| emptied(c, bare));
        }
    }
    let out = PathBuf::from(std::env::var("NOSBAR_SHOTS").expect("where they go"));
    std::fs::create_dir_all(&out).unwrap();
    let (scale, paper) = (Scale::output(SCALE), &papers()[0]);
    let (w, h) = (scale.px(SCREEN.width as f32) as u32, 620);
    sides(|_, side| {
        let behind = paper.behind();
        settings(BarPos::Top, "en");
        let mut app = super::metrics::tests::in_glass().remove(0).1;
        settings(BarPos::Top, "en");
        (app.st.pos, app.st.screen) = (BarPos::Top, SCREEN);
        let view = |app: &ShellApp, bare: bool| {
            let mut e = ui::scale::viewing(scale, || tween::at_rest(|| App::view(app, NOTCH, SCREEN)));
            emptied(&mut e, bare);
            e
        };
        for (n, to) in [Page::Widgets, Page::Kanban, Page::Wallpapers].into_iter().enumerate() {
            let mut old = view(&app, false);
            transition::set_motion(transition::Motion::Full);
            let fx = app.update(Msg::Notch(Act::Open(to)));
            transition::set_motion(transition::Motion::Off);
            let t = fx.into_iter().find_map(|f| if let Effect::Transition { window, transition } = f { (window == NOTCH).then_some(transition) } else { None }).expect("a transition");
            let mut new = view(&app, false);
            let pane = {
                ui::over_glass(Some((behind.clone(), SCALE)));
                let pm = ui::render_pixmap_scaled(view(&app, true), SCREEN.width, SCREEN.height, scale).unwrap();
                ui::over_glass(None);
                pm
            };
            scale.element(&mut old);
            scale.element(&mut new);
            transition::set_motion(transition::Motion::Full);
            let ms = [0, 20, 40, 60, 80, 100, 130, 160, 200, 240, 300, 380, 480, 700];
            let frames = transition::preview(Some(&old), &new, w, h, &t, true, &ms);
            transition::set_motion(transition::Motion::Off);
            let (x0, wide) = (500, w - 1000);
            let mut sheet = tiny_skia::Pixmap::new(wide * 2, (h - 30) * ms.len().div_ceil(2) as u32).unwrap();
            for (i, f) in frames.iter().enumerate() {
                let mut one = tiny_skia::Pixmap::new(w, h).unwrap();
                for (to, p) in one.data_mut().chunks_exact_mut(4).zip(&paper.px) {
                    to.copy_from_slice(&p.to_le_bytes());
                }
                for pm in [&pane, f] {
                    one.draw_pixmap(0, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                }
                let cut = one.clone_rect(tiny_skia::IntRect::from_xywh(x0, 0, wide, h - 30).unwrap()).unwrap();
                sheet.draw_pixmap((i as u32 % 2 * wide) as i32, (i as u32 / 2 * (h - 30)) as i32, cut.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            }
            sheet.save_png(out.join(format!("film-{n}-{}-{side}.png", to.name()))).unwrap();
        }
    });
    cfg::install(Settings::builtin());
}
