//! Tray. The idea of a chevron that opens a grid of icons, and its sizes, are
//! Ambxst's; the code is written against `ui::element`. The bar only shows
//! a chevron pill; clicking it opens a small popup anchored to the chevron
//! with every item in a grid (up to 5 columns). The chevron points to where
//! the popup opens and flips while it is open. No visible items: no pill.
use super::{BarPos, Msg, State, LEFT_DOCK, TOP_RESERVED};
use crate::services::tray::{Action, Item};
use crate::theme::{self, gaps};
use crate::ui;
use serde_json::Value;
use ui::{Align, Edges, Element};

/// Popup window name (`nosbar toggle systray`).
pub const POPUP: &str = "systray";
/// View-transition name of its panel (a box that grows with the icons).
pub const PANEL: &str = "systray-panel";
/// Key of the bar's tray button: the popup and the menus hang off it.
pub(crate) const CHEVRON_KEY: &str = "tray-chevron";
/// Ambxst: 20 px chevron box, 20 px icons 8 px apart, 10 px popup padding,
/// at most 5 columns. Its caret is Phosphor-Bold at 14 px; the thinner
/// Nerd Font chevron needs 18 px to look the same size.
const CHEVRON: f32 = 20.0;
const CARET: f32 = 18.0;
const ICON: f32 = 20.0;
const GAP: f32 = 8.0;
const PAD: f32 = 10.0;
const COLUMNS: usize = 5;
/// Space between the bar's panel and the tray popup (and its menu). The
/// other popups keep eww's wider spacer; this one hangs off the chevron.
const BAR_GAP: f32 = 8.0;
// Nerd Fonts md-chevron-{down,left,right,up} (Ambxst: Phosphor carets).
const DOWN: &str = "\u{f0140}";
const LEFT: &str = "\u{f0141}";
const RIGHT: &str = "\u{f0142}";
const UP: &str = "\u{f0143}";

/// Items shown (Passive ones are hidden).
pub fn items(st: &State) -> Vec<Item> {
    let items: Vec<Item> =
        serde_json::from_value(st.topic("tray")["items"].clone()).unwrap_or_default();
    items.into_iter().filter(Item::visible).collect()
}

pub(super) fn icon(i: &Item) -> Element<Msg> {
    // What the service already made readable on this background.
    let ready = if theme::is_light() { &i.icon.light } else { &i.icon.dark };
    let found = || i.icon.png_path.as_ref().map(std::path::PathBuf::from).or_else(|| {
        let name = i.icon.name.as_deref().unwrap_or("");
        // App-private themes commonly supply a flat directory.
        let local = i.icon.theme_path.as_ref().and_then(|d| {
            ["png", "svg"]
                .iter()
                .map(|ext| std::path::Path::new(d).join(format!("{name}.{ext}")))
                .find(|p| p.is_file())
        });
        local.or_else(|| lookup(name)).or_else(|| lookup("application-x-executable"))
    });
    let icon = match ready.as_ref().map(std::path::PathBuf::from).or_else(|| found().map(readable)) {
        Some(path) => ui::image(path, false),
        // Not even the generic icon: the title's initial, not a hole.
        None => {
            let initial = i.title.chars().find(|c| c.is_alphanumeric()).map_or('?', |c| c.to_ascii_uppercase());
            ui::row(vec![ui::text(initial.to_string()).with(|s| {
                s.font_size = Some(ICON * 0.6);
                s.color = Some(theme::fg());
            })])
            .halign(Align::Center)
            .valign(Align::Center)
            .with(|s| {
                s.radius = ui::Radius::all(ICON / 2.0);
                s.background = Some(theme::hover());
            })
        }
    };
    icon.with(|s| {
        s.width = Some(ICON);
        s.height = Some(ICON);
    })
}

thread_local! {
    /// Icon name → its file (None: not in any theme).
    static FOUND: std::cell::RefCell<std::collections::HashMap<String, Option<std::path::PathBuf>>> =
        Default::default();
    /// (icon file, ink) → what to draw on a light background.
    static INKED: std::cell::RefCell<std::collections::HashMap<(std::path::PathBuf, [u8; 3]), std::path::PathBuf>> =
        Default::default();
}

