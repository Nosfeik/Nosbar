//! What the lock draws, as `ui` element trees in four independent blocks so
//! a keystroke only repaints the field: the clock with the date and avatar,
//! the password field with its status lines, the battery/layout pill (top
//! right) and the media controls (bottom, only with an active player).
//! Only the monitor under the pointer gets them; the rest show the background.
//!
//! The field never sees the password, only how many dots to draw.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use super::state::{Lock, Tone};
use crate::theme;
use crate::ui::glass::Behind;
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, Font, FontWeight, Radius, Shadow};

/// Physical rectangle in root coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl R {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersect(&self, o: R) -> R {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        R { x, y, w: (r - x).max(0), h: (b - y).max(0) }
    }
    pub fn intersects(&self, o: R) -> bool {
        !self.intersect(o).is_empty()
    }
}

/// Logical sizes of the blocks.
pub const HEADER: (f32, f32) = (900.0, 300.0);
/// Wider than its pill: what PAM says of a locked account goes in one line under it.
pub const FIELD: (f32, f32) = (600.0, 132.0);
pub const STATUS: (f32, f32) = (360.0, 48.0);
pub const MEDIA: (f32, f32) = (560.0, 84.0);
const GAP: f32 = 10.0;
const EDGE: f32 = 24.0;
/// The password pill inside FIELD.
const FIELD_W: f32 = 340.0;
const FIELD_H: f32 = 52.0;
const MAX_DOTS: usize = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Header,
    Field,
    Status,
    Media,
}

pub const BLOCKS: [Block; 4] = [Block::Header, Block::Field, Block::Status, Block::Media];

impl Block {
    pub fn size(self) -> (f32, f32) {
        match self {
            Block::Header => HEADER,
            Block::Field => FIELD,
            Block::Status => STATUS,
            Block::Media => MEDIA,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub header: R,
    pub field: R,
    pub status: R,
    pub media: R,
    /// Logical size each block is rendered at: its design size, narrower on
    /// a monitor smaller than that (so it stays centered on it).
    pub logical: [(f32, f32); 4],
}

impl Layout {
    pub fn get(&self, b: Block) -> R {
        match b {
            Block::Header => self.header,
            Block::Field => self.field,
            Block::Status => self.status,
            Block::Media => self.media,
        }
    }

    pub fn logical(&self, b: Block) -> (f32, f32) {
        self.logical[b as usize]
    }
}

/// Where the blocks go on monitor `mon` at scale factor `f`: clock and field
/// in a column a little above the middle, status in the top right corner,
/// media at the bottom (below the field on short screens).
pub fn layout(mon: R, f: f32) -> Layout {
    let px = |v: f32| (v * f).round() as i32;
    let fit = |(w, h): (f32, f32)| (w.min(mon.w as f32 / f).floor(), h.min(mon.h as f32 / f).floor());
    let logical = BLOCKS.map(|b| fit(b.size()));
    let size = |b: Block| {
        let (w, h) = logical[b as usize];
        (px(w), px(h))
    };
    let (hw, hh) = size(Block::Header);
    let (fw, fh) = size(Block::Field);
    let (sw, sh) = size(Block::Status);
    let (mw, mh) = size(Block::Media);
    let gap = px(GAP);
    let edge = px(EDGE);
    let column = hh + gap + fh;
    let top = mon.y + (((mon.h - column) as f32) * 0.42).round().max(0.0) as i32;
    let center = |w: i32| mon.x + (mon.w - w) / 2;
    let header = R { x: center(hw), y: top, w: hw, h: hh };
    let field = R { x: center(fw), y: header.bottom() + gap, w: fw, h: fh };
    let status = R { x: (mon.right() - edge - sw).max(mon.x), y: mon.y + edge.min(mon.h - sh).max(0), w: sw, h: sh };
    let mut my = mon.bottom() - edge - mh;
    if my < field.bottom() + gap {
        my = (field.bottom() + gap).min(mon.bottom() - mh);
    }
    let media = R { x: center(mw), y: my, w: mw, h: mh };
    Layout { header, field, status, media, logical }
}

// ---------------------------------------------------------------- data

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: f64,
    pub status: String,
}

impl Battery {
    /// From `services::sys::battery_now()` (null without a battery).
    pub fn from_json(v: &serde_json::Value) -> Option<Self> {
        Some(Self {
            percent: v.get("percent")?.as_f64()?.clamp(0.0, 100.0),
            status: v.get("status").and_then(|s| s.as_str()).unwrap_or("Unknown").to_string(),
        })
    }

