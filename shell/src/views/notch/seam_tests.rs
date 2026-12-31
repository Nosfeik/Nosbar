//! The bar and what hangs from it are two surfaces, and one black shape on
//! screen: both are painted here into one picture at every moment of opening,
//! closing and going from one menu to another, at every scale. What shows of
//! the wallpaper where they meet is a failure.

use std::time::{Duration, Instant};

use super::side_tests::{app, crowd, done, settings};
use super::{Page, Pop, BAR, NOTCH, POP};
use crate::theme::ColorStyle;
use crate::ui::scale::Scale;
use crate::ui::shape::Drawn;
use crate::ui::{self, transition, tween, App, Screen};
use crate::views::{left_dock, left_reserved, BarPos, ShellApp};

/// What is open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Open {
    Nothing,
    Pop(Pop),
    Page(Page),
    /// With a click on its icon.
    Icon(Page),
}

/// A screen with its bar and what is open, in physical pixels.
struct Scene {
    app: ShellApp,
    screen: Screen,
    scale: Scale,
    stage: ui::Stage,
    t0: Instant,
    /// How long after the bar (or before) the panel is: they are two surfaces,
    /// and nothing says that both are shown in the same frame.
    late: i64,
    /// The panel that opened or closed last.
    window: &'static str,
}

/// One moment of it: how much each pixel covers the wallpaper.
struct Shot {
    w: usize,
    h: usize,
    alpha: Vec<u8>,
    drawn: Option<Drawn>,
}

impl Scene {
    fn new(pos: BarPos, screen: Screen, scale: f32, icons: usize) -> Self {
        // (The hour is the one of the topic: a real one may go by meanwhile.)
        settings(ColorStyle::Nosbar, &[("bar.position", pos.as_str())]);
        let mut app = app(pos, icons);
        crowd(&mut app, "uc");
        app.st.screen = screen;
        for w in [pos.window(), BAR, NOTCH, POP] {
            tween::forget(w);
        }
        Self { app, screen, scale: Scale::output(scale), stage: ui::Stage::boxes(), t0: Instant::now(), late: 0, window: POP }
    }