/// A freedesktop icon name to a file, the way the engine looks icons up.
fn lookup(name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Some(std::path::PathBuf::from(name)).filter(|p| p.is_file());
    }
    FOUND.with(|f| {
        f.borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| {
                let theme = std::env::var("NOSBAR_ICON_THEME").ok().or_else(freedesktop_icons::default_theme_gtk);
                theme
                    .and_then(|t| freedesktop_icons::lookup(name).with_size(32).with_theme(&t).find())
                    .or_else(|| freedesktop_icons::lookup(name).with_size(32).find())
                    .or_else(|| {
                        ["png", "svg"]
                            .iter()
                            .map(|ext| std::path::PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}")))
                            .find(|p| p.is_file())
                    })
            })
            .clone()
    })
}

/// Tray icons are drawn for dark panels: mostly white ones (Telegram,
/// Discord) vanish on a light one. In light mode those get a copy with
/// their white in the text color; colored parts (a red dot) stay.
fn readable(path: std::path::PathBuf) -> std::path::PathBuf {
    if !theme::is_light() {
        return path;
    }
    let c = theme::fg();
    let ink = [c.r, c.g, c.b];
    INKED.with(|m| {
        m.borrow_mut()
            .entry((path.clone(), ink))
            .or_insert_with(|| inked(&path, ink).unwrap_or_else(|| path.clone()))
            .clone()
    })
}

/// Near white: light and without color.
fn pale(px: &[u8]) -> bool {
    let (lo, hi) = (px[0].min(px[1]).min(px[2]), px[0].max(px[1]).max(px[2]));
    lo >= 190 && hi - lo <= 40
}

/// Paints the near-white pixels of straight RGBA `px` in `ink` when most
/// of the icon is near white; false (and untouched) otherwise.
fn ink_white(px: &mut [u8], ink: [u8; 3]) -> bool {
    let solid: Vec<_> = px.chunks_exact(4).filter(|p| p[3] >= 128).collect();
    let white = solid.iter().filter(|p| pale(p)).count();
    if solid.is_empty() || white * 10 < solid.len() * 6 {
        return false;
    }
    for p in px.chunks_exact_mut(4).filter(|p| pale(p)) {
        p[..3].copy_from_slice(&ink);
    }
    true
}

/// The icon's straight RGBA (SVGs drawn at 64 px).
fn rgba(path: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    if !crate::services::util::is_picture(path) {
        return None;
    }
    let svg = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if !svg {
        let img = image::open(path).ok()?.into_rgba8();
        return Some((img.width(), img.height(), img.into_raw()));
    }
    let tree = resvg::usvg::Tree::from_data(&std::fs::read(path).ok()?, &Default::default()).ok()?;
    let k = 64.0 / tree.size().width().max(tree.size().height());
    let mut pm = tiny_skia::Pixmap::new(64, 64)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let data = pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    Some((64, 64, data.collect()))
}

/// The copy for a light background, None when the icon reads well as is.
fn inked(path: &std::path::Path, ink: [u8; 3]) -> Option<std::path::PathBuf> {
    let (w, h, mut px) = rgba(path)?;
    if !ink_white(&mut px, ink) {
        return None;
    }
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (path, ink, std::fs::metadata(path).and_then(|m| m.modified()).ok()).hash(&mut hash);
    let dir = crate::services::util::cache_dir().join("tray");
    std::fs::create_dir_all(&dir).ok()?;
    let out = dir.join(format!("ink-{:016x}.png", hash.finish()));
    if !out.exists() {
        image::save_buffer(&out, &px, w, h, image::ColorType::Rgba8).ok()?;
    }
    Some(out)
}

fn item(i: Item) -> Element<Msg> {
    let key = format!("{}{}", i.service, i.path);
    let scroll_key = key.clone();
    // Half the grid gap on each side, so the hover highlight covers the gap.
    ui::row(vec![icon(&i)])
        .with(|s| {
            s.padding = Edges::all(GAP / 2.0);
            s.radius = ui::Radius::all(6.0);
        })
        .hover(ui::Style {
            background: Some(theme::hover()),
            ..Default::default()
        })
        .tooltip(i.title)
        .key(format!("tray-{key}"))
        .transition(format!("tray-item-{key}"))
        .on_click(Msg::Tray(key.clone(), Action::Activate))
        .on_middle_click(Msg::Tray(key.clone(), Action::Secondary))
        .on_right_click(Msg::Tray(key, Action::Menu(0)))
        .on_scroll(move |d| {
            Msg::Tray(
                scroll_key.clone(),
                Action::Scroll(if d == ui::ScrollDir::Up { 120 } else { -120 }),
            )
        })
}