    /// Same glyphs as the bar (views/battery.rs).
    pub fn icon(&self) -> &'static str {
        let icons = ["󰁺", "󰁻", "󰁼", "󰁽", "󰁾", "󰁿", "󰂀", "󰂁", "󰂂", "󰁹"];
        let charging = ["󰢜", "󰂆", "󰂇", "󰂈", "󰢝", "󰂉", "󰢞", "󰂊", "󰂋", "󰂅"];
        let i = ((self.percent / 10.0).round() as usize).saturating_sub(1).min(9);
        if self.status == "Full" || (self.status == "Charging" && self.percent >= 100.0) {
            "󰂄"
        } else if self.status == "Charging" {
            charging[i]
        } else if self.percent < 10.0 {
            "󱃍"
        } else {
            icons[i]
        }
    }

    fn low(&self) -> bool {
        self.percent < 20.0 && self.status == "Discharging"
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub icon: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

impl Media {
    /// The bar's `media` topic: the preferred player, if it plays or is paused.
    pub fn from_topic(v: &serde_json::Value) -> Option<Self> {
        let p = &v["preferred"];
        let name = p["name"].as_str().unwrap_or("");
        let status = p["status"].as_str().unwrap_or("");
        if name.is_empty() || !(status == "Playing" || status == "Paused") {
            return None;
        }
        let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
        Some(Self {
            title: s("title"),
            artist: s("artist"),
            icon: s("icon"),
            playing: status == "Playing",
            can_prev: p["canPrev"].as_bool().unwrap_or(false),
            can_next: p["canNext"].as_bool().unwrap_or(false),
        })
    }
}

/// Everything the blocks show.
pub struct Model<'a> {
    pub lock: &'a Lock,
    pub now: Instant,
    /// Shake the field on a wrong password (Config::motion).
    pub motion: bool,
    pub en: bool,
    pub clock: String,
    pub date: String,
    pub avatar: Option<PathBuf>,
    pub caps: bool,
    pub layout: String,
    pub battery: Option<Battery>,
    pub media: Option<Media>,
}

// ---------------------------------------------------------------- blocks

const ICON_LOCK: &str = "\u{f033e}";
const ICON_CAPS: &str = "\u{f0632}";
const ICON_KEYBOARD: &str = "\u{f030c}";
const ICON_USER: &str = "\u{f0004}";
const ICON_PREV: &str = "\u{F04AE}";
const ICON_PAUSE: &str = "\u{F03E6}";
const ICON_PLAY: &str = "\u{F040D}";
const ICON_NEXT: &str = "\u{F04AD}";

/// A block drawn, over what is behind it if the theme is of glass; `r`: where it goes.
pub(super) fn render(el: Element<()>, (w, h): (f32, f32), scale: ui::scale::Scale, glass: Option<&Arc<Behind>>, r: R) -> Result<tiny_skia::Pixmap, String> {
    match glass {
        Some(behind) => ui::render_over(el, w as u32, h as u32, scale, behind, (r.x, r.y)),
        None => ui::render_pixmap_scaled(el, w as u32, h as u32, scale),
    }
}

/// The text that is not the first thing read: `much` clearer, or on glass the color of it
/// that reads there.
fn second(much: f32) -> Color {
    if theme::is_glass() { theme::tone(|t| t.dim) } else { theme::fg().transparentize(much) }
}

fn text_shadow() -> Option<Shadow> {
    // On glass what is behind never gets so light that it is needed.
    (!theme::is_light() && !theme::is_glass()).then_some(Shadow {
        x: 0.0,
        y: 2.0,
        blur: 8.0,
        spread: 0.0,
        color: Color::rgba(0, 0, 0, 110),
        inset: false,
    })
}

fn label(s: impl Into<String>, size: f32) -> Element<()> {
    ui::text(s).with(|st| {
        st.font_size = Some(size);
        st.text_shadow = text_shadow();
    })
}

/// Translucent pill, the bar's floating widget look over the wallpaper.
fn pill(child: Element<()>, radius: f32) -> Element<()> {
    if theme::is_glass() {
        // The screen is the pane, and this a hollow in it.
        return child.with(|s| {
            s.fill(ui::Fill::well(theme::notch_pane()));
            s.radius = Radius::all(radius);
            s.color = Some(theme::fg());
        });
    }
    child.with(|s| {
        s.background = Some(theme::bg().alpha(if theme::is_light() { 0.6 } else { 0.5 }));
        s.radius = Radius::all(radius);
        s.shadows = vec![theme::inset_border_pub(theme::fg().transparentize(0.9))];
        s.color = Some(theme::fg());
    })
}

/// What warns. On glass, with something of the text in it: it is said on the bare pane, where
/// the tone alone is on the edge of what reads.
fn warns(c: Color) -> Color {
    if theme::is_glass() { c.mix(theme::fg(), 0.88) } else { theme::readable_text(c) }
}

fn tone_color(t: Tone) -> Color {
    match t {
        Tone::Normal => second(0.15),
        Tone::Warn => warns(theme::yellow()),
        Tone::Error => warns(theme::red()),
    }
}

/// Clock, date and avatar.
pub fn header(m: &Model) -> Element<()> {
    let clock = label(m.clock.clone(), 92.0).with(|s| s.color = Some(theme::fg()));
    let date = label(m.date.clone(), 20.0).with(|s| {
        s.color = Some(second(0.12));
        s.margin = Edges::trbl(0.0, 0.0, 26.0, 0.0);
    });
    const AV: f32 = 112.0;
    let ring = vec![
        Shadow { x: 0.0, y: 4.0, blur: 14.0, spread: 0.0, color: Color::rgba(0, 0, 0, 90), inset: false },
        theme::inset_border_pub(theme::fg().transparentize(0.75)),
    ];
    let avatar = match &m.avatar {
        Some(p) => ui::overlay(vec![
            ui::image(p.clone(), true).with(|s| {
                s.width = Some(AV);
                s.height = Some(AV);
                s.radius = Radius::all(AV / 2.0);
            }),
            // The ring goes over the picture.
            ui::row(Vec::<Element<()>>::new()).with(|s| {
                s.width = Some(AV);
                s.height = Some(AV);
                s.radius = Radius::all(AV / 2.0);
                s.shadows = vec![ring[1]];
            }),
        ])
        .with(|s| {
            s.radius = Radius::all(AV / 2.0);
            // (On glass nothing floats over the pane; and its block ends where it does.)
            s.shadows = if theme::is_glass() { Vec::new() } else { vec![ring[0]] };
        }),
        None => pill(label(ICON_USER, 56.0), AV / 2.0).with(|s| {
            s.width = Some(AV);
            s.height = Some(AV);
        }),
    }
    .halign(Align::Center)
    .valign(Align::Start);
    ui::column(vec![
        clock.halign(Align::Center),
        date.halign(Align::Center),
        avatar,
    ])
    .halign(Align::Center)
    .valign(Align::End)
}

/// Password pill (dots, shake, red when wrong) and the status lines.
pub fn field(m: &Model) -> Element<()> {
    let l = m.lock;
    let wrong = l.is_wrong();
    let verifying = l.phase == super::state::Phase::Verifying;
    let dots = l.dots();
    let red = warns(theme::red());
    let fg = theme::fg();
    let center: Element<()> = if dots == 0 {
        let hint = crate::i18n::either(m.en, "Escribe tu contraseña", "Enter your password");
        ui::text(hint).with(|s| {
            s.font_size = Some(15.0);
            s.color = Some(second(0.45));
        })
    } else {
        let shown = "\u{2022}".repeat(dots.min(MAX_DOTS));
        ui::text(shown).with(|s| {
            s.font_size = Some(26.0);
            s.color = Some(if wrong {
                red
            } else if verifying {
                second(0.5)
            } else {
                fg
            });
        })
    };
    let side = |glyph: &str, color: Color| {
        ui::text(glyph.to_string()).with(|s| {
            s.font_size = Some(20.0);
            s.color = Some(color);
            s.width = Some(28.0);
        })
    };
    let border = if wrong {
        // As a line, on glass the red of a text is too pale.
        if theme::is_glass() { crate::views::notch::kit::alarm() } else { red }
    } else if dots > 0 && !verifying {
        if theme::is_glass() { theme::notch_ink() } else { theme::accent() }
    } else {
        fg.transparentize(0.85)
    };
    let caps = if m.caps {
        side(ICON_CAPS, warns(theme::yellow()))
    } else {
        side(" ", Color::TRANSPARENT)
    };
    let offset = if m.motion { l.shake(m.now) } else { 0.0 };
    let margin_left = (FIELD.0 - FIELD_W) / 2.0 + offset;
    let input = pill(
        ui::row(vec![side(ICON_LOCK, second(0.4)), center.expand(true), caps]),
        FIELD_H / 2.0,
    )
    .with(|s| {
        s.width = Some(FIELD_W);
        s.height = Some(FIELD_H);
        s.padding = Edges::vh(0.0, 14.0);
        s.margin = Edges::trbl(0.0, 0.0, 10.0, margin_left);
        if theme::is_glass() {
            return;
        }
        s.shadows = vec![
            Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: if wrong || dots > 0 { 2.0 } else { 1.0 }, color: border, inset: true },
            Shadow { x: 0.0, y: 3.0, blur: 12.0, spread: 0.0, color: Color::rgba(0, 0, 0, 70), inset: false },
        ];
    })
    .halign(Align::Start);
    let input = if theme::is_glass() { drop_of(input, (wrong || dots > 0).then_some(border)) } else { input };
    let mut rows = vec![input];
    for (text, tone) in l.status_lines(m.now, m.caps, m.en).into_iter().take(3) {
        rows.push(
            ui::text_with(text, Ellipsize::End, false, None)
                .with(|s| {
                    s.font_size = Some(14.0);
                    s.color = Some(tone_color(tone));
                    s.text_shadow = text_shadow();
                    s.max_width = Some(FIELD.0 - 8.0);
                    s.margin = Edges::trbl(2.0, 0.0, 0.0, 0.0);
                })
                .halign(Align::Center),
        );
    }
    ui::column(rows).valign(Align::Start)
}

