//! Logical-to-device conversion. Resolve the process scale once; keep all
//! layout, raster caches and input coordinates in device pixels afterwards.
use std::sync::{
    atomic::{AtomicU32, Ordering},
    OnceLock,
};

use super::{Edges, Element, Kind, Rect, Screen, Shadow, Style, WindowKind};
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt},
};

/// Device pixels per logical one, and how much of it is the size of the text
/// (Ajustes → Accesibilidad): with it on, a logical pixel of a view is bigger
/// than one of the compositor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale(f32, f32);

impl Default for Scale {
    fn default() -> Self {
        Self(1.0, 1.0)
    }
}

/// The least a view is laid out in, logical: the text grows until there.
pub const LEAST: Screen = Screen { width: 1024, height: 640 };

/// The windows that are a picture with a place on the screen, which others are
/// told of: not something that is read, and in the compositor's own pixels.
pub const PICTURES: &[&str] = &["notch_cam"];

/// The size of the text. It is the whole process's; of the tests, that run
/// beside each other, each one has its own.
fn text<T>(f: impl FnOnce(&AtomicU32) -> T) -> T {
    #[cfg(not(test))]
    {
        static TEXT: AtomicU32 = AtomicU32::new(100);
        f(&TEXT)
    }
    #[cfg(test)]
    {
        thread_local! {
            static TEXT: AtomicU32 = const { AtomicU32::new(100) };
        }
        TEXT.with(f)
    }
}

/// How big everything that is read is, in percent. True: it changed.
pub fn set_text(percent: u32) -> bool {
    let to = percent.clamp(100, 300);
    text(|t| t.swap(to, Ordering::Relaxed)) != to
}

/// The part of it that a monitor of that size (logical, the compositor's) has
/// room for: how many of its pixels is one of a view there.
pub fn text_in((w, h): (f32, f32)) -> f32 {
    (text_size() as f32 / 100.0).min(w / LEAST.width as f32).min(h / LEAST.height as f32).max(1.0)
}

pub fn text_size() -> u32 {
    text(|t| t.load(Ordering::Relaxed))
}

impl Scale {
    pub fn new(value: f32) -> Self {
        Self(if value.is_finite() { value.clamp(1.0, 4.0) } else { 1.0 }, 1.0)
    }

    /// A Wayland output's own scale, over the whole range the outputs
    /// command takes (0.5-4): a monitor scaled below 1 has more logical
    /// pixels than physical ones, and the bar must lay out in all of them.
    pub fn output(value: f32) -> Self {
        Self(if value.is_finite() { value.clamp(0.5, 4.0) } else { 1.0 }, 1.0)
    }

    /// Device pixels per logical pixel.
    pub fn factor(self) -> f32 {
        self.0
    }

    /// Device pixels per logical pixel of the compositor: what goes to it, or
    /// comes from it, is in these.
    pub fn surface(self) -> f32 {
        self.0 / self.1
    }

    /// This scale of a monitor (its size, physical) with the size of the text
    /// that was asked for, as far as the monitor has room for it.
    pub fn reading(self, monitor: Rect) -> Self {
        let text = text_in((monitor.w as f32 / self.0, monitor.h as f32 / self.0));
        Self(self.0 * text, self.1 * text)
    }


    /// How big the text is in it: 1.0 as it was drawn.
    pub fn text(self) -> f32 {
        self.1
    }

    /// The same, with the size the text has now.
    pub fn again(self, monitor: Rect) -> Self {
        Self(self.surface(), 1.0).reading(monitor)
    }

    /// A length of a view, in the compositor's logical pixels.
    pub fn told(self, logical: u32) -> u32 {
        if self.1 == 1.0 { logical } else { (self.px(logical as f32) / self.surface()).ceil() as u32 }
    }

    /// This scale times an extra per-window factor (the bar's size setting).
    /// Not clamped to 1x: a compact bar at 1x is smaller than logical size.
    pub fn times(self, factor: f32) -> Self {
        if factor == 1.0 || !factor.is_finite() {
            return self;
        }
        Self((self.0 * factor).clamp(0.5, 6.0), self.1)
    }

    /// Preserve the legacy fractional CSS behavior exactly at 1x.
    pub fn px(self, logical: f32) -> f32 {
        if self.0 == 1.0 {
            logical
        } else {
            (logical * self.0).round()
        }
    }

    /// A box in device pixels, in logical ones: `px` of each length is back
    /// what it was.
    pub(super) fn logical(self, r: super::layout::RectF) -> (f32, f32, f32, f32) {
        (r.x / self.0, r.y / self.0, r.w / self.0, r.h / self.0)
    }

    pub fn screen(self, physical: Screen) -> Screen {
        Screen { width: (physical.width as f32 / self.0).round() as u32, height: (physical.height as f32 / self.0).round() as u32 }
    }