/// Chevron pill for the bar, `None` without visible items.
pub fn bar(st: &State, vertical: bool) -> Option<Element<Msg>> {
    if items(st).is_empty() {
        return None;
    }
    let open = super::notch::side::shows(st, POPUP);
    // Points to where the popup opens; flipped while open (Ambxst rotates it 180°).
    // With the bar on the right or at the bottom the popup opens the other way.
    let flip = open != matches!(st.pos, super::BarPos::Right | super::BarPos::Bottom);
    let glyph = match (vertical, flip) {
        (true, false) => RIGHT,
        (true, true) => LEFT,
        (false, false) => DOWN,
        (false, true) => UP,
    };
    // Vertical bar: Phosphor-Bold carets, like the rest of its icons.
    let (glyph, font, size) = match (vertical, flip) {
        (true, false) => ("\u{e13a}", Some(ui::Font::Icons), CARET * 0.85),
        (true, true) => ("\u{e138}", Some(ui::Font::Icons), CARET * 0.85),
        _ => (glyph, None, CARET),
    };
    let caret = ui::text(glyph)
        .with(|s| {
            s.font = font;
            s.font_size = Some(size);
            // White like the rest of the bar (design 2), not the accent blue.
            s.color = Some(theme::fg());
            s.opacity = if open { 1.0 } else { 0.8 };
        })
        .halign(Align::Center)
        .valign(Align::Center);
    let highlight = theme::hover();
    let chevron = ui::row(vec![caret.expand(true)])
        .with(|s| {
            s.min_width = Some(CHEVRON);
            s.min_height = Some(CHEVRON);
            s.radius = ui::Radius::all(6.0);
            if open {
                s.background = Some(highlight);
            }
        })
        .hover(ui::Style {
            background: Some(highlight),
            ..Default::default()
        })
        .key(super::notch::side::named("tray", CHEVRON_KEY))
        .tooltip(crate::settings::tr("Bandeja del sistema", "System tray"))
        .on_click(Msg::Toggle(POPUP));
    let (normal, _, _) = theme::button(false, theme::PANEL_BUTTON_RADIUS);
    Some(
        ui::row(vec![chevron.expand(true)])
            .style(normal)
            .with(|s| s.padding = Edges::all(4.0)),
    )
}

fn bar_gap() -> f32 {
    if super::notch::on() { super::EDGE } else { BAR_GAP }
}

/// Where the overflow popup sits: (x, y, w, h) of its outer box, the
/// floating_widget margin included, in screen coordinates.
pub(super) fn popup_box(st: &State, screen: ui::Screen) -> (f32, f32, f32, f32) {
    let n = items(st).len();
    let cols = n.clamp(1, COLUMNS);
    let rows = n.div_ceil(cols).max(1);
    let cell = ICON + GAP;
    let pad = PAD - GAP / 2.0;
    let w = cols as f32 * cell + 2.0 * (pad + gaps());
    let h = rows as f32 * cell + 2.0 * (pad + gaps());
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    match st.pos {
        BarPos::Top | BarPos::Bottom => {
            // The bar tree is laid out unscaled; its size setting scales it by f.
            let f = super::bar_factor();
            let bar = super::bar::horizontal_on(st, screen);
            let x = ui::locate(&bar, sw / f, TOP_RESERVED as f32, CHEVRON_KEY)
                .map_or(sw - w, |(x, _, cw, _)| (x + cw / 2.0) * f - w / 2.0);
            let y = super::top_reserved() + bar_gap() - gaps();
            let y = if st.pos == BarPos::Bottom { sh - y - h } else { y };
            (x.clamp(0.0, (sw - w).max(0.0)).round(), y, w, h)
        }
        BarPos::Left | BarPos::Right => {
            let f = super::bar_factor();
            let bar = super::bar::vertical_on(st, screen);
            let y = ui::locate(&bar, LEFT_DOCK as f32, sh / f, CHEVRON_KEY)
                .map_or(sh - h, |(_, y, _, ch)| (y + ch / 2.0) * f - h / 2.0);
            let x = super::left_reserved() + bar_gap() - gaps();
            let x = if st.pos == BarPos::Right { sw - x - w } else { x };
            (x, y.clamp(0.0, (sh - h).max(0.0)).round(), w, h)
        }
    }
}

