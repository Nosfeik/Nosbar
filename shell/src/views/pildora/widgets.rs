//! Shared pieces of the pildora style: toggle pill, round button, slider,
//! segmented selector, card, "open" mark, badge, round image and ring.
//! Every color comes from `tokens` (dark or light at call time).

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use tiny_skia::{FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use super::super::{BarPos, Msg, State};
use super::tokens as t;
use crate::ui::{self, Align, Color, Drag, DragPhase, Edges, Element, FontWeight, Radius, ScrollDir, Shadow, Style};

// ---------------------------------------------------------------- text and icons

/// Phosphor line glyph (`Font::Icons` is Phosphor regular under pildora).
/// Takes the color of the text around it.
pub fn icon(glyph: &str, size: f32) -> Element<Msg> {
    ui::text(glyph).with(|s| {
        s.font = Some(ui::Font::Icons);
        s.font_size = Some(size);
        s.font_weight = Some(FontWeight::Normal);
    })
}

/// A line of Lexend.
pub fn label(text: impl Into<String>, size: f32, weight: FontWeight) -> Element<Msg> {
    ui::text(text).with(|s| {
        s.font_size = Some(size);
        s.font_weight = Some(weight);
    })
}

/// A line that ends in "…" when it does not fit; starts at the left.
pub fn line(text: impl Into<String>, size: f32, weight: FontWeight) -> Element<Msg> {
    ui::text_with(text, ui::Ellipsize::End, false, None)
        .halign(Align::Start)
        .with(|s| {
            s.font_size = Some(size);
            s.font_weight = Some(weight);
        })
}

// ---------------------------------------------------------------- surfaces

/// 1 px line inside the box (the 12a's `inset 0 0 0 1px`).
pub fn inner_line(color: Color) -> Shadow {
    Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color, inset: true }
}

/// Floating card: panel color, 1 px inner line and the 12a shadow. Its
/// radius is the radius of what is inside plus the padding, so the corners
/// stay concentric. The line is as thick as the bar's at its size (the bar
/// window is scaled by it, popups are not).
pub fn card(child: Element<Msg>, padding: Edges, inner_radius: f32) -> Element<Msg> {
    let pad = padding.top.min(padding.left).min(padding.right).min(padding.bottom);
    let line = Shadow { spread: super::super::bar_factor(), ..inner_line(t::line()) };
    child.with(|s| {
        s.background = Some(t::panel());
        s.color = Some(t::text());
        s.padding = padding;
        s.radius = Radius::all(inner_radius + pad);
        s.shadows = vec![t::shadow(), line];
    })
}

/// The bar's capsule, same surface rules as `card`. Beside the notch it has
/// the pills' shadow: its own doesn't fit in `DOCK_SHADOW`.
pub fn capsule(child: Element<Msg>) -> Element<Msg> {
    let f = super::super::bar_factor();
    let around = if crate::views::notch::on() {
        crate::views::notch::kit::shadows().into_iter().map(|s| Shadow { y: s.y / f, blur: s.blur / f, spread: s.spread / f, ..s }).collect()
    } else {
        vec![t::shadow()]
    };
    child.with(|s| {
        s.background = Some(t::bar());
        s.color = Some(t::text());
        s.radius = Radius::all(t::BAR_RADIUS);
        s.shadows = around;
        s.shadows.push(inner_line(t::line()));
    })
}

/// Small pill of text on the surface color ("US", "ahora").
pub fn badge(text: impl Into<String>, size: f32, height: f32, pad_h: f32) -> Element<Msg> {
    label(text, size, FontWeight::Medium).with(|s| {
        s.height = Some(height);
        s.padding = Edges::vh(0.0, pad_h);
        s.radius = Radius::all(height / 2.0);
        s.background = Some(t::surface());
    })
}