    fn bar(&self) -> &'static str {
        if self.app.st.pos == BarPos::Top { BAR } else { self.app.st.pos.window() }
    }

    fn go(&mut self, to: Open, ms: i64) {
        let st = &mut self.app.st;
        let was = self.window;
        match to {
            Open::Nothing => {}
            Open::Pop(p) => (st.notch.pop, self.window) = (Some(p), POP),
            Open::Page(p) | Open::Icon(p) => {
                (st.notch.page, st.notch.frame.icon, self.window) = (Some(p), matches!(to, Open::Icon(_)), NOTCH);
            }
        }
        st.open.clear();
        if to == Open::Nothing {
            self.stage.close(self.at(ms));
            return;
        }
        st.open.insert(self.window);
        if was != self.window {
            self.stage = ui::Stage::boxes();
        }
        transition::set_now(Some(self.at(ms)));
        let el = ui::scale::viewing(self.scale, || App::view(&self.app, self.window, self.screen));
        self.stage.view(self.window, el, self.screen, self.scale, self.at(ms));
    }

    fn at(&self, ms: i64) -> Instant {
        self.t0 + Duration::from_millis((ms + 1000) as u64)
    }

    /// Both at `ms`, one over the other.
    fn shot(&mut self, ms: i64) -> Shot {
        transition::set_now(Some(self.at(ms)));
        let (pos, Screen { width, height }) = (self.app.st.pos, self.screen);
        let on = if pos == BarPos::Top { Screen { width, height: super::ZONE as u32 } } else { Screen { width: left_dock() as u32, height } };
        let el = ui::scale::viewing(self.scale, || App::view(&self.app, self.bar(), self.screen));
        let bar = ui::render_pixmap_scaled(el, on.width, on.height, self.scale).unwrap();
        let (w, h) = (self.scale.px(width as f32) as usize, self.scale.px(height as f32) as usize);
        let x0 = if pos == BarPos::Right { w - bar.width() as usize } else { 0 };
        let mut alpha = vec![0u8; w * h];
        for (y, row) in bar.pixels().chunks_exact(bar.width() as usize).enumerate() {
            for (x, px) in row.iter().enumerate() {
                alpha[y * w + x0 + x] = px.alpha();
            }
        }
        // The one that is behind still shows what it was, not what it will be.
        self.stage.frame(self.screen, self.scale, false, self.at(ms + self.late));
        let mut drawn = None;
        if let Some((area, px, d)) = self.stage.shown(self.window) {
            let wide = (area.x1 - area.x0) as usize;
            for (y, row) in (area.y0..).zip(px.chunks_exact(wide)) {
                for (x, c) in (area.x0..).zip(row) {
                    if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                        let (over, at) = ((c >> 24) as u8, y as usize * w + x as usize);
                        alpha[at] = over.saturating_add((u32::from(alpha[at]) * u32::from(255 - over) / 255) as u8);
                    }
                }
            }
            drawn = Some(d);
        }
        Shot { w, h, alpha, drawn }
    }

    /// What is wrong with a moment of it, if anything: `more` px of the straight
    /// edge of the bar have to be there past the joints.
    fn seam(&self, shot: &Shot, more: f32) -> Option<String> {
        let d = shot.drawn?;
        let o = d.outline;
        let top = self.app.st.pos == BarPos::Top;
        let zone = self.scale.px(if top { super::ZONE } else { left_reserved() }) as usize;
        // Along the bar and across it, from the edge of the screen.
        let long = if top { shot.w } else { shot.h };
        let at = |along: usize, deep: usize| match self.app.st.pos {
            BarPos::Top => shot.alpha[deep * shot.w + along],
            BarPos::Left => shot.alpha[along * shot.w + deep],
            _ => shot.alpha[along * shot.w + shot.w - 1 - deep],
        };
        let (a, b) = if top { (o.x0, o.x1) } else { (o.y0, o.y1) };
        let deep = if top { o.y1 - o.y0 } else { o.x1 - o.x0 };
        if deep < 1.0 {
            return None;
        }
        // One that comes out of the notch hangs from the bar only on its shelves.
        let from_notch = top && o.y0 == 0.0;
        let ends = [(a, -1.0, o.shelf[0]), (b, 1.0, o.shelf[1])];
        let inside = |v: f32| (v.max(0.0).round() as usize).min(long);
        let mut parts = Vec::new();
        if !from_notch {
            let joint = o.joint.min(deep) + self.scale.px(more);
            parts.push((inside(a - joint), inside(b + joint)));
        } else {
            for (end, out, shelf) in ends {
                // (As deep as the bar it is the closed notch, and nothing hangs.)
                if shelf > 0.0 && deep - shelf >= 1.0 {
                    let to = end + out * (o.joint + self.scale.px(more));
                    parts.push((inside(end.min(to)), inside(end.max(to))));
                }
            }
        }
        for (from, to) in parts {
            for along in from..to {
                // Only black up to the edge of the bar, and past it in the box.
                let bare = (0..zone).find(|deep| at(along, *deep) < 255);
                if let Some(deep) = bare {
                    return Some(format!("{along} of {from}..{to}, {deep} px from the edge of the screen: {} of {:?}", at(along, deep), o));
                }
            }
        }
        // The box itself, whole: nothing between the bar and what is in it.
        let (from, to, r) = (inside(a.ceil()), inside(b.floor()), o.r.ceil() as usize + 1);
        // (Where the closed notch still shows through, the edges of the two are a
        // part of a pixel apart.)
        let least = if from_notch { 200 } else { 255 };
        let through = (from + r..to.saturating_sub(r)).find_map(|along| (0..deep.floor() as usize - 1 + if from_notch { 0 } else { zone }).find(|deep| at(along, *deep) < least).map(|deep| (along, deep)));
        through.map(|(along, deep)| format!("a hole in the box at {along}, {deep}, {}: {:?} {o:?}", at(along, deep), hole_of(&d)))
    }

    fn end(self) {
        transition::set_now(None);
        done();
    }
}

