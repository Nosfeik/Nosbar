//! The line around the bar and the dock (`notch.outline`): a black bar is not
//! seen on a dark wallpaper, nor a white one on a light one. It is the hairline
//! that the light theme always had around both (`kit::shadows`), in the light
//! tone of the text over the dark, and stronger in light. It goes outside of the
//! shape, so it follows the islands, the notch, the joints and the ends of the
//! dock, and what hangs from the bar covers it where they meet (union.rs).
//!
//! `off` paints exactly what there was before it. `always` has it. `auto` has it
//! where the wallpaper hides them, each on its own and on its own monitor: how
//! much of what is next to it can't be told from it (`services::backdrop`), with
//! two thresholds, so that nothing near one of them makes it come and go. It
//! fades in the time the wallpaper takes to change.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::super::{BarPos, Msg, State};
use super::{bar, dock, kit as k, ZONE};
use crate::services::backdrop::{self, Part, Seen};
use crate::services::{gnome, prefs};
use crate::settings as cfg;
use crate::ui::shape::{Drawn, Look, Outline, Px};
use crate::ui::{self, tween, Color, Element, Screen, Shadow, Side, Style};

/// How much of the line there is, dark and light. In light a tenth is always
/// there (`kit::shadows`).
const STRONG: (f32, f32) = (0.36, 0.34);
/// It comes when this much of what is around is lost, and goes with less than
/// the other.
const COMES: f32 = 0.35;
const GOES: f32 = 0.2;
/// What is looked at: this far around, and this far in from the edge, since
/// what is under it is not seen.
const AROUND: f32 = 24.0;
const UNDER: f32 = 8.0;
/// The longest it takes to come or go with a wallpaper.
const LONGEST: u32 = 1200;

// ---------------------------------------------------------------- how it looks

/// `kit::shadows` with that much of the line, 0 to 1. With none it is what it
/// was, to the bit.
pub fn around(t: f32) -> Vec<Shadow> {
    let mut all = k::shadows();
    if t <= 0.0 {
        return all;
    }
    let light = crate::theme::is_light();
    let most = if light { STRONG.1 } else { STRONG.0 } * 255.0;
    let of = |from: u8| (f32::from(from) + (most - f32::from(from)) * t.min(1.0)).round() as u8;
    match all.iter_mut().find(|s| s.blur == 0.0) {
        Some(line) => line.color.a = of(line.color.a),
        None => all.insert(0, Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: Color { a: of(0), ..k::text() }, inset: false }),
    }
    all
}

thread_local! {
    /// What the window being drawn has of it.
    static BAR: Cell<f32> = const { Cell::new(0.0) };
}
/// The bar that is about to be drawn, on that screen.
pub(super) fn point(st: &State, screen: Screen) {
    BAR.set(of_strip(&bar::slot("outline"), st, screen));
}
/// Another window, of something that hangs from the bar of its monitor: it is
/// one shape with it, and goes around with the same line.
pub(super) fn point_window(st: &State, window: &str, screen: Screen) {
    let hangs = [super::NOTCH, super::POP, super::NOTE, super::OSD, super::LIVE, super::REC].contains(&window);
    BAR.set(if hangs { of_strip(&format!("{window}/outline@{}", bar::output()), st, screen) } else { 0.0 });
}
fn of_strip(slot: &str, st: &State, screen: Screen) -> f32 {
    now(slot, &format!("bar@{}", bar::output()), screen, || strip(st.pos, screen))
}
/// The shadows of what hangs: its islands, its notch and what comes out of them.
pub(super) fn of_bar() -> Vec<Shadow> {
    around(BAR.get())
}
/// The ones of our dock and of the menu that comes out of it, each in its
/// `window`. `own`: the box of the dock on the screen.
pub fn of_dock(window: &str, output: &str, side: Side, own: Part, screen: Screen) -> Vec<Shadow> {
    around(now(&format!("{window}/outline@{output}"), &format!("dock@{output}"), screen, || beside(side, own)))
}

// ---------------------------------------------------------------- what is around

/// Along the inner edge of a bar.
fn strip(pos: BarPos, screen: Screen) -> Vec<Part> {
    let (w, h) = (screen.width as f32, screen.height as f32);
    let (from, deep) = (ZONE - UNDER, AROUND + UNDER);
    vec![match pos {
        BarPos::Top => [0.0, from, w, deep],
        BarPos::Bottom => [0.0, h - from - deep, w, deep],
        BarPos::Left => [from, 0.0, deep, h],
        BarPos::Right => [w - from - deep, 0.0, deep, h],
    }]
}