/// The field on glass: a capsule of clear glass with the veil of any field in it. `line`: the
/// color of its edge, as it is written in or was wrong.
fn drop_of(mut veil: Element<()>, line: Option<Color>) -> Element<()> {
    // (Its shadow goes up too, and the block of the field ends there.)
    let margin = Edges { top: 8.0, ..std::mem::replace(&mut veil.style.margin, Edges::ZERO) };
    (veil.style.width, veil.style.height) = (None, None);
    veil.style.fill(crate::views::notch::kit::groove(Color::TRANSPARENT));
    if let Some(color) = line {
        veil.style.shadows = vec![Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, color, inset: true }];
    }
    let veil = veil.halign(Align::Fill).valign(Align::Fill);
    ui::overlay(vec![veil]).halign(Align::Start).with(|s| {
        (s.width, s.height, s.margin) = (Some(FIELD_W), Some(FIELD_H), margin);
        s.fill(theme::notch_surface());
        s.radius = Radius::all(FIELD_H / 2.0);
    })
}

/// Keyboard layout and battery, top right. None when there is nothing.
pub fn status(m: &Model) -> Option<Element<()>> {
    let mut items = Vec::new();
    let item = |icon: &str, text: String, color: Color| {
        ui::row(vec![
            ui::text(icon.to_string()).with(|s| {
                s.font_size = Some(17.0);
                s.color = Some(color);
                s.margin = Edges::trbl(0.0, 7.0, 0.0, 0.0);
            }),
            ui::text(text).with(|s| {
                s.font_size = Some(14.0);
                s.font_weight = Some(FontWeight::Bold);
            }),
        ])
    };
    if !m.layout.is_empty() {
        items.push(item(ICON_KEYBOARD, m.layout.clone(), theme::fg()));
    }
    if let Some(b) = &m.battery {
        let color = if b.low() { warns(theme::red()) } else { theme::fg() };
        items.push(item(b.icon(), format!("{:.0}%", b.percent), color));
    }
    if items.is_empty() {
        return None;
    }
    Some(
        pill(ui::row(items).spacing(16.0), 18.0)
            .with(|s| s.padding = Edges::vh(7.0, 16.0))
            .halign(Align::End)
            .valign(Align::Start),
    )
}