/// The "open" mark: a 3x16 accent bar on the bar's outer edge beside the
/// button whose popup is open. `along` is the bar's main axis direction:
/// vertical bars get a vertical mark.
pub fn open_mark(vertical_bar: bool) -> Element<Msg> {
    let (w, h) = if vertical_bar { (t::MARK_SHORT, t::MARK_LONG) } else { (t::MARK_LONG, t::MARK_SHORT) };
    ui::row(vec![]).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
        s.radius = Radius::all(2.0);
        s.background = Some(t::accent());
    })
}

/// Hover and press of something filled with `base`.
fn states(e: Element<Msg>, base: Color) -> Element<Msg> {
    let over = t::text();
    e.hover(Style { background: Some(base.mix(over, 0.90)), ..Style::new() })
        .pressed(Style { background: Some(base.mix(over, 0.80)), ..Style::new() })
}

/// Hover and press of something with no fill of its own.
pub fn flat_states(e: Element<Msg>) -> Element<Msg> {
    e.hover(Style { background: Some(t::surface()), ..Style::new() })
        .pressed(Style { background: Some(t::surface2()), ..Style::new() })
}

// ---------------------------------------------------------------- buttons

/// Round button: `size` px, an icon of `icon_size` in the middle. `fill`
/// None = flat (surface on hover).
pub fn circle_button(
    key: impl Into<ui::Key>,
    glyph: &str,
    size: f32,
    icon_size: f32,
    fill: Option<Color>,
    msg: Msg,
) -> Element<Msg> {
    let b = ui::row(vec![icon(glyph, icon_size).expand(true)])
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
            s.radius = Radius::all(size / 2.0);
            s.background = fill;
        })
        .halign(Align::Center)
        .valign(Align::Center)
        .on_click(msg)
        .key(key);
    match fill {
        Some(c) => states(b, c),
        None => flat_states(b),
    }
}

/// Toggle of the quick grid: on = 88x48 accent pill, off = 48 px surface
/// circle; its name under it and, when there is one, its real state.
pub fn toggle(
    key: &'static str,
    glyph: &str,
    name: &str,
    state: Option<&str>,
    on: bool,
    msg: Msg,
) -> Element<Msg> {
    let (fill, ink) = if on { (t::accent(), t::on_accent()) } else { (t::surface(), t::text()) };
    // The glyph is named apart: the pill is a plain box that grows or
    // shrinks when the toggle flips (`popup_motion::QS_PILLS`).
    let pill = ui::row(vec![icon(glyph, t::ICON).expand(true).transition(format!("{key}-glyph"))])
        .with(|s| {
            s.width = Some(if on { 88.0 } else { 48.0 });
            s.height = Some(48.0);
            s.radius = Radius::all(24.0);
            s.background = Some(fill);
            s.color = Some(ink);
        })
        .halign(Align::Center)
        .transition(format!("{key}-pill"));
    let mut col = vec![
        states(pill, fill),
        label(name, t::BODY, FontWeight::Medium).with(|s| {
            s.margin.top = 8.0;
            s.height = Some(16.0);
        }),
    ];
    if let Some(state) = state.filter(|s| !s.is_empty()) {
        col.push(
            ui::text_with(state, ui::Ellipsize::End, false, Some(18)).with(|s| {
                s.font_size = Some(11.5);
                s.height = Some(16.0);
                s.color = Some(t::text2());
            }),
        );
    }
    ui::column(col).valign(Align::Start).on_click(msg).key(key)
}

/// Segmented selector: one row on the surface, the chosen option an
/// accent pill. Each option: (text, chosen, message, share of the width);
/// `width` is the selector's outer width.
pub fn segmented(width: f32, options: Vec<(String, bool, Msg, f32)>) -> Element<Msg> {
    segmented_glide(width, options, None)
}