    pub(crate) fn geometry(self, kind: &WindowKind, monitor: Rect) -> Rect {
        let mut r = monitor;
        if let WindowKind::Dock { edge, start, .. } = kind {
            let start = self.px(*start as f32) as u32;
            if matches!(edge, super::Edge::Left | super::Edge::Right) {
                r.y += start as i32;
                r.h = r.h.saturating_sub(start).max(1);
            } else {
                r.x += start as i32;
                r.w = r.w.saturating_sub(start).max(1);
            }
        }
        match kind {
            WindowKind::Dock { edge: super::Edge::Left, thickness, .. } => r.w = self.px(*thickness as f32) as u32,
            WindowKind::Dock { edge: super::Edge::Top, thickness, .. } => r.h = self.px(*thickness as f32) as u32,
            WindowKind::Dock { edge: super::Edge::Right, thickness, .. } => {
                r.w = (self.px(*thickness as f32) as u32).min(monitor.w);
                r.x = monitor.x + (monitor.w - r.w) as i32;
            }
            WindowKind::Dock { edge: super::Edge::Bottom, thickness, .. } => {
                r.h = (self.px(*thickness as f32) as u32).min(monitor.h);
                r.y = monitor.y + (monitor.h - r.h) as i32;
            }
            WindowKind::Overlay { rect: Some(rect), .. } | WindowKind::Dialog { rect: Some(rect) } => {
                r = Rect {
                    x: monitor.x + self.px(rect.x as f32) as i32,
                    y: monitor.y + self.px(rect.y as f32) as i32,
                    w: (self.px(rect.w as f32) as u32).max(1),
                    h: (self.px(rect.h as f32) as u32).max(1),
                };
            }
            WindowKind::Normal { size: (w, h), .. } => {
                let w = (self.px(*w as f32) as u32).clamp(1, monitor.w.max(1));
                let h = (self.px(*h as f32) as u32).clamp(1, monitor.h.max(1));
                r = Rect {
                    x: monitor.x + (monitor.w.saturating_sub(w) / 2) as i32,
                    y: monitor.y + (monitor.h.saturating_sub(h) / 2) as i32,
                    w,
                    h,
                };
            }
            _ => {}
        }
        r
    }

    fn edges(self, e: &mut Edges) {
        e.top = self.px(e.top);
        e.right = self.px(e.right);
        e.bottom = self.px(e.bottom);
        e.left = self.px(e.left);
    }

    fn shadow(self, s: &mut Shadow) {
        s.x = self.px(s.x);
        s.y = self.px(s.y);
        s.blur = self.px(s.blur);
        s.spread = self.px(s.spread);
    }

    fn style(self, s: &mut Style) {
        self.edges(&mut s.margin);
        self.edges(&mut s.padding);
        if let Some(e) = &mut s.border_sides {
            self.edges(e);
        }
        s.border_width = self.px(s.border_width);
        s.radius.tl = self.px(s.radius.tl);
        s.radius.tr = self.px(s.radius.tr);
        s.radius.br = self.px(s.radius.br);
        s.radius.bl = self.px(s.radius.bl);
        s.joint = self.px(s.joint);
        // (Not `px`: it is less than one.)
        s.past = (s.past.0 * self.0, s.past.1 * self.0);
        if s.made == super::element::Made::Glass {
            s.rim = self.px(s.rim);
        }
        for shadow in &mut s.shadows {
            self.shadow(shadow);
        }
        if let Some(shadow) = &mut s.text_shadow {
            self.shadow(shadow);
        }
        for size in
            [&mut s.width, &mut s.height, &mut s.min_width, &mut s.min_height, &mut s.max_width, &mut s.max_height, &mut s.font_size]
        {
            *size = size.map(|v| self.px(v));
        }
    }

    /// Convert a newly built logical tree exactly once, before layout. Hover
    /// and pressed styles use the same conversion as the base style.
    pub(crate) fn element<M>(self, el: &mut Element<M>) {
        if self == Self::default() {
            return;
        }
        self.style(&mut el.style);
        if let Some(s) = &mut el.hover {
            self.style(s);
        }
        if let Some(s) = &mut el.pressed {
            self.style(s);
        }
        if let Some(s) = &mut el.shape {
            let h = &mut s.home;
            for v in [&mut h.x, &mut h.y, &mut h.w, &mut h.h, &mut h.radius] {
                *v = self.px(*v);
            }
            s.shelf = s.shelf.map(|v| self.px(v));
        }
        match &mut el.kind {
            Kind::Box { spacing, children, .. } => {
                *spacing = self.px(*spacing);
                for c in children {
                    self.element(c);
                }
            }
            Kind::Overlay { children } => {
                for c in children {
                    self.element(c);
                }
            }
            Kind::CenterBox { start, center, end, halfway, .. } => {
                if let Some(off) = halfway {
                    *off = self.px(*off);
                }
                for c in [start, center, end].into_iter().flatten() {
                    self.element(c);
                }
            }
            Kind::Ring { thickness, child, .. } => {
                *thickness = self.px(*thickness);
                if let Some(c) = child {
                    self.element(c);
                }
            }
            Kind::Scroll { child, .. } => self.element(child),
            Kind::Icon { size, .. } => *size = self.px(*size),
            Kind::Slider { thickness, .. } | Kind::Progress { thickness, .. } => *thickness = self.px(*thickness),
            _ => {}
        }
    }
}