/// Overflow popup: the item grid centred on the chevron along the bar.
pub fn popup(st: &State, screen: ui::Screen) -> Element<Msg> {
    let items = items(st);
    let cols = items.len().clamp(1, COLUMNS);
    let rows = items.len().div_ceil(cols).max(1);
    let mut it = items.into_iter();
    let grid = (0..rows)
        .map(|_| ui::row(it.by_ref().take(cols).map(item).collect()))
        .collect();
    let cell = ICON + GAP;
    let pad = PAD - GAP / 2.0;
    // Outer box of the panel, floating_widget margin included.
    let w = cols as f32 * cell + 2.0 * (pad + gaps());
    let h = rows as f32 * cell + 2.0 * (pad + gaps());
    let panel = ui::column(grid)
        .style(theme::floating_widget(true, pad))
        .with(|s| s.radius = ui::Radius::all(theme::RADII))
        .on_click(Msg::Many(vec![]))
        .transition(PANEL)
        .halign(Align::Start)
        .valign(Align::Start);
    // `st.screen` only changes on RandR events; the engine passes the real size.
    let (x, y, _, _) = popup_box(st, screen);
    debug_assert!(w > 0.0 && h > 0.0);
    let padding = Edges::trbl(y, 0.0, 0.0, x);
    ui::row(vec![panel.expand(true)])
        .with(|s| s.padding = padding)
        .on_click(Msg::Close(POPUP))
}
fn rows(node: &Value, key: &str, depth: usize, out: &mut Vec<Element<Msg>>) {
    if depth > 16 {
        return;
    }
    for n in super::notch::pop_tray::entries(node) {
        if n["separator"] == true {
            out.push(ui::row(vec![]).with(|s| {
                s.height = Some(1.0);
                s.background = Some(theme::popover_border_color());
                s.margin = Edges::all(4.0);
            }));
            continue;
        }
        let id = n["id"].as_i64().unwrap_or(0) as i32;
        let enabled = n["enabled"] != false;
        let toggle = n["toggle"].as_str().unwrap_or("");
        let mark = if n["checked"] == true {
            if toggle == "radio" {
                "●"
            } else {
                "✓"
            }
        } else {
            " "
        };
        let label = n["label"]
            .as_str()
            .unwrap_or("")
            .replace("__", "\0")
            .replace('_', "")
            .replace('\0', "_");
        let submenu =
            n["submenu"] == true || n["children"].as_array().is_some_and(|a| !a.is_empty());
        let mut row = ui::row(vec![
            ui::text(mark).with(|s| s.width = Some(18.0)),
            ui::text(label).halign(Align::Start).expand(true),
            ui::text(if submenu { "›" } else { "" }),
        ])
        .with(|s| {
            s.padding = Edges::trbl(6.0, 10.0, 6.0, 10.0 + depth as f32 * 10.0);
            s.radius = ui::Radius::all(5.0);
            if !enabled {
                s.opacity = 0.45;
            }
        });
        row = row.key(format!("tray_menu_item_{id}"));
        if enabled {
            row = row
                .hover(ui::Style {
                    background: Some(theme::hover()),
                    ..Default::default()
                })
                .on_click(if submenu {
                    Msg::Tray(key.into(), Action::Menu(id))
                } else {
                    Msg::Many(vec![
                        Msg::Tray(key.into(), Action::Click(id)),
                        Msg::Close("tray_menu"),
                    ])
                });
            // What an entry does is up to the app: it may quit it.
            row = if submenu { row } else { row.on_release() };
        }
        out.push(row);
    }
}
pub fn menu(st: &State, screen: ui::Screen) -> Element<Msg> {
    let data = st.topic("tray_menu");
    let mut children = vec![ui::text(data["title"].as_str().unwrap_or("")).with(|s| {
        s.font_weight = Some(ui::FontWeight::Bold);
        s.padding = Edges::all(6.0);
    })];
    if data["root"]["id"].as_i64().unwrap_or(0) != 0 {
        children.push(
            ui::text(crate::settings::tr("‹ Atrás", "‹ Back"))
                .on_click(Msg::Tray(
                    data["key"].as_str().unwrap_or("").into(),
                    Action::Menu(0),
                ))
                .key("tray_menu_back")
                .with(|s| s.padding = Edges::all(6.0)),
        );
    }
    rows(
        &data["root"],
        data["key"].as_str().unwrap_or(""),
        0,
        &mut children,
    );
    let content = ui::column(children);
    let count = data["root"]["children"].as_array().map_or(0, Vec::len);
    let content = if count > 12 {
        ui::scroll("tray-menu-scroll", content)
            .with(|s| s.height = Some((screen.height as f32 - 130.0).max(120.0)))
    } else {
        content
    }
    // A submenu slides in like a page; the panel follows its size (FLIP).
    .transition(super::popup_motion::TRAY_PAGE);
    // The managed transparent canvas receives Escape. Only its outside
    // area closes the popup; the panel consumes clicks on disabled rows/gaps.
    let panel = ui::row(vec![content.expand(true)])
        .style(theme::floating_widget(true, 6.0))
        .on_click(Msg::Many(vec![]))
        .with(|s| {
            s.min_width = Some(220.0);
            s.max_width = Some(420.0);
        })
        .transition(super::popup_motion::TRAY_PANEL);
    // Opening the menu closes the overflow popup (one popup at a time), so
    // the menu takes its place by the bar: same edge, and its bottom (vertical
    // bar, the tray is low on the screen) or top (top bar) lined up with it.
    let (x, y, w, h) = popup_box(st, screen);
    let right = (screen.width as f32 - (x + w)).max(0.0);
    let bottom = (screen.height as f32 - (y + h)).max(0.0);
    let (padding, halign, valign) = match st.pos {
        BarPos::Left => (Edges::trbl(0.0, 0.0, bottom, x), Align::Start, Align::End),
        BarPos::Top => (Edges::trbl(y, 0.0, 0.0, x), Align::Start, Align::Start),
        BarPos::Right | BarPos::Bottom => (Edges::trbl(0.0, right, bottom, 0.0), Align::End, Align::End),
    };
    ui::row(vec![panel.halign(halign).valign(valign).expand(true)])
    .with(|s| s.padding = padding)
    .on_click(Msg::Close("tray_menu"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10×10 of `fill` with a 3×3 red dot in a corner.
    fn picture(fill: [u8; 4]) -> Vec<u8> {
        (0..100).flat_map(|i| if i % 10 < 3 && i / 10 < 3 { [220, 30, 40, 255] } else { fill }).collect()
    }

    #[test]
    fn white_icons_take_the_ink_and_keep_their_colors() {
        let ink = [31, 31, 31];
        // Telegram-like: white, a red dot, soft edges.
        let mut white = picture([250, 250, 250, 255]);
        white[4 * 99..].copy_from_slice(&[255, 255, 255, 90]);
        assert!(ink_white(&mut white, ink));
        assert_eq!(white[4 * 55..4 * 56], [31, 31, 31, 255]);
        assert_eq!(white[4 * 99..], [31, 31, 31, 90]);
        assert_eq!(white[..4], [220, 30, 40, 255]);
        // A colored icon, and a dark one, read fine on light: untouched.
        for fill in [[40, 120, 230, 255], [30, 30, 30, 255]] {
            let mut px = picture(fill);
            assert!(!ink_white(&mut px, ink));
            assert_eq!(px, picture(fill));
        }
    }

    #[test]
    fn an_icon_missing_from_every_theme_still_shows_something() {
        let item: Item = serde_json::from_value(serde_json::json!({"id": "1", "service": ":1.1", "path": "/x",
            "title": "obs", "status": "Active", "icon": {"name": "no-such-icon-anywhere-xyz"}}))
        .unwrap();
        // A file that exists (the generic icon) or the title's initial;
        // never the name the engine cannot find, which paints nothing.
        let ink = crate::ui::probe::Probe::new().ink(&icon(&item), 40.0, 40.0);
        assert!(!ink.is_empty());
        for i in ink {
            match i.what.split_once(':') {
                Some(("image", path)) => assert!(std::path::Path::new(path).is_file(), "{path}"),
                Some(("text", t)) => assert_eq!(t, "O"),
                _ => panic!("{}", i.what),
            }
        }
    }
}