fn hole_of(d: &Drawn) -> Option<(f32, f32, f32)> {
    d.hole.map(|(o, cover)| (o.x0, o.x1, cover))
}

const SCALES: [f32; 6] = [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 5.0 / 3.0];
const LAPTOP: Screen = Screen { width: 1920, height: 1200 };

/// Every step from one to another: open, change, close.
fn walk(s: &mut Scene, way: &[(Open, i64)], step: i64, mut look: impl FnMut(&Scene, &Shot, Open, i64)) {
    let mut start = 0;
    s.shot(-500);
    for (to, long) in way {
        s.go(*to, start);
        // A new panel is there once it is mapped; the bar never waits for it.
        for ms in (0..*long).step_by(step as usize) {
            let shot = s.shot(start + ms);
            look(s, &shot, *to, ms);
        }
        start += long;
    }
}

#[test]
fn no_wallpaper_between_the_bar_and_its_menus() {
    let full = transition::motion() == transition::Motion::Full;
    for pos in [BarPos::Left, BarPos::Right, BarPos::Top] {
        for (i, scale) in SCALES.into_iter().enumerate() {
            let mut s = Scene::new(pos, LAPTOP, scale, 3);
            let way = [
                (Open::Pop(Pop::Battery), 320),
                (Open::Pop(Pop::Presets), 320),
                (Open::Pop(Pop::Clock), 110),
                (Open::Pop(Pop::Battery), 110),
                (Open::Nothing, 60),
                (Open::Pop(Pop::Updates), 320),
                (Open::Nothing, 400),
                (Open::Icon(Page::Power), 320),
                (Open::Page(Page::Widgets), 320),
                (Open::Nothing, 400),
            ];
            walk(&mut s, &way, if i % 2 == 0 { 8 } else { 12 }, |s, shot, to, ms| {
                // Closed at last: what shows of it is on its island.
                let odd = s.seam(shot, 2.0);
                assert!(odd.is_none() || !full, "{pos:?} x{scale:.2} {to:?} at {ms} ms: {}", odd.unwrap());
            });
            assert!(!tween::moving(s.bar()), "nothing is left to do");
            s.end();
        }
    }
}

/// With the line around the bar (`contour`) they are as black where they meet,
/// and what opens has the same line at every moment: it doesn't end at a joint.
#[test]
fn its_line_does_not_cut_the_joint() {
    let full = transition::motion() == transition::Motion::Full;
    for pos in [BarPos::Left, BarPos::Right, BarPos::Top] {
        for scale in [1.0, 1.25, 4.0 / 3.0] {
            let mut s = Scene::new(pos, LAPTOP, scale, 3);
            settings(ColorStyle::Nosbar, &[("bar.position", pos.as_str()), ("notch.outline", "always")]);
            let line = super::contour::around(1.0)[0].color.a;
            let way = [(Open::Pop(Pop::Battery), 320), (Open::Pop(Pop::Presets), 320), (Open::Nothing, 400), (Open::Page(Page::Widgets), 320), (Open::Nothing, 400)];
            walk(&mut s, &way, 12, |s, shot, to, ms| {
                let odd = s.seam(shot, 2.0);
                assert!(odd.is_none() || !full, "{pos:?} x{scale:.2} {to:?} at {ms} ms: {}", odd.unwrap());
                if let Some(d) = shot.drawn {
                    assert!(d.look.ring.0 > 0.0 && d.look.ring.1.a == line, "{pos:?} x{scale:.2} {to:?} at {ms} ms: {:?}", d.look);
                }
            });
            s.end();
        }
    }
}