/// Keys of the media buttons, for hit testing (`ui::locate`).
pub const MEDIA_KEYS: [(&str, &str); 3] = [("lock-prev", "prev"), ("lock-play", "play-pause"), ("lock-next", "next")];

/// Title, artist and prev / play-pause / next. None without a player.
pub fn media(m: &Model) -> Option<Element<()>> {
    let p = m.media.as_ref()?;
    let fg = theme::fg();
    // On glass it is as big as what is clicked everywhere else.
    let side = if theme::is_glass() { 48.0 } else { 42.0 };
    let button = |glyph: &str, key: &str, enabled: bool| {
        ui::text(glyph.to_string())
            .with(|s| {
                s.font_size = Some(24.0);
                s.color = Some(if enabled { fg } else if theme::is_glass() { theme::tone(|t| t.text3) } else { fg.transparentize(0.65) });
                s.width = Some(side);
                s.height = Some(side);
                s.radius = Radius::all(side / 2.0);
                if key == "lock-play" {
                    s.background = Some(if theme::is_glass() { theme::notch_common() } else { fg.transparentize(0.88) });
                }
            })
            .key(key)
    };
    let titles = ui::column(vec![
        ui::text_with(if p.title.is_empty() { "—".to_string() } else { p.title.clone() }, Ellipsize::End, false, None)
            .with(|s| {
                s.font_size = Some(15.0);
                s.font_weight = Some(FontWeight::Bold);
            })
            .halign(Align::Start),
        ui::text_with(p.artist.clone(), Ellipsize::End, false, None)
            .with(|s| {
                s.font_size = Some(13.0);
                s.color = Some(second(0.35));
            })
            .halign(Align::Start),
    ])
    .valign(Align::Center)
    .expand(true)
    .with(|s| s.max_width = Some(300.0));
    let icon = ui::text(if p.icon.is_empty() { "\u{f075a}".to_string() } else { p.icon.clone() }).with(|s| {
        s.font_size = Some(22.0);
        s.width = Some(30.0);
        s.margin = Edges::trbl(0.0, 10.0, 0.0, 0.0);
    });
    let row = ui::row(vec![
        icon,
        titles,
        button(ICON_PREV, "lock-prev", p.can_prev),
        button(if p.playing { ICON_PAUSE } else { ICON_PLAY }, "lock-play", true),
        button(ICON_NEXT, "lock-next", p.can_next),
    ])
    .spacing(4.0);
    Some(
        pill(row, 24.0)
            .with(|s| {
                s.padding = Edges::vh(10.0, 16.0);
                s.max_width = Some(MEDIA.0 - 8.0);
                s.font = Some(Font::Sans);
            })
            .halign(Align::Center)
            .valign(Align::Center),
    )
}