/// `segmented` whose accent pill glides from the option chosen before to
/// the new one (`ui::tween` key `glide`, "<window>/<what>") when the choice
/// changes, without a view transition of its window. The pill is a box of
/// its own behind the texts, so they never move.
pub fn segmented_glide(width: f32, options: Vec<(String, bool, Msg, f32)>, glide: Option<&str>) -> Element<Msg> {
    let total: f32 = options.iter().map(|o| o.3).sum::<f32>().max(0.01);
    let inner = width - 8.0;
    let widths: Vec<f32> = options.iter().map(|o| (inner * o.3 / total).floor()).collect();
    let chosen = options.iter().position(|o| o.1);
    // Names for the pill and the row of names, one pair per control: the
    // glide's key, else its first option (two controls of a window differ).
    let name = glide.map_or_else(|| format!("pl-seg-{}", options.first().map_or("", |o| o.0.as_str())), str::to_owned);
    let at = chosen.map(|c| glide.map_or(c as f32, |k| ui::tween::value(k, c as f32, ui::tween::DEFAULT_MS)));
    let items = options
        .into_iter()
        .enumerate()
        .map(|(i, (text, on, msg, _))| {
            // The ink follows the pill: a name turns as the pill reaches it.
            let cover = at.map_or(0.0, |at| slide_cover(at, i));
            let e = label(text, t::BODY, if cover >= 0.5 { FontWeight::Medium } else { FontWeight::Normal })
                .with(|s| {
                    s.height = Some(32.0);
                    s.width = Some(widths[i]);
                    s.color = Some(t::on_accent().mix(t::text2(), cover));
                })
                .on_click(msg)
                .key(format!("pl_seg_{i}"));
            if on {
                e
            } else {
                e.hover(Style { color: Some(t::text()), ..Style::new() })
            }
        })
        .collect();
    let mut layers = Vec::new();
    if let Some(at) = at {
        let (x, w) = slide_box(&widths, 0.0, at);
        layers.push(
            ui::row(vec![])
                .with(|s| {
                    s.width = Some(w);
                    s.height = Some(32.0);
                    s.radius = Radius::all(16.0);
                    s.background = Some(t::accent());
                    s.margin.left = x;
                })
                .halign(Align::Start)
                .valign(Align::Center)
                // Under the names even while a view transition moves it.
                .transition_under(format!("{name}-on")),
        );
    }
    // The names are named too, after the pill: drawn over it even while a
    // view transition moves the pill.
    layers.push(ui::row(items).transition(format!("{name}-names")));
    ui::overlay(layers).with(|s| {
        s.width = Some(width);
        s.background = Some(t::surface());
        s.radius = Radius::all(20.0);
        s.padding = Edges::all(4.0);
    })
}

/// How much of option `i` a selection box gliding at `at` (as in
/// `slide_box`) covers, 0 to 1: the option's ink turns with it instead of
/// before it arrives.
pub fn slide_cover(at: f32, i: usize) -> f32 {
    (1.0 - (at - i as f32).abs()).clamp(0.0, 1.0)
}

/// Left edge and width of a selection box over options `widths` wide and
/// `gap` apart, at option `at` (between two while it glides).
pub fn slide_box(widths: &[f32], gap: f32, at: f32) -> (f32, f32) {
    let Some(last) = widths.len().checked_sub(1) else {
        return (0.0, 0.0);
    };
    let at = at.clamp(0.0, last as f32);
    let i = (at.floor() as usize).min(last);
    let j = (i + 1).min(last);
    let f = at - i as f32;
    let x = |k: usize| widths[..k].iter().map(|w| w + gap).sum::<f32>();
    (x(i) + (x(j) - x(i)) * f, widths[i] + (widths[j] - widths[i]) * f)
}

// ---------------------------------------------------------------- slider

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p.anti_alias = true;
    p
}