/// They are two surfaces: with one of them a frame of 60 Hz ahead of the other,
/// or behind, there is still black behind the joints. Going from a menu to
/// another it may be that much less than the whole reach.
#[test]
fn a_frame_apart_nothing_shows() {
    if transition::motion() != transition::Motion::Full {
        return;
    }
    for pos in [BarPos::Left, BarPos::Top] {
        for late in [-16, -8, 8, 16] {
            let mut s = Scene::new(pos, LAPTOP, 4.0 / 3.0, 3);
            s.late = late;
            let way = [(Open::Pop(Pop::Battery), 320), (Open::Nothing, 400), (Open::Page(Page::Widgets), 320), (Open::Nothing, 400)];
            walk(&mut s, &way, 8, |s, shot, to, ms| {
                let odd = s.seam(shot, 0.0);
                assert!(odd.is_none(), "{pos:?} {late} ms: {to:?} at {ms} ms: {}", odd.unwrap());
            });
            s.end();
        }
    }
}

/// What comes out of the notch far from both islands fills nothing: the bar
/// stays as it was past the box, all the way.
#[test]
fn far_from_the_islands_nothing_is_filled() {
    for page in [Page::Tools, Page::Emoji, Page::Launcher] {
        let mut s = Scene::new(BarPos::Top, LAPTOP, 1.25, 0);
        let line = |shot: &Shot| (0..shot.w).map(|x| shot.alpha[50 * shot.w + x] == 255).collect::<Vec<_>>();
        let rest = line(&s.shot(-500));
        walk(&mut s, &[(Open::Page(page), 320), (Open::Nothing, 190)], 8, |_, shot, to, ms| {
            let o = shot.drawn.unwrap().outline;
            assert_eq!(o.shelf, [0.0; 2]);
            let odd = line(shot).iter().zip(&rest).enumerate().find(|(x, (now, was))| now != was && ((*x as f32) < o.x0 - 1.0 || *x as f32 > o.x1 + 1.0)).map(|(x, _)| x);
            assert!(odd.is_none(), "{page:?} {to:?} at {ms} ms: {odd:?} by {o:?}");
        });
        s.end();
    }
}

/// With nothing open the bar is what it was before anything opened, byte for
/// byte, and what is far from a menu doesn't change with it.
#[test]
fn the_bar_is_the_same_once_all_is_closed() {
    for pos in [BarPos::Left, BarPos::Right, BarPos::Top] {
        let mut s = Scene::new(pos, LAPTOP, 4.0 / 3.0, 3);
        let bytes = |s: &Scene, ms: i64| {
            transition::set_now(Some(s.at(ms)));
            let el = ui::scale::viewing(s.scale, || App::view(&s.app, s.bar(), s.screen));
            let (w, h) = if pos == BarPos::Top { (1920, 44) } else { (left_dock() as u32, 1200) };
            ui::render_pixmap_scaled(el, w, h, s.scale).unwrap().take()
        };
        let rest = bytes(&s, -500);
        let mut start = 0;
        for to in [Open::Pop(Pop::Battery), Open::Pop(Pop::Presets), Open::Page(Page::Widgets), Open::Icon(Page::Tools)] {
            s.go(to, start);
            bytes(&s, start);
            assert!(bytes(&s, start + 400) != rest, "{pos:?} {to:?} fills nothing");
            s.go(Open::Nothing, start + 400);
            for ms in 0..60 {
                bytes(&s, start + 400 + ms * 10);
            }
            let now = bytes(&s, start + 1000);
            let wide = s.scale.px(if pos == BarPos::Top { 1920.0 } else { left_dock() }) as usize * 4;
            let odd: Vec<_> = now.iter().zip(&rest).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| (i % wide / 4, i / wide)).collect();
            assert!(odd.is_empty(), "{pos:?} after {to:?}: {} px, from {:?} to {:?}", odd.len(), odd[0], odd[odd.len() - 1]);
            assert!(!tween::moving(s.bar()), "{pos:?} after {to:?}");
            start += 1200;
        }
        s.end();
    }
}