fn resolve(env: Option<&str>, resources: &str) -> Scale {
    if let Some(value) = env {
        return Scale::new(value.trim().parse().unwrap_or(1.0));
    }
    let dpi = resources
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim() == "Xft.dpi")
        .and_then(|(_, value)| value.trim().parse::<f32>().ok());
    Scale::new(dpi.map_or(1.0, |dpi| dpi / 96.0))
}

fn resources() -> Option<String> {
    if crate::session::is_wayland() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    let atom = conn.intern_atom(true, b"RESOURCE_MANAGER").ok()?.reply().ok()?.atom;
    let reply = conn.get_property(false, root, atom, AtomEnum::STRING, 0, u32::MAX).ok()?.reply().ok()?;
    String::from_utf8(reply.value).ok()
}

/// Gap for i3 that covers `logical` px of the bar. i3 already multiplies
/// gaps by Xft.dpi/96 (libi3 `logical_px`, only from 1.25x up), so the
/// device size is divided back by i3's own factor.
pub fn i3_gap(logical: f32) -> u32 {
    let i3 = i3_factor(&resources().unwrap_or_default());
    (global().px(logical) / i3).round() as u32
}

fn i3_factor(resources: &str) -> f32 {
    let factor = resolve(None, resources).0;
    if factor < 1.25 { 1.0 } else { factor }
}

thread_local! {
    /// Set while the Wayland engine builds one window's view.
    static VIEWING: std::cell::Cell<Option<Scale>> = const { std::cell::Cell::new(None) };
}

/// Build a view drawn at `scale`: `global()` answers it meanwhile, so what
/// a view rasterizes itself (workspace icons) matches its output's scale.
pub(crate) fn viewing<R>(scale: Scale, f: impl FnOnce() -> R) -> R {
    let old = VIEWING.with(|v| v.replace(Some(scale)));
    let out = f();
    VIEWING.with(|v| v.set(old));
    out
}

/// The scale of the window whose view is being built (1 where the engine
/// doesn't say).
pub fn viewed() -> f32 {
    VIEWING.with(std::cell::Cell::get).map_or(1.0, Scale::factor)
}

/// `v` on whole pixels of the screen of the window being viewed, which is how
/// it is drawn. Each length rounds on its own there: `n` pieces in a row take
/// `n * whole(piece)`, and that is what their box has to be and where the next
/// one goes, not `n * piece`.
pub fn whole(v: f32) -> f32 {
    let f = global().factor();
    (v * f).round() / f
}
/// What `n` gaps of a line give when its parts, each rounded on its own, are
/// a bit longer than it (`layout::line`): a row that fits at 1x still does.
pub fn give(n: usize) -> f32 {
    let f = global().factor();
    if f.fract() == 0.0 { 0.0 } else { n as f32 / f }
}
/// The whole pixels that fit in `v`: for a part of a room that is shared.
pub fn within(v: f32) -> f32 {
    let f = global().factor();
    (v * f + 0.01).floor() / f
}