/// Around a box that comes out of an edge: its long side and its two ends.
fn beside(side: Side, [x, y, w, h]: Part) -> Vec<Part> {
    let deep = AROUND + UNDER;
    let (x1, y1) = (x + w, y + h);
    let (ends_y, ends_x) = ([x - AROUND, y, deep, h], [x, y - AROUND, w, deep]);
    match side {
        Side::Bottom | Side::Top => {
            let long = if side == Side::Bottom { y - AROUND } else { y1 - UNDER };
            vec![[x - AROUND, long, w + 2.0 * AROUND, deep], ends_y, [x1 - UNDER, y, deep, h]]
        }
        Side::Left | Side::Right => {
            let long = if side == Side::Right { x - AROUND } else { x1 - UNDER };
            vec![[long, y - AROUND, deep, h + 2.0 * AROUND], ends_x, [x, y1 - UNDER, w, deep]]
        }
    }
}

// ---------------------------------------------------------------- whether it is there

/// It stays as it is until what is lost goes well past.
fn decide(was: Option<bool>, lost: f32) -> bool {
    if was == Some(true) { lost > GOES } else { lost >= COMES }
}

/// What was decided for one, and of what.
#[derive(Clone, PartialEq)]
struct Told {
    seq: u64,
    parts: Vec<Part>,
    own: Color,
    on: bool,
    /// How long the change takes.
    ms: u32,
}
thread_local! {
    static TOLD: RefCell<HashMap<String, Told>> = RefCell::new(HashMap::new());
}

/// Whether `name` (the bar or the dock of a monitor) needs it there, and how
/// long it takes to come or go. What hangs from one goes by what it said.
fn needed(name: &str, screen: Screen, parts: Vec<Part>) -> (bool, u32) {
    let (seq, seen) = backdrop::now();
    let own = k::bg();
    TOLD.with_borrow_mut(|all| {
        let was = all.get(name);
        if let Some(t) = was.filter(|t| (t.seq, &t.parts, t.own) == (seq, &parts, own)) {
            return (t.on, t.ms);
        }
        // In another theme it is another bar.
        let before = was.filter(|t| t.own == own).map(|t| t.on);
        let on = match &seen {
            Seen::Nothing => before.unwrap_or(false),
            Seen::Unknown => true,
            Seen::Map(m) => decide(before, m.lost((screen.width as f32, screen.height as f32), &parts, backdrop::luminance([own.r, own.g, own.b]))),
        };
        let ms = if was.is_some_and(|t| t.seq != seq && t.seq > 0) { with_wallpaper() } else { k::MS };
        all.insert(name.to_owned(), Told { seq, parts, own, on, ms });
        (on, ms)
    })
}
/// As long as a new wallpaper takes to be there.
fn with_wallpaper() -> u32 {
    let e = prefs::get().wall_entrance;
    if e.kind == "none" { k::MS } else { (e.ms.max(0) as u32).clamp(k::MS, LONGEST) }
}

/// How much of it there is now in `slot`, the value of a window that glides,
/// which is `name` or hangs from it.
fn now(slot: &str, name: &str, screen: Screen, parts: impl FnOnce() -> Vec<Part>) -> f32 {
    let (on, ms) = match cfg::with(|s| s.s("notch.outline")).as_str() {
        // Glass has its own light in its rim.
        _ if crate::theme::is_glass() => (false, 0),
        "always" => (true, k::MS),
        "auto" => needed(name, screen, parts()),
        _ => (false, k::MS),
    };
    tween::value(slot, f32::from(u8::from(on)), ms)
}

// ---------------------------------------------------------------- GNOME's dock