/// Rounded rectangle path (cubic corners).
fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    const K: f32 = 0.447_715;
    let (x1, y1) = (x + w, y + h);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x1 - r, y);
    pb.cubic_to(x1 - r * K, y, x1, y + r * K, x1, y + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r * K, x1 - r * K, y1, x1 - r, y1);
    pb.line_to(x + r, y1);
    pb.cubic_to(x + r * K, y1, x, y1 - r * K, x, y1 - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r * K, x + r * K, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill(pm: &mut Pixmap, path: Option<Path>, c: Color) {
    if let Some(p) = path {
        pm.fill_path(&p, &paint(c), FillRule::Winding, Transform::identity(), None);
    }
}

fn gen_of(h: impl Hash) -> u64 {
    let mut s = std::collections::hash_map::DefaultHasher::new();
    h.hash(&mut s);
    s.finish()
}

/// Draw a slider into a `w`x`h` device-pixel canvas `lh` logical px tall.
fn draw_slider(w: u32, h: u32, lh: f32, v: f32, colors: [Color; 5]) -> Option<Pixmap> {
    let [track, edge, fill_c, thumb, line] = colors;
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let s = h as f32 / lh;
    let (wf, hf) = (w as f32, h as f32);
    let (tw, th, tr) = (t::THUMB_W * s, t::THUMB_H * s, t::TRACK * s);
    let cy = hf / 2.0;
    // The empty track inside a 1 px outline (same 6 px overall); the fill
    // covers it where the value is.
    let o = s.max(1.0).min(tr / 3.0);
    fill(&mut pm, rrect(0.0, cy - tr / 2.0, wf, tr, tr / 2.0), edge);
    fill(&mut pm, rrect(o, cy - tr / 2.0 + o, wf - 2.0 * o, tr - 2.0 * o, tr / 2.0 - o), track);
    let x = (v.clamp(0.0, 1.0) * wf).round();
    if x > 0.0 {
        fill(&mut pm, rrect(0.0, cy - tr / 2.0, x.max(tr), tr, tr / 2.0), fill_c);
    }
    // Not `clamp`: a canvas narrower than the thumb would panic.
    let cx = x.min(wf - tw / 2.0).max(tw / 2.0);
    let (tx, ty) = (cx - tw / 2.0, cy - th / 2.0);
    fill(&mut pm, rrect(tx, ty, tw, th, th / 2.0), line);
    let b = t::THUMB_LINE * s;
    fill(&mut pm, rrect(tx + b, ty + b, tw - 2.0 * b, th - 2.0 * b, th / 2.0 - b), thumb);
    Some(pm)
}

/// The 12a slider: 6 px track (the empty part outlined), accent fill and
/// a 24x20 thumb with a 2 px accent outline. Drag or wheel; `glide` is the `ui::tween` key (window
/// name first) so changes from outside slide like the other sliders.
pub fn slider(
    glide: String,
    value: f32,
    height: f32,
    on_change: impl Fn(f32) -> Msg + Send + Sync + 'static,
) -> Element<Msg> {
    let shown = ui::tween::value(&glide, value.clamp(0.0, 1.0), ui::tween::DEFAULT_MS);
    let colors = [t::surface2(), t::track_line(), t::accent(), t::text(), t::accent()];
    let gen = gen_of((shown.to_bits(), height.to_bits(), colors));
    let on_change = std::sync::Arc::new(on_change);
    let drag = {
        let (f, glide) = (on_change.clone(), glide.clone());
        move |d: Drag| {
            ui::tween::touch(&glide);
            if d.phase == DragPhase::End && !(0.0..=1.0).contains(&d.x) {
                return f(d.x.clamp(0.0, 1.0));
            }
            f(d.x.clamp(0.0, 1.0))
        }
    };
    let scroll = {
        let f = on_change.clone();
        move |d: ScrollDir| {
            let step = if d == ScrollDir::Up { 0.05 } else { -0.05 };
            f((value + step).clamp(0.0, 1.0))
        }
    };
    ui::canvas(gen, move |w, h| draw_slider(w, h, height, shown, colors))
        .with(|s| s.height = Some(height))
        .on_drag(drag)
        .on_scroll(scroll)
        .key(glide)
}

// ---------------------------------------------------------------- ring and images

fn draw_ring(w: u32, h: u32, lw: f32, v: f32, stroke: f32, track: Color, fill_c: Color) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let s = w as f32 / lw;
    let sw = stroke * s;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let r = (w.min(h) as f32 - sw) / 2.0;
    let st = Stroke { width: sw, line_cap: LineCap::Round, ..Default::default() };
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        pm.stroke_path(&p, &paint(track), &Stroke { width: sw, ..Default::default() }, Transform::identity(), None);
    }
    let v = v.clamp(0.0, 1.0);
    if v > 0.0 {
        // Clockwise from 12 o'clock, in short cubic segments.
        let mut pb = PathBuilder::new();
        let steps = (v * 64.0).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let a = -std::f32::consts::FRAC_PI_2 + v * std::f32::consts::TAU * i as f32 / steps as f32;
            let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(p) = pb.finish() {
            pm.stroke_path(&p, &paint(fill_c), &st, Transform::identity(), None);
        }
    }
    Some(pm)
}