/// Pictures of it, to look at: `NOSBAR_SEAMS` is where they go.
#[test]
#[ignore = "writes pictures"]
fn seams_to_look_at() {
    let to = std::path::PathBuf::from(std::env::var("NOSBAR_SEAMS").expect("a folder"));
    for (pos, open) in [(BarPos::Left, Open::Pop(Pop::Battery)), (BarPos::Left, Open::Page(Page::Widgets)), (BarPos::Top, Open::Page(Page::Widgets)), (BarPos::Top, Open::Pop(Pop::Battery))] {
        let mut s = Scene::new(pos, LAPTOP, 1.25, 3);
        s.shot(-500);
        for (start, what) in [(0, open), (400, Open::Nothing)] {
            s.go(what, start);
            for ms in [0, 16, 32, 48, 80, 120, 180, 240, 300] {
                let shot = s.shot(start + ms);
                let mut png = tiny_skia::Pixmap::new(shot.w as u32, shot.h as u32).unwrap();
                for (px, a) in png.pixels_mut().iter_mut().zip(&shot.alpha) {
                    let back = |c: u32| ((c * u32::from(255 - a)) / 255) as u8;
                    *px = tiny_skia::PremultipliedColorU8::from_rgba(back(205), back(20), back(50), 255).unwrap();
                }
                let name = format!("{}-{}-{:03}.png", pos.as_str(), match open { Open::Pop(_) => "pop", _ => "dash" }, start + ms);
                png.save_png(to.join(name)).unwrap();
            }
        }
        s.end();
    }
}

// ---------------------------------------------------------------- in glass

/// Something with shapes and colors behind, or a flat one.
fn behind(scale: f32, (w, h): (usize, usize)) -> (Vec<u32>, std::sync::Arc<ui::glass::Behind>) {
    let mut px = vec![0u32; w * h];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let (a, b) = ((x / 90 + y / 70) % 3, ((x * x / 900 + y * y / 700) / 9) % 2);
        let c = match (a, b) {
            (0, 0) => [240u8, 150, 40],
            (0, _) => [30, 60, 150],
            (1, 0) => [250, 250, 245],
            (1, _) => [20, 90, 50],
            (_, 0) => [10, 12, 20],
            _ => [200, 40, 60],
        };
        *p = u32::from_le_bytes([c[0], c[1], c[2], 255]);
    }
    if let Ok(paper) = std::env::var("NOSBAR_PAPER_FILE") {
        let img = image::open(paper).unwrap().to_rgba8();
        for (i, p) in px.iter_mut().enumerate() {
            let c = img.get_pixel(((i % w) as u32).min(img.width() - 1), ((i / w) as u32).min(img.height() - 1));
            *p = u32::from_le_bytes([c[0], c[1], c[2], 255]);
        }
    }
    let all = ui::glass::Behind::of(&px, (w, h), (0, 0), scale, &ui::glass::Recipe::now().unwrap(), None);
    (px, std::sync::Arc::new(all))
}

/// The window of the bar is no more than this deep.
pub(super) fn of_its_window(bar: &mut tiny_skia::Pixmap, pos: BarPos, scale: Scale) {
    let (w, h) = (bar.width() as usize, bar.height() as usize);
    let deep = scale.px(if pos == BarPos::Top { super::ZONE + super::GLASS_SHADOW } else { left_dock() }) as usize;
    for y in 0..h {
        let gone = match pos {
            BarPos::Top => if y < deep { 0..0 } else { 0..w },
            BarPos::Left => deep..w,
            _ => 0..w - deep,
        };
        bar.data_mut()[(y * w + gone.start) * 4..(y * w + gone.end) * 4].fill(0);
    }
}

fn in_glass(t: crate::theme::Theme) {
    crate::theme::scoped(Some((t, ColorStyle::Nosbar)));
    crate::theme::scoped_palette(Some(crate::theme::Palette::Glass));
}