/// Tell the extension which of its docks have it (docs/GNOME.md, `contorno`).
/// Only what changed, and nothing at all while nobody has asked for it. `up`:
/// the bar is there; before, nobody has said yet which side is its own.
pub fn sync(st: &State, up: bool) {
    UP.store(up, Ordering::Relaxed);
    again(st);
}
static UP: AtomicBool = AtomicBool::new(false);
/// Something it depends on may be another: the wallpaper, the monitors, how
/// deep the dock is, the theme.
pub(super) fn again(st: &State) {
    if !gnome::connected() || !UP.load(Ordering::Relaxed) {
        return;
    }
    static TOLD: Mutex<Value> = Mutex::new(Value::Null);
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(now) = news(st, &mut told) {
        gnome::send("contorno", now);
    }
}
fn news(st: &State, told: &mut Value) -> Option<Value> {
    let side = dock::side(st.pos, &cfg::with(|s| s.s("dock.position")));
    let mode = cfg::with(|s| s.s("notch.outline"));
    let mut ms = k::MS;
    let mut on = Map::new();
    for (name, screen) in monitors(st) {
        let there = match mode.as_str() {
            "always" => true,
            "auto" => {
                let (there, long) = needed(&format!("gnome-dock@{name}"), screen, beside(side, middle(st, side, &name, screen)));
                ms = ms.max(long);
                there
            }
            _ => false,
        };
        on.insert(name, there.into());
    }
    let line = around(1.0).into_iter().find(|s| s.blur == 0.0)?.color;
    // It goes over the one that the light theme always has.
    let there = k::shadows().iter().find(|s| s.blur == 0.0).map_or(0.0, |s| f64::from(s.color.a) / 255.0);
    let more = (f64::from(line.a) / 255.0 - there) / (1.0 - there);
    let now = json!({"docks": on, "color": format!("#{:02x}{:02x}{:02x}", line.r, line.g, line.b), "alfa": (more * 1000.0).round() / 1000.0, "ms": ms});
    // How long it takes is not news.
    let same = |a: &Value| (a["docks"].clone(), a["color"].clone(), a["alfa"].clone());
    let none = told.is_null() && on.values().all(|v| *v == false);
    (!none && same(told) != same(&now)).then(|| {
        told.clone_from(&now);
        now
    })
}
/// The monitors that are on, with their logical size.
fn monitors(st: &State) -> Vec<(String, Screen)> {
    let size = |v: &Value| v.as_u64().map(|v| v as u32).filter(|v| *v > 0);
    let all = st.topic("outputs")["outputs"].as_array().into_iter().flatten().filter(|o| o["enabled"] == true);
    all.filter_map(|o| Some((o["name"].as_str()?.to_owned(), Screen { width: size(&o["w"])?, height: size(&o["h"])? }))).collect()
}
/// Where its dock is, near enough: the extension says how deep it is and not
/// how long.
fn middle(st: &State, side: Side, output: &str, screen: Screen) -> Part {
    const LONG: f32 = 0.4;
    const DEEP: f32 = 72.0;
    let (w, h) = (screen.width as f32, screen.height as f32);
    let deep = st.topic(dock::TOPIC)["room"][output].as_f64().map(|v| v as f32).filter(|v| *v > 0.0).unwrap_or(DEEP);
    let (from, long) = ((1.0 - LONG) / 2.0, LONG);
    match side {
        Side::Bottom => [w * from, h - deep, w * long, deep],
        Side::Top => [w * from, 0.0, w * long, deep],
        Side::Left => [0.0, h * from, deep, h * long],
        Side::Right => [w - deep, h * from, deep, h * long],
    }
}

// ---------------------------------------------------------------- the pictures of Ajustes

/// The three of them, each a small screen with the wallpaper dark in one half
/// and light in the other.
pub const MODES: [&str; 3] = ["off", "auto", "always"];

/// Where a mode has the line: on the dark half, and on the light one.
fn halves(mode: &str, light: bool) -> [bool; 2] {
    match mode {
        "always" => [true, true],
        "auto" => [!light, light],
        _ => [false, false],
    }
}

/// The picture of a mode, with the bar at `pos` and the dock across from it.
pub fn picture(mode: &str, pos: BarPos, width: f32) -> Element<Msg> {
    let light = crate::theme::is_light();
    let lines = halves(mode, light);
    let pane = crate::theme::palette().tones().pane;
    let ground = [pane.0, pane.1].map(Color::hex);
    // One that is seen on both, at this size.
    let tone = k::text2();
    let looks = lines.map(|on| Look { fill: k::bg(), border: (0.0, k::bg()), ring: (if on { 1.0 } else { 0.0 }, tone), shadow: None, rim: 0.0 });
    let height = (width * 0.625).round();
    let gen = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        (format!("{looks:?}{ground:?}"), pos, width.to_bits()).hash(&mut h);
        h.finish()
    };
    ui::canvas(gen, move |w, h| small(w, h, w as f32 / width, pos, ground, looks)).halign(ui::Align::Center).with(|s: &mut Style| {
        (s.width, s.height) = (Some(width), Some(height));
    })
}