/// Progress ring with round ends, `size` px, starting at 12 o'clock.
pub fn ring(value: f32, size: f32, stroke: f32, track: Color, fill_c: Color) -> Element<Msg> {
    let gen = gen_of((value.to_bits(), size.to_bits(), stroke.to_bits(), track, fill_c));
    ui::canvas(gen, move |w, h| draw_ring(w, h, size, value, stroke, track, fill_c))
        .expand(false)
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
}

/// Round picture (avatar, cover) with its 1 px inner outline.
pub fn round_image(path: impl Into<PathBuf>, size: f32) -> Element<Msg> {
    let img = ui::image(path, true).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all(size / 2.0);
    });
    let outline = ui::row(vec![]).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all(size / 2.0);
        s.shadows = vec![inner_line(t::image_line())];
    });
    ui::overlay(vec![img, outline])
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
        .halign(Align::Center)
        .valign(Align::Center)
}

/// Cover inside a progress ring: `size` outside, the picture `inset` px in.
pub fn ringed_cover(cover: Option<PathBuf>, value: f32, size: f32, stroke: f32, inset: f32) -> Element<Msg> {
    let inner = size - 2.0 * inset;
    let picture = match cover {
        Some(p) => round_image(p, inner),
        None => ui::row(vec![icon(MUSIC, inner * 0.45).expand(true)])
            .with(|s| {
                s.width = Some(inner);
                s.height = Some(inner);
                s.radius = Radius::all(inner / 2.0);
                s.background = Some(t::surface());
                s.color = Some(t::text2());
            })
            .halign(Align::Center)
            .valign(Align::Center),
    };
    ui::overlay(vec![ring(value, size, stroke, t::surface2(), t::accent()), picture]).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
    })
}

// ---------------------------------------------------------------- placement

/// "a. m." / "p. m." as the 12a writes them ("AM" / "PM" in English).
pub fn meridiem(pm: bool) -> &'static str {
    if pm {
        crate::settings::tr("p. m.", "PM")
    } else {
        crate::settings::tr("a. m.", "AM")
    }
}

/// Space between a popup and the ends of the screen along the bar: the
/// bar's own `GAP` at its size (Ajustes → Barra → Tamaño), so a popup at
/// either end lines up with the capsule.
pub fn popup_gap() -> f32 {
    t::ends().0 * super::super::bar_factor()
}

/// Put a popup beside the bar: 12 px from it and from the screen edges.
/// `along` places it on the bar's main axis (Start = top or left, End =
/// bottom or right); `offset` moves it further along that axis (to line
/// it up with a button of the bar).
pub fn place(st: &State, along: Align, offset: f32, panel: Element<Msg>) -> Element<Msg> {
    let side = super::super::popup_spacer_left();
    let top = super::super::popup_spacer_top();
    let g = popup_gap();
    let (pad, h, v) = match st.pos {
        BarPos::Left => (Edges::trbl(g + offset, g, g, side), Align::Start, along),
        BarPos::Right => (Edges::trbl(g + offset, side, g, g), Align::End, along),
        BarPos::Top => (Edges::trbl(top, g, g, g + offset), along, Align::Start),
        BarPos::Bottom => (Edges::trbl(g, g, top, g + offset), along, Align::End),
    };
    ui::row(vec![panel.expand(true).halign(h).valign(v)]).with(|s| s.padding = pad)
}

