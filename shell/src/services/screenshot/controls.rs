//! What begins a recording, by the selection it is of: the red dot, and the
//! way out beside it. The selection windows draw it (`pane`), so it is there
//! until they go, which is before anything is recorded.
//!
//! It is a piece of the menus (`views::notch::pieces`), drawn at the scale of
//! its monitor. Where it goes is in the overlay's pixels.

use std::rc::Rc;
use std::sync::Arc;

use tiny_skia::Pixmap;

use super::edit::Rgb;
use super::geom::Rect;
use super::pane::Sprite;
use crate::ui::glass::{Behind, Recipe};
use crate::ui::scale::{viewing, Scale};
use crate::ui::{self, Align, Color, Edges, Element, Radius};
use crate::views::notch::kit::{self as k, g};
use crate::views::notch::pieces::{self as p, size, Is, Over};
use crate::views::snip::Act;
use crate::views::{focus, Msg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Record,
    Close,
}

impl Button {
    const ALL: [Button; 2] = [Button::Record, Button::Close];

    /// Where Tab goes from `now`, the first time to the one that records.
    pub fn next(now: Option<Button>) -> Button {
        match now {
            Some(Button::Record) => Button::Close,
            _ => Button::Record,
        }
    }
}

/// The one under the pointer and the one the keyboard is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lit {
    pub over: Option<Button>,
    pub key: Option<Button>,
}

/// It records: wider than what is beside it.
const RECORD: f32 = 72.0;
const DOT: f32 = 20.0;
/// Around the box, for its shadow.
const SHADOW: f32 = 12.0;
/// From the selection, and from the edges of the screen.
const GAP: f32 = 12.0;

/// Its size with the shadow, logical.
fn canvas() -> (f32, f32) {
    let around = 2.0 * (size::AIR + size::LINE + SHADOW);
    (RECORD + size::BETWEEN + size::MAIN + around, size::MAIN + around)
}

/// On glass it is the button that is red, and its dot white: what is under a pane may be
/// anything, and a red dot on it had 1.2 to 1.
const RED: u32 = 0xc8102e;

fn view(lit: Lit) -> Element<Msg> {
    let glass = crate::theme::is_glass();
    let dot = || {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(DOT), Some(DOT));
            (s.radius, s.background) = (Radius::all(DOT / 2.0), Some(if glass { Color::hex(0xffffff) } else { k::red() }));
        })
    };
    let red = |over: bool| {
        let c = Color::hex(RED);
        k::geled(if over { c.mix(Color::hex(0xffffff), 0.12) } else { c })
    };
    let mut both = Button::ALL.map(|b| match b {
        Button::Record => p::faced(Over::Window, Is::Main, dot(), Msg::Snip(Act::Take)).key("snip_begin").with(|s| {
            s.width = Some(RECORD);
            if glass {
                s.fill(red(lit.over == Some(Button::Record)));
            }
        }),
        Button::Close => p::lesser(Over::Window, g::X, Msg::Snip(Act::Close)).key("snip_leave"),
    });
    for (b, e) in Button::ALL.into_iter().zip(&mut both) {
        // Nobody moves a pointer over a picture.
        if let Some(over) = e.hover.as_ref().filter(|_| lit.over == Some(b) && !(glass && b == Button::Record)) {
            e.style.background = over.background;
        }
    }
    let mut el = p::window(None, vec![ui::row(both.into()).spacing(size::BETWEEN)]).halign(Align::Center).valign(Align::Center).with(|s| s.padding = Edges::all(size::AIR));
    if let Some(i) = Button::ALL.iter().position(|b| lit.key == Some(*b)) {
        focus::light(&mut el, &[0, i as u32], k::accent(), k::text(), k::bg());
    }
    ui::overlay(vec![el])
}

/// The colors it wears: another theme while it is open draws it again.
fn worn() -> [Color; 3] {
    [k::bg(), k::red(), k::accent()]
}

/// The frozen screen of the monitor it is on, where that is, and the selection, which is the only
/// part with no veil.
#[derive(Clone)]
pub struct Seen {
    pub frame: Arc<Rgb>,
    pub at: Rect,
    pub sel: Rect,
}