/// `by` px of it for each logical one.
fn small(w: u32, h: u32, by: f32, pos: BarPos, ground: [Color; 2], looks: [Look; 2]) -> Option<tiny_skia::Pixmap> {
    let mut out = tiny_skia::Pixmap::new(w, h)?;
    let (wide, tall) = (w as f32, h as f32);
    let edge = match pos {
        BarPos::Top => Side::Top,
        BarPos::Bottom => Side::Bottom,
        BarPos::Left => Side::Left,
        BarPos::Right => Side::Right,
    };
    let flat = matches!(edge, Side::Top | Side::Bottom);
    let long = if flat { wide } else { tall };
    let (deep, past) = ((10.0 * by).round(), 64.0 * by);
    let hang = |edge: Side, a: f32, b: f32| {
        let (x0, y0, x1, y1) = match edge {
            Side::Top => (a, 0.0, b, deep),
            Side::Bottom => (a, tall - deep, b, tall),
            Side::Left => (0.0, a, deep, b),
            Side::Right => (wide - deep, a, wide, b),
        };
        Outline { x0, y0, x1, y1, r: deep / 2.0, joint: deep * 0.4, edge, shelf: [0.0; 2] }
    };
    let at = |v: f32| (v * long).round();
    let mut shapes = vec![hang(edge, -past, at(0.22)), hang(edge, at(0.36), at(0.64)), hang(edge, at(0.78), long + past)];
    if pos == BarPos::Top {
        shapes.push(hang(Side::Bottom, at(0.3), at(0.7)));
    }
    // Both halves go along the bar, which is on the two.
    let half = |i: usize| {
        let (all, cut) = (Px { x0: 0, y0: 0, x1: w as i32, y1: h as i32 }, (long / 2.0).round() as i32);
        match (flat, i) {
            (true, 0) => Px { x1: cut, ..all },
            (true, _) => Px { x0: cut, ..all },
            (false, 0) => Px { y1: cut, ..all },
            _ => Px { y0: cut, ..all },
        }
    };
    let round = 8.0 * by;
    let pixels = out.pixels_mut();
    for (i, (ground, look)) in ground.into_iter().zip(looks).enumerate() {
        let part = half(i);
        let rgba = |c: Color| tiny_skia::ColorU8::from_rgba(c.r, c.g, c.b, c.a).premultiply();
        for y in part.y0..part.y1 {
            pixels[y as usize * w as usize..][part.x0 as usize..part.x1 as usize].fill(rgba(ground));
        }
        let look = Look { ring: (look.ring.0 * by, look.ring.1), ..look }.swapped();
        for outline in &shapes {
            Drawn { outline: *outline, look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Default::default() }.paint(part, |y, x0, row| {
                for (to, px) in pixels[y as usize * w as usize + x0 as usize..].iter_mut().zip(row) {
                    let new = px.to_le_bytes();
                    let old = [to.red(), to.green(), to.blue(), to.alpha()];
                    let over: [u8; 4] = std::array::from_fn(|c| new[c].saturating_add((u32::from(old[c]) * u32::from(255 - new[3]) / 255) as u8));
                    let [r, g, b, a] = over;
                    *to = tiny_skia::PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a).unwrap_or(*to);
                }
            });
        }
    }
    // The corners of the screen.
    for (i, px) in pixels.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let (dx, dy) = ((round - x.min(wide - x)).max(0.0), (round - y.min(tall - y)).max(0.0));
        if dx > 0.0 && dy > 0.0 {
            let cover = (round - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            let of = |v: u8| (f32::from(v) * cover).round() as u8;
            let a = of(px.alpha());
            *px = tiny_skia::PremultipliedColorU8::from_rgba(of(px.red()).min(a), of(px.green()).min(a), of(px.blue()).min(a), a).unwrap_or(*px);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use image::{DynamicImage, Rgb, RgbImage};

    use super::*;
    use crate::settings::{Settings, Val};
    use crate::theme::{scoped, ColorStyle, Theme};
    use crate::ui::transition;
    use crate::views::ShellApp;

    const SCREEN: Screen = Screen { width: 1920, height: 1200 };

    fn mode(v: &str) {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("notch.outline", Val::Str(v.into())).unwrap();
        cfg::install(s);
    }
    fn wall(seq: u64, f: impl Fn(u32, u32) -> u8) {
        let img = RgbImage::from_fn(480, 300, |x, y| Rgb([f(x, y); 3]));
        backdrop::PRETEND.set((seq, Seen::Map(Arc::new(backdrop::Map::of(&DynamicImage::ImageRgb8(img))))));
    }
    fn theme(t: Theme) {
        scoped(Some((t, ColorStyle::Nosbar)));
    }
    fn done() {
        scoped(None);
        transition::set_now(None);
        backdrop::PRETEND.take();
        TOLD.take();
        cfg::install(Settings::builtin());
    }
    fn bar(name: &str) -> f32 {
        tween::at_rest(|| now(name, name, SCREEN, || strip(BarPos::Top, SCREEN)))
    }

    #[test]
    fn off_is_what_there_was() {
        for t in [Theme::Dark, Theme::Light] {
            theme(t);
            assert_eq!(around(0.0), k::shadows());
            assert_eq!(Settings::builtin().s("notch.outline"), "off");
            mode("off");
            wall(1, |_, _| if t == Theme::Dark { 0 } else { 255 });
            let mut st = ShellApp::new().st;
            st.pos = BarPos::Top;
            point(&st, SCREEN);
            assert_eq!(of_bar(), k::shadows());
            assert_eq!(of_dock("dock", "", Side::Bottom, [600.0, 1130.0, 700.0, 70.0], SCREEN), k::shadows());
            // With it only the line is another, and the shadow is the same one.
            let all = around(1.0);
            assert_eq!(all.last(), k::shadows().last());
            assert_eq!(all.len(), 2);
            assert!(all[0].blur == 0.0 && all[0].spread == 1.0 && all[0].color.a > 80, "{all:?}");
        }
        done();
    }

    #[test]
    fn auto_has_it_where_the_bar_is_lost() {
        mode("auto");
        // A light sky over a dark street: the bar is seen and the dock isn't.
        let street = |_: u32, y: u32| if y < 150 { 190 } else { 8 };
        for (t, there) in [(Theme::Dark, [0.0, 1.0]), (Theme::Light, [0.0, 0.0])] {
            theme(t);
            wall(1, street);
            let dock = tween::at_rest(|| now("test/dock", "test/dock", SCREEN, || beside(Side::Bottom, [600.0, 1130.0, 700.0, 70.0])));
            assert_eq!([bar("test/bar"), dock], there, "{t:?}");
        }
        theme(Theme::Light);
        wall(2, |_, _| 252);
        assert_eq!(bar("test/bar"), 1.0);
        mode("always");
        wall(3, |_, _| 128);
        assert_eq!(bar("test/bar"), 1.0);
        mode("off");
        assert_eq!(bar("test/bar"), 0.0);
        done();
    }

    /// What nobody can read has it, and what nobody looked at yet doesn't.
    #[test]
    fn a_wallpaper_that_cannot_be_read_has_it() {
        mode("auto");
        theme(Theme::Dark);
        backdrop::PRETEND.set((0, Seen::Nothing));
        assert_eq!(bar("test/none"), 0.0);
        backdrop::PRETEND.set((1, Seen::Unknown));
        assert_eq!(bar("test/none"), 1.0);
        done();
    }

    #[test]
    fn near_the_edge_it_does_not_come_and_go() {
        let mut on = None;
        let mut turns = 0;
        for lost in [0.30, 0.34, 0.36, 0.33, 0.28, 0.36, 0.22, 0.34, 0.19, 0.24, 0.34, 0.21, 0.35] {
            let new = decide(on, lost);
            turns += u32::from(on.is_some_and(|was| was != new));
            on = Some(new);
        }
        assert_eq!((on, turns), (Some(true), 3), "it came, went under a fifth, and came again");
        // The same with pictures: a black strip that covers more or less of the bar.
        mode("auto");
        theme(Theme::Dark);
        let seen: Vec<f32> = [28, 38, 30, 24, 15, 24, 33]
            .into_iter()
            .zip(1..)
            .map(|(part, seq)| {
                wall(seq, |x, _| if x < 480 * part / 100 { 0 } else { 200 });
                bar("test/near")
            })
            .collect();
        assert_eq!(seen, [0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        done();
    }

    /// It is there at once in a bar that just opened, and a new wallpaper brings
    /// it little by little, never back.
    #[test]
    fn it_fades_with_the_wallpaper() {
        mode("auto");
        theme(Theme::Dark);
        let t0 = Instant::now();
        let at = |ms: u64| {
            transition::set_now(Some(t0 + Duration::from_millis(ms)));
            now("test/fade", "test/fade", SCREEN, || strip(BarPos::Top, SCREEN))
        };
        wall(1, |_, _| 200);
        assert_eq!(at(0), 0.0);
        wall(2, |_, _| 5);
        let up: Vec<f32> = (0..=12).map(|i| at(100 + i * 100)).collect();
        assert!(up[0] < 0.1 && up.windows(2).all(|w| w[1] >= w[0]), "{up:?}");
        assert!(up[3] > 0.0 && up[3] < 1.0, "it takes as long as the wallpaper: {up:?}");
        assert_eq!(up.last(), Some(&1.0));
        assert!(!tween::moving("test"), "and then it rests");
        done();
    }

    /// What is looked at is around each of them and inside of the screen it is on.
    #[test]
    fn it_looks_at_the_edge_and_not_behind() {
        for pos in [BarPos::Top, BarPos::Bottom, BarPos::Left, BarPos::Right] {
            let [x, y, w, h] = strip(pos, SCREEN)[0];
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1920.0 && y + h <= 1200.0, "{pos:?}");
        }
        for (side, own) in [
            (Side::Bottom, [600.0, 1130.0, 700.0, 70.0]),
            (Side::Top, [600.0, 0.0, 700.0, 70.0]),
            (Side::Left, [0.0, 300.0, 70.0, 600.0]),
            (Side::Right, [1850.0, 300.0, 70.0, 600.0]),
        ] {
            let parts = beside(side, own);
            let middle = [own[0] + own[2] / 2.0, own[1] + own[3] / 2.0];
            let inside = |p: &Part| middle[0] > p[0] && middle[0] < p[0] + p[2] && middle[1] > p[1] && middle[1] < p[1] + p[3];
            assert!(!parts.iter().any(inside), "{side:?} {parts:?}");
        }
    }

    /// GNOME's docks: nothing is said until there is something, and each
    /// monitor has its own.
    #[test]
    fn the_extension_hears_only_of_changes() {
        theme(Theme::Dark);
        let mut st = ShellApp::new().st;
        st.pos = BarPos::Top;
        st.topics.insert("outputs", json!({"outputs": [
            {"name": "eDP-1", "enabled": true, "w": 1920, "h": 1200},
            {"name": "DP-1", "enabled": true, "w": 1200, "h": 1920},
            {"name": "DP-2", "enabled": false, "w": 0, "h": 0}]}));
        let mut told = Value::Null;
        mode("off");
        assert_eq!(news(&st, &mut told), None);
        mode("auto");
        // Dark at the foot of the wide one, and cut away in the tall one.
        wall(1, |x, _| if (200..280).contains(&x) { 200 } else { 4 });
        let now = news(&st, &mut told).unwrap();
        assert_eq!((&now["docks"]["eDP-1"], &now["docks"]["DP-1"]), (&json!(true), &json!(false)), "{now}");
        assert_eq!(now["docks"].as_object().map(Map::len), Some(2));
        assert_eq!(news(&st, &mut told), None);
        mode("off");
        assert_eq!(news(&st, &mut told).unwrap()["docks"]["eDP-1"], false);
        assert_eq!(news(&st, &mut told), None);
        done();
    }

    #[test]
    fn each_picture_is_another() {
        for t in [Theme::Dark, Theme::Light] {
            theme(t);
            for pos in [BarPos::Top, BarPos::Left, BarPos::Right] {
                let all = MODES.map(|m| ui::render_pixmap_scaled(picture(m, pos, 152.0), 152, 95, ui::scale::Scale::output(1.25)).unwrap().data().to_vec());
                assert!(all[0] != all[1] && all[1] != all[2] && all[0] != all[2], "{t:?} {pos:?}");
            }
        }
        done();
    }
}