/// Build a block (None = nothing to draw there).
pub fn block(b: Block, m: &Model) -> Option<Element<()>> {
    match b {
        Block::Header => Some(header(m)),
        Block::Field => Some(field(m)),
        Block::Status => status(m),
        Block::Media => media(m),
    }
}

/// Media button under the logical point (x, y) of the media block, rendered
/// at the logical size `(w, h)`.
pub fn media_hit(m: &Model, (w, h): (f32, f32), x: f32, y: f32) -> Option<&'static str> {
    let el = media(m)?;
    MEDIA_KEYS.iter().find_map(|(key, cmd)| {
        let (bx, by, bw, bh) = ui::locate(&el, w, h, key)?;
        (x >= bx && x < bx + bw && y >= by && y < by + bh).then_some(*cmd)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::notch::loose_shots as glass;

    /// Every state of it, over the worst wallpaper there can be: what it says reads, and what
    /// is pressed is as big as anywhere.
    #[test]
    fn it_reads_on_glass() {
        let px = glass::worst();
        for t in [theme::Theme::Dark, theme::Theme::Light] {
            glass::on_glass(t, || {
                let recipe = super::super::background::recipe().unwrap();
                let behind = Arc::new(Behind::of(&px, (2560, 1600), (0, 0), 1.25, &recipe, None));
                let now = Instant::now();
                for state in ["idle", "typing", "wrong", "caps", "wait"] {
                    let mut lock = Lock::new();
                    if state != "idle" {
                        lock.type_text("password");
                    }
                    if matches!(state, "wrong" | "wait") {
                        lock.failures = if state == "wait" { 3 } else { 0 };
                        let _ = lock.submit(now);
                        lock.failed(now - std::time::Duration::from_millis(1500), &["The account is locked due to 3 failed logins.".into()]);
                        lock.tick(now);
                    }
                    let m = Model {
                        lock: &lock,
                        now,
                        motion: false,
                        en: true,
                        clock: "10:42".into(),
                        date: "Tuesday, December 29".into(),
                        avatar: None,
                        caps: state == "caps",
                        layout: "US".into(),
                        battery: Some(Battery { percent: 12.0, status: "Discharging".into() }),
                        media: Some(Media { title: "Midnight City".into(), artist: "M83".into(), playing: true, can_prev: true, can_next: true, ..Media::default() }),
                    };
                    let places = layout(R { x: 0, y: 0, w: 2560, h: 1600 }, 1.25);
                    for b in BLOCKS {
                        let r = places.get(b);
                        let view = || block(b, &m).unwrap_or_else(ui::spacer);
                        for (c, glyph, text) in glass::reads(&behind, &view, places.logical(b), (r.x, r.y)) {
                            assert!(c >= if glyph { 3.0 } else { 4.5 }, "{t:?} {state} {b:?}: «{text}» {c:.2}");
                        }
                    }
                    for (key, _) in MEDIA_KEYS {
                        let (_, _, w, h) = ui::locate(&media(&m).unwrap(), MEDIA.0, MEDIA.1, key).unwrap();
                        assert!(w >= 45.0 && h >= 45.0, "{key}: {w}x{h}");
                    }
                }
            });
        }
    }

    fn inside(r: R, mon: R) -> bool {
        r.x >= mon.x && r.y >= mon.y && r.right() <= mon.right() && r.bottom() <= mon.bottom()
    }

    #[test]
    fn blocks_fit_and_do_not_overlap() {
        for (mon, f) in [
            (R { x: 0, y: 0, w: 2560, h: 1600 }, 1.6),
            (R { x: 2560, y: 0, w: 1920, h: 1080 }, 1.0),
            (R { x: 0, y: 0, w: 1024, h: 768 }, 1.0),
            (R { x: 100, y: 50, w: 1280, h: 720 }, 1.0),
            // Narrower than the header: it shrinks and stays centered.
            (R { x: 640, y: 0, w: 640, h: 800 }, 1.0),
            (R { x: 0, y: 0, w: 800, h: 1280 }, 1.6),
        ] {
            let l = layout(mon, f);
            for b in BLOCKS {
                let (lw, lh) = l.logical(b);
                assert!(lw <= b.size().0 && lh <= b.size().1);
                assert_eq!((l.get(b).w, l.get(b).h), ((lw * f).round() as i32, (lh * f).round() as i32));
            }
            let all = [l.header, l.field, l.status, l.media];
            for r in all {
                assert!(inside(r, mon), "{r:?} outside {mon:?}");
            }
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    assert!(!a.intersects(*b), "{a:?} overlaps {b:?} on {mon:?}");
                }
            }
            // Column and media centered horizontally.
            for r in [l.header, l.field, l.media] {
                assert!((r.x - mon.x - (mon.right() - r.right())).abs() <= 1);
            }
            assert!(l.field.y > l.header.y);
            assert!(l.media.y >= l.field.bottom());
            assert_eq!(l.status.right(), mon.right() - (EDGE * f).round() as i32);
        }
        let l = layout(R { x: 0, y: 0, w: 2560, h: 1600 }, 1.6);
        assert_eq!((l.header.w, l.header.h), (1440, 480));
        // A bit above the middle.
        let mid = (l.header.y + l.field.bottom()) / 2;
        assert!(mid < 800 && mid > 600, "{mid}");
    }

    #[test]
    fn media_only_for_active_players() {
        let topic = |status: &str| {
            serde_json::json!({"preferred": {"name": "mpv", "status": status, "title": "Song",
                "artist": "Band", "canNext": true, "canPrev": false, "icon": ""}})
        };
        assert!(Media::from_topic(&topic("Stopped")).is_none());
        assert!(Media::from_topic(&serde_json::json!({"preferred": {"name": ""}})).is_none());
        let m = Media::from_topic(&topic("Playing")).unwrap();
        assert!(m.playing && m.can_next && !m.can_prev);
        assert_eq!(m.title, "Song");
        assert!(!Media::from_topic(&topic("Paused")).unwrap().playing);
    }

    #[test]
    fn battery_glyphs() {
        let b = |p: f64, s: &str| Battery { percent: p, status: s.into() };
        assert_eq!(b(100.0, "Full").icon(), "󰂄");
        assert_eq!(b(45.0, "Discharging").icon(), "󰁾");
        assert_eq!(b(5.0, "Discharging").icon(), "󱃍");
        assert!(b(15.0, "Discharging").low());
        assert!(!b(15.0, "Charging").low());
        let j = serde_json::json!({"percent": 85.0, "status": "Charging"});
        assert_eq!(Battery::from_json(&j), Some(b(85.0, "Charging")));
        assert_eq!(Battery::from_json(&serde_json::Value::Null), None);
    }

    #[test]
    fn media_buttons_are_hit_tested() {
        let lock = Lock::new();
        let m = Model {
            lock: &lock,
            now: Instant::now(),
            motion: true,
            en: true,
            clock: "10:58 AM".into(),
            date: String::new(),
            avatar: None,
            caps: false,
            layout: "US".into(),
            battery: None,
            media: Some(Media { title: "T".into(), playing: true, can_next: true, can_prev: true, ..Default::default() }),
        };
        let el = media(&m).unwrap();
        let (x, y, w, h) = ui::locate(&el, MEDIA.0, MEDIA.1, "lock-play").unwrap();
        assert_eq!(media_hit(&m, MEDIA, x + w / 2.0, y + h / 2.0), Some("play-pause"));
        let (x, y, w, h) = ui::locate(&el, MEDIA.0, MEDIA.1, "lock-next").unwrap();
        assert_eq!(media_hit(&m, MEDIA, x + w / 2.0, y + h / 2.0), Some("next"));
        assert_eq!(media_hit(&m, MEDIA, 1.0, 1.0), None);
        // Every block builds.
        for b in BLOCKS {
            if b != Block::Status {
                assert!(block(b, &m).is_some(), "{b:?}");
            }
        }
    }
}