impl Seen {
    fn same(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.frame, &o.frame) && (self.at, self.sel) == (o.at, o.sel)
    }

    /// What is behind the glass of a picture that is `to`.
    fn behind(&self, to: Rect, scale: f32) -> Option<Arc<Behind>> {
        let recipe = Recipe::now()?;
        let last = (self.frame.w.min(self.at.w as u32) as i32 - 1, self.frame.h.min(self.at.h as u32) as i32 - 1);
        if last.0 < 0 || last.1 < 0 {
            return None;
        }
        let px = |i: i32| {
            let (x, y) = (to.x + i % to.w, to.y + i / to.w);
            let i = ((y - self.at.y).clamp(0, last.1) as usize * self.frame.w as usize + (x - self.at.x).clamp(0, last.0) as usize) * 3;
            let keep = if self.sel.contains(x, y) { 255 } else { 255 - u32::from(super::pane::VEIL[3]) };
            let c = |j: usize| u32::from(self.frame.data[i + j]) * keep / 255;
            c(0) | c(1) << 8 | c(2) << 16 | 0xff00_0000
        };
        let all: Vec<u32> = (0..to.w * to.h).map(px).collect();
        Some(Arc::new(Behind::of(&all, (to.w as usize, to.h as usize), (0, 0), scale, &recipe, None)))
    }
}

/// Its picture at a scale, and where in it is what is pressed.
struct Face {
    lit: Lit,
    worn: [Color; 3],
    /// On glass: over what, and where.
    seen: Option<(Seen, Rect)>,
    pixels: Rc<Pixmap>,
}

/// What there is of it at a scale.
pub struct Controls {
    scale: f32,
    /// Of the box, and of each button, from the corner of the picture.
    window: Rect,
    buttons: [Rect; 2],
    face: Option<Face>,
}