/// The process scale; while a Wayland window's view is being built, that
/// window's (its output's) scale.
pub fn global() -> Scale {
    if let Some(s) = VIEWING.with(std::cell::Cell::get) {
        return s;
    }
    static SCALE: OnceLock<Scale> = OnceLock::new();
    *SCALE.get_or_init(|| {
        let env = std::env::var("NOSBAR_SCALE").ok();
        // On Wayland the compositor decides: the bar's output, physical
        // size over logical size (fractional scales included).
        if env.is_none() && crate::session::is_wayland() {
            return Scale::new(super::wayland::output_scale().unwrap_or(1.0));
        }
        let resources = if env.is_none() { resources().unwrap_or_default() } else { String::new() };
        resolve(env.as_deref(), &resources)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i3_factor_matches_libi3() {
        assert_eq!(i3_factor(""), 1.0);
        assert_eq!(i3_factor("Xft.dpi: 110"), 1.0);
        assert_eq!(i3_factor("Xft.dpi: 154"), 154.0 / 96.0);
    }

    #[test]
    fn scale_resolution_precedence_and_clamping() {
        assert_eq!(resolve(Some("1.6"), "Xft.dpi: 192"), Scale::new(1.6));
        assert_eq!(resolve(None, "Xcursor.size: 24\nXft.dpi:\t154\n"), Scale::new(154.0 / 96.0));
        for value in ["bad", "NaN", "inf", "0.5", "-2"] {
            assert_eq!(resolve(Some(value), "Xft.dpi: 192"), Scale::default());
        }
        assert_eq!(resolve(Some("9"), ""), Scale::new(4.0));
        assert_eq!(resolve(None, "Xft.dpi: bad"), Scale::default());
        assert_eq!(resolve(None, ""), Scale::default());
    }

    #[test]
    fn scaled_geometry_and_logical_screen() {
        let scale = Scale::new(1.6);
        let monitor = Rect { x: 1920, y: 20, w: 2506, h: 1380 };
        assert_eq!(scale.screen(Screen { width: monitor.w, height: monitor.h }), Screen { width: 1566, height: 863 });
        assert_eq!(scale.geometry(&WindowKind::Dock { edge: super::super::Edge::Left, thickness: 53, zone: 53, start: 0 }, monitor).w, 85);
        assert_eq!(scale.geometry(&WindowKind::Dock { edge: super::super::Edge::Top, thickness: 35, zone: 35, start: 0 }, monitor).h, 56);
        let right = scale.geometry(&WindowKind::Dock { edge: super::super::Edge::Right, thickness: 53, zone: 53, start: 0 }, monitor);
        assert_eq!((right.x, right.y, right.w, right.h), (1920 + 2506 - 85, 20, 85, 1380));
        let bottom = scale.geometry(&WindowKind::Dock { edge: super::super::Edge::Bottom, thickness: 35, zone: 35, start: 0 }, monitor);
        assert_eq!((bottom.x, bottom.y, bottom.w, bottom.h), (1920, 20 + 1380 - 56, 2506, 56));
        let rect = Rect { x: 10, y: 20, w: 100, h: 50 };
        assert_eq!(scale.geometry(&WindowKind::Dialog { rect: Some(rect) }, monitor), Rect { x: 1936, y: 52, w: 160, h: 80 });
        assert_eq!(scale.geometry(&WindowKind::Overlay { rect: None, close_on_outside: true, click_through: false }, monitor), monitor);
    }
}

#[cfg(test)]
mod viewing_tests {
    use super::*;

    /// Bigger text is a bigger logical pixel for the views and the same one for
    /// the compositor, as far as the monitor has room.
    #[test]
    fn the_size_of_the_text_is_only_the_views() {
        let laptop = Rect { x: 0, y: 0, w: 2560, h: 1600 };
        let own = Scale::output(1.25);
        assert_eq!((own.reading(laptop), own.told(53)), (own, 53));
        assert!(set_text(150) && !set_text(150));
        let big = own.reading(laptop);
        assert_eq!((big.factor(), big.surface(), big.text()), (1.875, 1.25, 1.5));
        assert_eq!(big.screen(Screen { width: 2560, height: 1600 }), Screen { width: 1365, height: 853 });
        // A bar of 40 takes 60 of the compositor's from the windows.
        assert_eq!(big.told(40), 60);
        assert_eq!((big.again(laptop), big.times(1.15).surface()), (big, 1.25 * 1.15));
        // A small one gives what it has, and one that is smaller than the least nothing.
        let small = Scale::output(1.0).reading(Rect { x: 0, y: 0, w: 1366, h: 768 });
        assert!(small.text() > 1.15 && small.text() < 1.25, "{small:?}");
        assert!(small.screen(Screen { width: 1366, height: 768 }).height >= LEAST.height);
        assert_eq!(Scale::output(2.0).reading(Rect { x: 0, y: 0, w: 1366, h: 768 }).text(), 1.0);
        set_text(100);
        assert_eq!(big.again(laptop), own);
    }

    #[test]
    fn outputs_below_1x_keep_their_logical_size() {
        let s = Scale::output(0.75);
        assert_eq!(s.factor(), 0.75);
        assert_eq!(s.screen(Screen { width: 1920, height: 1080 }), Screen { width: 2560, height: 1440 });
        assert_eq!(Scale::output(0.2).factor(), 0.5);
        assert_eq!(Scale::output(f32::NAN).factor(), 1.0);
        // X11 and the process scale stay at 1x or more.
        assert_eq!(Scale::new(0.75).factor(), 1.0);
    }

    #[test]
    fn a_view_sees_its_windows_scale() {
        let outside = global();
        let inside = viewing(Scale::new(2.0), || {
            let nested = viewing(Scale::new(1.25), global);
            (global(), nested)
        });
        assert_eq!(inside, (Scale::new(2.0), Scale::new(1.25)));
        assert_eq!(global(), outside);
    }
}