/// Main-axis offset (logical px from the start of the screen) of the bar
/// button keyed `key`, minus `before` (so a popup can line up with it).
pub fn bar_anchor(st: &State, screen: ui::Screen, key: &str) -> Option<(f32, f32)> {
    let f = super::super::bar_factor();
    let horizontal = st.pos.horizontal();
    let (w, h) = if horizontal {
        (screen.width as f32 / f, super::super::top_dock() / f)
    } else {
        (super::super::left_dock() / f, screen.height as f32 / f)
    };
    let bar = if horizontal { super::bar::horizontal(st, screen) } else { super::bar::vertical(st, screen) };
    let (x, y, bw, bh) = ui::locate(&bar, w, h, key)?;
    Some(if horizontal { (x * f, bw * f) } else { (y * f, bh * f) })
}

/// `make()`'s popup beside the bar centered on the bar element keyed
/// `key` (kept inside the screen); None when the bar has no such element.
/// `make` builds it twice: once to measure it.
pub fn place_on(st: &State, screen: ui::Screen, key: &str, make: impl Fn() -> Element<Msg>) -> Option<Element<Msg>> {
    let (at, len) = bar_anchor(st, screen, key)?;
    let probe = ui::row(vec![make().key("pl_place_probe").halign(Align::Start).valign(Align::Start)]);
    let horizontal = st.pos.horizontal();
    let size = ui::locate(&probe, 4000.0, 4000.0, "pl_place_probe").map_or(0.0, |r| if horizontal { r.2 } else { r.3 });
    let length = if horizontal { screen.width as f32 } else { screen.height as f32 };
    let g = popup_gap();
    let max = (length - size - 2.0 * g).max(0.0);
    let offset = (at + len / 2.0 - size / 2.0 - g).max(0.0).min(max);
    Some(place(st, Align::Start, offset, make()))
}

// ---------------------------------------------------------------- glyphs

// Phosphor (regular and bold share code points).
pub const BELL: &str = "\u{e0ce}";
pub const BELL_SLASH: &str = "\u{e0d4}";
pub const WIFI: &str = "\u{e4ea}";
pub const WIFI_MEDIUM: &str = "\u{e4ee}";
pub const WIFI_LOW: &str = "\u{e4ec}";
pub const WIFI_SLASH: &str = "\u{e4f2}";
pub const WIFI_X: &str = "\u{e4f4}";
pub const ETHERNET: &str = "\u{edde}";
pub const SPEAKER: &str = "\u{e44a}";
pub const SPEAKER_LOW: &str = "\u{e44c}";
pub const SPEAKER_NONE: &str = "\u{e44e}";
pub const SPEAKER_X: &str = "\u{e45c}";
pub const SUN: &str = "\u{e472}";
pub const MOON: &str = "\u{e330}";
pub const MIC: &str = "\u{e326}";
pub const MIC_SLASH: &str = "\u{e328}";
pub const BLUETOOTH: &str = "\u{e0da}";
pub const BLUETOOTH_SLASH: &str = "\u{e0de}";
pub const SUN_HORIZON: &str = "\u{e5b6}";
pub const LOCK: &str = "\u{e2fa}";
pub const POWER: &str = "\u{e3da}";
pub const CLOCK: &str = "\u{e19a}";
pub const CLOUD_SUN: &str = "\u{e540}";
pub const LIGHTNING: &str = "\u{e2de}";
pub const X: &str = "\u{e4f6}";
pub const MUSIC: &str = "\u{e33c}";
pub const PREV: &str = "\u{e5a4}";
pub const NEXT: &str = "\u{e5a6}";
pub const PLAY: &str = "\u{e3d0}";
pub const PAUSE: &str = "\u{e39e}";
pub const SCAN: &str = "\u{ebb6}";
pub const TRASH: &str = "\u{e4a6}";
pub const CLIPBOARD: &str = "\u{e196}";
pub const MONITOR: &str = "\u{e32e}";
pub const IMAGE: &str = "\u{e2ca}";
pub const EYEDROPPER: &str = "\u{e568}";
pub const GEAR: &str = "\u{e270}";
pub const USER: &str = "\u{e4c4}";
pub const CLOUD: &str = "\u{e1aa}";
pub const CLOUD_FOG: &str = "\u{e53c}";
pub const CLOUD_RAIN: &str = "\u{e1b4}";
pub const CLOUD_LIGHTNING: &str = "\u{e1b2}";
pub const CLOUD_SNOW: &str = "\u{e1b8}";
pub const CLOUD_MOON: &str = "\u{e53e}";