impl Scene {
    /// The bar and its menu in glass at `ms`, without what the menu says, over `paper`.
    fn wet(&mut self, ms: i64, paper: &[u32], behind: &std::sync::Arc<ui::glass::Behind>) -> (tiny_skia::Pixmap, Option<Drawn>) {
        transition::set_now(Some(self.at(ms)));
        let (pos, Screen { width, height }) = (self.app.st.pos, self.screen);
        self.stage.frame(self.screen, self.scale, false, self.at(ms));
        let drawn = self.stage.shown(self.window).map(|s| s.2);
        let (w, h) = (self.scale.px(width as f32) as u32, self.scale.px(height as f32) as u32);
        let mut all = tiny_skia::Pixmap::new(w, h).unwrap();
        for (to, p) in all.data_mut().chunks_exact_mut(4).zip(paper) {
            to.copy_from_slice(&p.to_le_bytes());
        }
        let el = ui::scale::viewing(self.scale, || App::view(&self.app, self.bar(), self.screen));
        // The one of a side is laid out where it is on the screen.
        let el = if pos == BarPos::Top { el } else { el.halign(if pos == BarPos::Left { ui::Align::Start } else { ui::Align::End }).with(|s| s.width = Some(left_dock())) };
        ui::over_glass(Some((behind.clone(), self.scale.factor())));
        ui::beside(drawn.iter().map(|d| d.outline).collect());
        let mut bar = ui::render_pixmap_scaled(ui::overlay(vec![el]), width, height, self.scale).unwrap();
        of_its_window(&mut bar, pos, self.scale);
        ui::beside(Vec::new());
        ui::over_glass(None);
        let paint = tiny_skia::PixmapPaint::default();
        all.draw_pixmap(0, 0, bar.as_ref(), &paint, tiny_skia::Transform::identity(), None);
        if let Some(d) = &drawn {
            let mut menu = tiny_skia::Pixmap::new(w, h).unwrap();
            let on = ui::shape::Under { now: Some(behind), scale: self.scale.factor(), rgba: true, ..Default::default() };
            let clip = ui::shape::Px { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
            let px = menu.data_mut();
            d.paint_over(clip, &on, |y, x0, row| {
                for (x, p) in (x0..).zip(row) {
                    px[(y as usize * w as usize + x as usize) * 4..][..4].copy_from_slice(&p.to_le_bytes());
                }
            });
            all.draw_pixmap(0, 0, menu.as_ref(), &paint, tiny_skia::Transform::identity(), None);
        }
        (all, drawn)
    }
}

/// In glass they are one body: along all of a menu, from its first moment to its last, there
/// is no line where its surface and the bar's meet.
#[test]
fn glass_has_no_seam_either() {
    use crate::theme::Theme;
    let full = transition::motion() == transition::Motion::Full;
    let mut wrong = Vec::new();
    for (pos, t) in [(BarPos::Top, Theme::Dark), (BarPos::Top, Theme::Light), (BarPos::Left, Theme::Dark), (BarPos::Right, Theme::Light)] {
        let mut s = Scene::new(pos, LAPTOP, 1.25, 3);
        in_glass(t);
        let (paper, glass) = behind(1.25, (2400, 1500));
        s.shot(-500);
        let mut start = 0;
        for (to, long) in [(Open::Pop(Pop::Battery), 440), (Open::Pop(Pop::Clock), 440), (Open::Nothing, 260)] {
            s.go(to, start);
            for ms in (0..long).step_by(20) {
                let (shot, drawn) = s.wet(start + ms, &paper, &glass);
                let Some(o) = drawn.map(|d| d.outline).filter(|o| (o.x1 - o.x0).min(o.y1 - o.y0) > 16.0) else { continue };
                // (Less deep than its rim, for three frames, what is by the bar is its lip.)
                let w = shot.width() as usize;
                let zone = s.scale.px(if pos == BarPos::Top { super::ZONE } else { left_reserved() }) as usize;
                let at = |along: usize, deep: usize| match pos {
                    BarPos::Top => shot.data()[(deep * w + along) * 4..][..3].to_vec(),
                    BarPos::Left => shot.data()[(along * w + deep) * 4..][..3].to_vec(),
                    _ => shot.data()[(along * w + w - 1 - deep) * 4..][..3].to_vec(),
                };
                let (a, b) = if pos == BarPos::Top { (o.x0, o.x1) } else { (o.y0, o.y1) };
                for along in a.ceil() as usize + 14..(b.floor() as usize).saturating_sub(14) {
                    let far = at(along, zone - 1).iter().zip(at(along, zone)).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
                    if far > 9 {
                        wrong.push(format!("{pos:?} {t:?} {to:?} at {ms} ms, {along} of {a:.0}..{b:.0}: {:?} and {:?}", at(along, zone - 1), at(along, zone)));
                        break;
                    }
                }
            }
            start += long;
        }
        crate::theme::scoped_palette(None);
        s.end();
    }
    assert!(wrong.is_empty() || !full, "{} moments:\n{}", wrong.len(), wrong.join("\n"));
}

/// The drop of a menu, moment by moment, to look at it: `NOSBAR_SEAMS` is where they go and
/// `NOSBAR_PAPER_FILE` what is behind.
#[test]
#[ignore = "writes pictures"]
fn drops_to_look_at() {
    use crate::theme::Theme;
    let to = std::path::PathBuf::from(std::env::var("NOSBAR_SEAMS").expect("a folder"));
    transition::set_motion(transition::Motion::Full);
    for (pos, t, name) in [(BarPos::Top, Theme::Dark, "dark"), (BarPos::Top, Theme::Light, "light"), (BarPos::Left, Theme::Dark, "dark"), (BarPos::Right, Theme::Light, "light")] {
        let screen = Screen { width: 2048, height: 1280 };
        let mut s = Scene::new(pos, screen, 1.25, 3);
        in_glass(t);
        let (paper, glass) = behind(1.25, (2560, 1600));
        s.shot(-500);
        let (mut start, mut cuts, mut area) = (0, Vec::new(), [f32::MAX, f32::MAX, 0.0f32, 0.0f32]);
        for (what, moments) in [
            (Open::Pop(Pop::Battery), vec![4, 16, 32, 50, 70, 100, 140, 190, 260, 440]),
            (Open::Pop(Pop::Clock), vec![16, 40, 80, 140, 440]),
            (Open::Nothing, vec![8, 30, 60, 90, 120, 160, 200, 260]),
        ] {
            s.go(what, start);
            for ms in &moments {
                let (shot, d) = s.wet(start + ms, &paper, &glass);
                if let Some(o) = d.map(|d| d.outline) {
                    area = [area[0].min(o.x0), area[1].min(o.y0), area[2].max(o.x1), area[3].max(o.y1)];
                }
                cuts.push(shot);
            }
            start += moments.last().unwrap();
        }
        let m = 70.0;
        let (x0, y0) = ((area[0] - m).max(0.0) as i32, if pos == BarPos::Top { 0 } else { (area[1] - m).max(0.0) as i32 });
        let (x0, x1) = match pos { BarPos::Left => (0, (area[2] + m) as i32), BarPos::Right => (x0, 2560), _ => (x0, (area[2] + m).min(2560.0) as i32) };
        let (w, h) = ((x1 - x0) as u32, ((area[3] + m).min(1600.0) as i32 - y0) as u32);
        let cols = (2400 / (w + 6)).max(1);
        let mut sheet = tiny_skia::Pixmap::new(cols * (w + 6), (cuts.len() as u32).div_ceil(cols) * (h + 6)).unwrap();
        for (i, cut) in cuts.iter().enumerate() {
            let (c, r) = (i as u32 % cols, i as u32 / cols);
            let mut one = tiny_skia::Pixmap::new(w, h).unwrap();
            one.draw_pixmap(-x0, -y0, cut.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            sheet.draw_pixmap((c * (w + 6)) as i32, (r * (h + 6)) as i32, one.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        sheet.save_png(to.join(format!("drop-{}-{name}.png", pos.as_str()))).unwrap();
        crate::theme::scoped_palette(None);
        s.end();
    }
}