impl Controls {
    pub fn new(scale: f32) -> Self {
        let paths: [&[u32]; 3] = [&[0], &[0, 0, 0], &[0, 0, 1]];
        let (w, h) = canvas();
        let boxes = viewing(Scale::output(scale), || ui::boxes(&view(Lit::default()), w, h, &paths));
        let px = |v: f32| (v * scale).round() as i32;
        let at = |i: usize| boxes.get(i).map_or(Rect::default(), |b| Rect::new(px(b.0), px(b.1), px(b.2), px(b.3)));
        Self { scale, window: at(0), buttons: [at(1), at(2)], face: None }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Where its box goes for the selection `sel` of `monitor`, whose first
    /// `top` pixels the capture bar covers, and `camera` its window.
    pub fn place(&self, sel: Rect, monitor: Rect, top: i32, camera: Option<Rect>) -> Rect {
        let gap = (GAP * self.scale).round() as i32;
        let size = (self.window.w, self.window.h);
        let at = beside(sel, size, gap, monitor, top);
        match camera.filter(|c| !c.intersect(at).is_empty()) {
            Some(c) => around(at, sel, c, gap, Rect::new(monitor.x, monitor.y + top, monitor.w, monitor.h - top)),
            None => at,
        }
    }

    /// What is under `p` with its box at `at`: all of a button is pressed.
    pub fn hit(&self, at: Rect, p: (i32, i32)) -> Option<Button> {
        let (x, y) = (p.0 - at.x + self.window.x, p.1 - at.y + self.window.y);
        Button::ALL.into_iter().zip(self.buttons).find(|(_, r)| r.contains(x, y)).map(|(b, _)| b)
    }

    /// Drawn again only when what is lit changes, or its colors, or what is behind its glass.
    pub fn sprite(&mut self, at: Rect, lit: Lit, seen: Option<Seen>) -> Option<Sprite> {
        let (w, h) = canvas();
        let px = |v: f32| (v * self.scale).ceil() as i32;
        let to = Rect::new(at.x - self.window.x, at.y - self.window.y, px(w), px(h));
        let seen = seen.filter(|_| crate::theme::is_glass()).map(|s| (s, to));
        let same = |f: &Face| match (&f.seen, &seen) {
            (Some(a), Some(b)) => a.0.same(&b.0) && a.1 == b.1,
            (None, None) => true,
            _ => false,
        };
        if self.face.as_ref().is_none_or(|f| (f.lit, f.worn) != (lit, worn()) || !same(f)) {
            let scale = Scale::output(self.scale);
            let behind = seen.as_ref().and_then(|(s, to)| s.behind(*to, self.scale));
            let pm = viewing(scale, || match &behind {
                Some(b) => ui::render_over(view(lit), w as u32, h as u32, scale, b, (0, 0)),
                None => ui::render_pixmap_scaled(view(lit), w as u32, h as u32, scale),
            });
            self.face = Some(Face { lit, worn: worn(), seen, pixels: Rc::new(pm.ok()?) });
        }
        let pixels = self.face.as_ref()?.pixels.clone();
        Some(Sprite { at: (at.x - self.window.x, at.y - self.window.y), pixels })
    }
}

/// Under the selection; without room there, inside of it by its lower edge;
/// over it if it is not taller than them. Never out of `monitor` nor in its
/// first `top` pixels.
fn beside(sel: Rect, (w, h): (i32, i32), gap: i32, monitor: Rect, top: i32) -> Rect {
    let within = |v: i32, from: i32, to: i32| v.min(to).max(from);
    let x = within(sel.x + (sel.w - w) / 2, monitor.x + gap, monitor.right() - gap - w);
    let last = monitor.bottom() - gap - h;
    let y = if sel.bottom() + gap <= last {
        sel.bottom() + gap
    } else if sel.h >= h + 2 * gap {
        sel.bottom() - gap - h
    } else {
        sel.y - gap - h
    };
    Rect::new(x, within(y, monitor.y + top.max(gap), last), w, h)
}

/// The nearest place to `at` that the camera's window leaves free: at a side
/// of it, inside or over the selection, or over or under that window.
fn around(at: Rect, sel: Rect, camera: Rect, gap: i32, free: Rect) -> Rect {
    let xs = [at.x, camera.x - gap - at.w, camera.right() + gap];
    let ys = [at.y, sel.bottom() - gap - at.h, sel.y - gap - at.h, camera.y - gap - at.h, camera.bottom() + gap];
    let all = xs.iter().flat_map(|x| ys.map(|y| Rect::new(*x, y, at.w, at.h)));
    let fits = |r: &Rect| r.intersect(free) == *r && r.intersect(camera).is_empty();
    all.filter(fits).min_by_key(|r| (r.x - at.x).abs() + (r.y - at.y).abs()).unwrap_or(at)
}

/// Where the size of the selection goes, which was to be at `at`, when these
/// are there: at their other side.
pub fn aside(at: (i32, i32), size: (i32, i32), sel: Rect, controls: Rect, scale: f32, monitor: Rect) -> (i32, i32) {
    let gap = (GAP * scale).round() as i32;
    if Rect::new(at.0, at.1, size.0, size.1).intersect(controls).is_empty() {
        return at;
    }
    let (over, under) = (controls.y - gap - size.1, controls.bottom() + gap);
    let fits = |y: i32| y >= monitor.y && y + size.1 <= monitor.bottom();
    let y = match controls.y >= sel.bottom() {
        true if fits(under) => under,
        _ if fits(over) => over,
        _ => under,
    };
    (at.0, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::focus::clicks::small;

    /// A laptop's panel at 4/3 and a 4K beside it at 1.5, a small one at 1,
    /// and one over it that starts at a negative place.
    const MONITORS: [(Rect, f32); 4] = [
        (Rect::new(0, 0, 2560, 1600), 4.0 / 3.0),
        (Rect::new(2560, 0, 3840, 2160), 1.5),
        (Rect::new(6400, 0, 1280, 720), 1.0),
        (Rect::new(-1920, -1080, 1920, 1080), 1.25),
    ];

    /// Against each edge and corner, in the middle, tiny ones and all of it.
    fn selections(m: Rect) -> Vec<Rect> {
        let mut out = vec![m, Rect::new(m.x, m.y, m.w, 40), Rect::new(m.x, m.bottom() - 40, m.w, 40), Rect::new(m.x + 300, m.y, 30, m.h)];
        for (w, h) in [(8, 8), (60, 30), (300, 90), (500, 400), (m.w / 2, m.h - 20)] {
            for x in [m.x, m.x + (m.w - w) / 2, m.right() - w] {
                for y in [m.y, m.y + 60, m.y + (m.h - h) / 2, m.bottom() - 60 - h, m.bottom() - h] {
                    out.push(Rect::new(x, y, w, h).intersect(m));
                }
            }
        }
        out
    }

    #[test]
    fn they_are_always_whole_and_under_nothing() {
        for (m, scale) in MONITORS {
            let c = Controls::new(scale);
            let top = (80.0 * scale).round() as i32;
            for sel in selections(m) {
                let at = c.place(sel, m, top, None);
                assert_eq!(at.intersect(m), at, "{sel:?} at {scale}");
                assert!(at.y >= m.y + top, "under the capture bar: {sel:?} at {scale}");
                // Both of them can be pressed there.
                for r in c.buttons {
                    let p = (at.x + r.x - c.window.x + r.w / 2, at.y + r.y - c.window.y + r.h / 2);
                    assert!(m.contains(p.0, p.1) && c.hit(at, p).is_some());
                }
            }
        }
    }

    #[test]
    fn they_are_by_the_lower_edge_of_the_selection() {
        let m = Rect::new(0, 0, 1000, 800);
        let at = |sel: Rect| {
            let r = beside(sel, (150, 72), 12, m, 80);
            (r.x, r.y)
        };
        // Under it, in its middle.
        assert_eq!(at(Rect::new(400, 200, 200, 100)), (425, 312));
        // Without room: inside. The whole screen too.
        assert_eq!(at(Rect::new(400, 400, 200, 380)), (425, 696));
        assert_eq!(at(m), (425, 716));
        // One they would cover: over it.
        assert_eq!(at(Rect::new(400, 770, 200, 30)), (425, 686));
        // Beside the edges, and under the bar the capture hangs from the top.
        assert_eq!(at(Rect::new(0, 200, 20, 20)).0, 12);
        assert_eq!(at(Rect::new(980, 200, 20, 20)).0, 838);
        assert_eq!(at(Rect::new(400, 0, 200, 20)), (425, 80));
    }

    #[test]
    fn the_camera_is_never_over_them() {
        for (m, scale) in MONITORS {
            let c = Controls::new(scale);
            let px = |v: f32| (v * scale).round() as i32;
            let (w, h, air, top) = (px(288.0), px(162.0), px(12.0), px(80.0));
            // Where it is at first, in the other corners and in the middle.
            for (x, y) in [(m.right() - air - w, m.bottom() - air - h), (m.x + air, m.bottom() - air - h), (m.x + (m.w - w) / 2, m.bottom() - h), (m.x + (m.w - w) / 2, m.y + (m.h - h) / 2)] {
                let camera = Rect::new(x, y, w, h);
                for sel in selections(m) {
                    let at = c.place(sel, m, top, Some(camera));
                    assert!(at.intersect(camera).is_empty(), "{sel:?} at {scale}");
                    assert_eq!(at.intersect(Rect::new(m.x, m.y + top, m.w, m.h - top)), at, "{sel:?} at {scale}");
                    // Far from it, it moves nothing.
                    let alone = c.place(sel, m, top, None);
                    assert!(at == alone || !alone.intersect(camera).is_empty());
                }
            }
        }
    }

    #[test]
    fn the_size_is_never_on_them() {
        for (m, scale) in MONITORS {
            let c = Controls::new(scale);
            let px = |v: f32| (v * scale).round() as i32;
            for sel in selections(m) {
                let at = c.place(sel, m, px(80.0), None);
                let size = (px(100.0), px(28.0));
                let was = super::super::marks::above(sel, size, px(12.0), m);
                let now = aside(was, size, sel, at, scale, m);
                let label = Rect::new(now.0, now.1, size.0, size.1);
                assert!(label.intersect(at).is_empty(), "{sel:?} at {scale}");
                assert_eq!(label.intersect(m), label, "{sel:?} at {scale}");
            }
        }
    }

    #[test]
    fn what_looks_like_a_button_is_pressed_and_is_big() {
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 5.0 / 3.0] {
            assert_eq!(small(|| view(Lit::default()), canvas(), scale), []);
            let c = Controls::new(scale);
            let least = (size::MAIN * scale).round() as i32;
            assert!(c.buttons.iter().all(|b| b.w >= least && b.h >= least), "{:?} at {scale}", c.buttons);
            let at = Rect::new(500, 300, c.window.w, c.window.h);
            for (b, r) in Button::ALL.into_iter().zip(c.buttons) {
                let (x, y) = (at.x + r.x - c.window.x, at.y + r.y - c.window.y);
                assert_eq!([(x, y), (x + r.w - 1, y + r.h - 1)].map(|p| c.hit(at, p)), [Some(b); 2]);
                assert_eq!(c.hit(at, (x + r.w / 2, y - 1)), None);
            }
        }
    }

    #[test]
    fn it_says_where_the_pointer_and_the_keyboard_are() {
        let mut c = Controls::new(1.25);
        let at = Rect::new(500, 300, c.window.w, c.window.h);
        let mut look = |lit: Lit| c.sprite(at, lit, None).unwrap();
        let rest = look(Lit::default());
        // The same picture while nothing changes, which draws nothing again.
        assert!(Rc::ptr_eq(&rest.pixels, &look(Lit::default()).pixels));
        let mut seen = vec![rest.pixels.data().to_vec()];
        for b in Button::ALL {
            for lit in [Lit { over: Some(b), key: None }, Lit { over: None, key: Some(b) }] {
                let now = look(lit).pixels.data().to_vec();
                assert!(!seen.contains(&now), "{lit:?}");
                seen.push(now);
            }
        }
        // The dot, in the middle of the first one.
        let r = c.buttons[0];
        let dot = rest.pixels.pixel((r.x + r.w / 2) as u32, (r.y + r.h / 2) as u32).unwrap();
        let red = k::red();
        assert_eq!((dot.red(), dot.green(), dot.blue()), (red.r, red.g, red.b));
    }

    #[test]
    fn it_follows_the_theme_while_it_is_open() {
        use crate::theme::{scoped, ColorStyle, Theme};
        let mut c = Controls::new(1.0);
        let mut look = |theme| {
            scoped(Some((theme, ColorStyle::Nosbar)));
            let at = Rect::new(500, 300, c.window.w, c.window.h);
            c.sprite(at, Lit::default(), None).unwrap().pixels
        };
        let (dark, light, again) = (look(Theme::Dark), look(Theme::Light), look(Theme::Dark));
        scoped(None);
        assert!(dark.data() != light.data() && dark.data() == again.data());
    }

    /// On glass what it is over is seen through it, darker outside of the selection; and it is
    /// drawn again when that is another place.
    #[test]
    fn on_glass_the_frozen_screen_is_behind_it() {
        use crate::theme::{scoped, scoped_palette, ColorStyle, Palette, Theme};
        scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        scoped_palette(Some(Palette::Glass));
        let mut c = Controls::new(1.0);
        let at = Rect::new(300, 200, c.window.w, c.window.h);
        let of = |fill, sel| Some(Seen { frame: Arc::new(Rgb::new(800, 600, fill)), at: Rect::new(0, 0, 800, 600), sel });
        let (all, none) = (Rect::new(0, 0, 800, 600), Rect::new(0, 0, 10, 10));
        // Between the two buttons.
        let mid = ((c.buttons[0].right() + c.buttons[1].x) / 2, c.window.y + c.window.h / 2);
        let mut body = |seen| c.sprite(at, Lit::default(), seen).unwrap().pixels.pixel(mid.0 as u32, mid.1 as u32).map(|p| [p.red(), p.green(), p.blue()].map(i32::from)).unwrap();
        let (red, blue, dim, solid) = (body(of([220, 40, 40], all)), body(of([40, 40, 220], all)), body(of([220, 40, 40], none)), body(None));
        let bg = k::bg();
        scoped_palette(None);
        scoped(None);
        assert!(red[0] > red[2] + 40 && blue[2] > blue[0] + 40, "{red:?} {blue:?}");
        assert!(dim[0] + 20 < red[0], "{dim:?} {red:?}");
        assert!((solid[0] - i32::from(bg.r)).abs() < 40, "{solid:?}");
    }

    #[test]
    fn tab_goes_from_one_to_the_other() {
        let first = Button::next(None);
        assert_eq!((first, Button::next(Some(first))), (Button::Record, Button::Close));
        assert_eq!(Button::next(Some(Button::Close)), Button::Record);
    }
}