/// Phosphor glyph of a WMO weather code (Open-Meteo), day or night.
pub fn weather_glyph(code: i64, day: bool) -> &'static str {
    match code {
        0 if day => SUN,
        0 => MOON,
        1..=2 if day => CLOUD_SUN,
        1..=2 => CLOUD_MOON,
        3 => CLOUD,
        45 | 48 => CLOUD_FOG,
        71..=77 | 85 | 86 => CLOUD_SNOW,
        95..=99 => CLOUD_LIGHTNING,
        51..=67 | 80..=82 => CLOUD_RAIN,
        _ => CLOUD,
    }
}

// ---------------------------------------------------------------- drawn media glyphs

/// The 12a's media glyphs, drawn on a 24 grid: prev / next (filled
/// triangle and a bar) and pause (two bars). Phosphor's are outlines.
#[derive(Clone, Copy, Hash, PartialEq)]
pub enum MediaGlyph {
    Prev,
    Next,
    Pause,
}

fn draw_media(w: u32, h: u32, g: MediaGlyph, c: Color) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let s = w.min(h) as f32 / 24.0;
    let (ox, oy) = ((w as f32 - 24.0 * s) / 2.0, (h as f32 - 24.0 * s) / 2.0);
    let p = |x: f32, y: f32| (ox + x * s, oy + y * s);
    let mut bars = PathBuilder::new();
    let line = |pb: &mut PathBuilder, x: f32, y0: f32, y1: f32| {
        let (a, b) = (p(x, y0), p(x, y1));
        pb.move_to(a.0, a.1);
        pb.line_to(b.0, b.1);
    };
    let tri = match g {
        MediaGlyph::Prev => {
            line(&mut bars, 6.5, 6.0, 18.0);
            Some([p(18.0, 6.5), p(18.0, 17.5), p(10.2, 12.0)])
        }
        MediaGlyph::Next => {
            line(&mut bars, 17.5, 6.0, 18.0);
            Some([p(6.0, 6.5), p(6.0, 17.5), p(13.8, 12.0)])
        }
        MediaGlyph::Pause => {
            line(&mut bars, 9.0, 6.0, 18.0);
            line(&mut bars, 15.0, 6.0, 18.0);
            None
        }
    };
    let width = if g == MediaGlyph::Pause { 2.4 } else { 1.75 } * s;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    if let Some(path) = bars.finish() {
        pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
    }
    if let Some([a, b, d]) = tri {
        let mut pb = PathBuilder::new();
        pb.move_to(a.0, a.1);
        pb.line_to(b.0, b.1);
        pb.line_to(d.0, d.1);
        pb.close();
        if let Some(path) = pb.finish() {
            pm.fill_path(&path, &paint(c), FillRule::Winding, Transform::identity(), None);
            pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
        }
    }
    Some(pm)
}

/// A drawn media glyph, `size` px, in `color`.
pub fn media_glyph(g: MediaGlyph, size: f32, color: Color) -> Element<Msg> {
    let gen = gen_of((g, size.to_bits(), color));
    ui::canvas(gen, move |w, h| draw_media(w, h, g, color))
        .expand(false)
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
        .halign(Align::Center)
        .valign(Align::Center)
}
