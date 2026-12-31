//! Ajustes → Temas: the themes there are, each drawn in its own colors, and the
//! page where one is made. A theme starts from two colors (`theme::derive` works out
//! the rest) and what is changed is in effect at once, on everything that is open;
//! the sample beside the colors is made of the pieces themselves.
//!
//! The file is written when the pointer lets go: closing the window, or the shell,
//! loses nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::notch::kit::{self as k, g};
use super::notch::pieces::{self as p, size, Is, Over};
use super::notch::wallpapers::accent_with;
use super::settings::{row_width, Group, WINDOW};
use super::settings_look as look;
use super::pildora::widgets::{EYEDROPPER, GEAR};
use super::{Msg, ShellApp, State};
use crate::services::dominant::hsv;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme::skin::{hex, Material, Modes, Role, Side, Surface};
use crate::theme::{self as t, schemes, store, Pair, Palette, Skin, Tones, Veil};
use crate::ui::{self, tween, Align, Color, Drag, DragPhase, Edges, Effect, Element, Font, FontWeight, Nav, Pointer, PointerPhase, Radius, ScrollDir, Style};

pub const ID: &str = "themes";
pub const GROUPS: &[Group] = &[
    (("", ""), &["theme", "theme_light", "theme_dark", "notch_palette"]),
    (("Acento", "Accent"), &["notch_accent", "notch_accent_apps"]),
];
/// The row of the page that is this one, and the ones that wait while a theme is
/// being made: its light and its dark are what `theme` says.
pub fn hides(id: &str) -> bool {
    // One accent is no choice.
    if id == "notch_accent" && matches!(t::palette(), Palette::Own(_)) && t::palette().tones().accents.len() == 1 {
        return true;
    }
    editing().is_some() && GROUPS.iter().flat_map(|(_, ids)| *ids).any(|i| *i == id) && !["theme", "notch_palette"].contains(&id)
}

const PENCIL: &str = "\u{e3b4}";
const REDO: &str = "\u{e036}"; // arrow-clockwise
const EXPORT: &str = "\u{eaf0}";
const IMPORT: &str = "\u{e20c}";
/// Back to what is worked out.
const AUTO: &str = "\u{e6b6}"; // magic-wand

/// The colors of a theme that are chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    Background,
    Accent,
    Second,
    Role(Role),
}

/// What is chosen of a glass: how clear it is, and how much light there is in its rim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glass {
    Clear,
    Light,
}
impl Glass {
    const ALL: [Self; 2] = [Self::Clear, Self::Light];
    fn name(self) -> &'static str {
        match self {
            Self::Clear => tr("Transparencia", "Transparency"),
            Self::Light => tr("Luz del borde", "Edge light"),
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Clear => "settings_theme_glass_clear",
            Self::Light => "settings_theme_glass_light",
        }
    }
    /// 0..=1, and back.
    fn of(self, s: &Surface) -> f32 {
        match self {
            Self::Clear => s.clear(),
            Self::Light => place(Surface::HIGHLIGHT, s.highlight),
        }
    }
    fn put(self, s: &mut Surface, v: f32) {
        match self {
            Self::Clear => s.set_clear(v),
            // What a file says is short.
            Self::Light => s.highlight = (along(Surface::HIGHLIGHT, v) * 100.0).round() / 100.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    New,
    Edit,
    Leave,
    Undo,
    Redo,
    Duplicate,
    Delete,
    Restore,
    Spot(Spot),
    /// The colors one by one.
    More(bool),
    /// Over the shades of a hue, and over the hues.
    Shade(Spot, Drag),
    Hue(Spot, Drag),
    Material(Material),
    Glass(Glass, Pointer),
    Hex(Spot, String),
    Name(String),
    /// Not chosen any more: worked out, or gone.
    Auto(Spot),
    /// From the screen.
    Pick(Spot),
    Wallpaper,
    Paste,
    Import,
    Export,
    /// The colors of a wallpaper, of a file or of the clipboard, in a text.
    Taken(String),
    /// A new theme, from the file of somebody.
    Brought(PathBuf),
    /// The file of a broken one, in the editor of the desktop.
    Mend(PathBuf),
    /// Something went wrong.
    Wrong(String),
}

/// What there was before a change, and what kind of change it was: the letters of
/// a name are one.
struct Before {
    skin: Skin,
    typed: bool,
}

struct Ui {
    /// The theme on the page.
    editing: Option<&'static str>,
    seed: Spot,
    role: Option<Role>,
    more: bool,
    /// The hue and the shade that were picked: a black has neither.
    picked: HashMap<Spot, (u32, (f32, f32, f32))>,
    /// What is in the field while it is not a color.
    draft: Option<(Spot, String)>,
    before: Vec<Before>,
    /// What was undone, the last one at the end.
    after: Vec<Skin>,
    /// Shown and not in its file yet.
    moving: bool,
    /// Which of the glass is in the hand, and how far from the pointer.
    held: Option<(Glass, f32)>,
    /// The last one that was deleted, and whether it was in use.
    gone: Option<(String, Skin, bool)>,
    /// Who the color of the screen is for.
    wants: Option<Spot>,
    /// The window opens again as it was.
    back: bool,
    wrong: Option<String>,
}
impl Default for Ui {
    fn default() -> Self {
        Self {
            editing: None,
            seed: Spot::Background,
            role: None,
            more: false,
            picked: HashMap::new(),
            draft: None,
            before: Vec::new(),
            after: Vec::new(),
            moving: false,
            held: None,
            gone: None,
            wants: None,
            back: false,
            wrong: None,
        }
    }
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}
fn ui_mut<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

/// As it is when the window opens: on the list, with what is in the folder now.
pub fn reset_ui() {
    if ui_mut(|u| std::mem::take(&mut u.back)) {
        return;
    }
    let (slug, moving) = ui_mut(|u| (u.editing, u.moving));
    if let Some(skin) = slug.filter(|_| moving).and_then(store::loaded) {
        said(store::save(slug.unwrap_or_default(), skin.skin.clone()));
    }
    ui_mut(|u| *u = Ui::default());
    store::refresh();
}

pub fn editing() -> Option<&'static str> {
    UI.with(|u| u.borrow().editing)
}

fn said(r: Result<(), String>) {
    if let Err(e) = r {
        eprintln!("nosbar: themes: {e}");
        ui_mut(|u| u.wrong = Some(e));
    }
}

fn msg(act: Act) -> Msg {
    Msg::Themes(act)
}

// ---------------------------------------------------------------- the colors

fn half(p: Pair, light: bool) -> u32 {
    if light { p.1 } else { p.0 }
}

fn rgb_of(c: Color) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

/// The color of a spot as it was asked for, and the one there is.
fn colors(skin: &Skin, tones: &Tones, spot: Spot, light: bool) -> Option<(u32, u32)> {
    let (background, accents) = t::asked(skin, light);
    let accent = |i: usize| Some((*accents.get(i)?, half(tones.accents.get(i)?.color, light)));
    match spot {
        Spot::Background => Some((background, half(tones.bg, light))),
        Spot::Accent => accent(0),
        Spot::Second => accent(1),
        Spot::Role(r) => {
            let used = half(r.of(tones), light);
            Some((skin.side(light).roles.get(&r).copied().unwrap_or(used), used))
        }
    }
}

/// That spot of `skin` with that color. The other half goes along, unless it has
/// one that somebody chose.
fn paint(skin: &mut Skin, spot: Spot, light: bool, rgb: u32) {
    if let Spot::Role(r) = spot {
        skin.side_mut(light).roles.insert(r, rgb);
        return;
    }
    schemes::loose(skin, light);
    if spot == Spot::Background {
        skin.side_mut(light).background = Some(rgb);
        return;
    }
    for shell in Palette::ALL {
        let of = Skin::of(*shell);
        if skin.side(!light).accents == of.side(!light).accents {
            skin.side_mut(!light).accents.clear();
        }
    }
    let (_, mut all) = t::asked(skin, light);
    let i = usize::from(spot == Spot::Second);
    if i == 1 && all.is_empty() {
        all.push(rgb_of(t::notch_accent()));
    }
    match all.get_mut(i) {
        Some(c) => *c = rgb,
        None => all.push(rgb),
    }
    skin.side_mut(light).accents = all;
}

/// It can go back to be worked out, or be taken away.
fn is_chosen(skin: &Skin, spot: Spot, light: bool) -> bool {
    let (here, there) = (skin.side(light), skin.side(!light));
    match spot {
        Spot::Background => here.background.is_some() && there.background.is_some(),
        Spot::Accent => !here.accents.is_empty() && !there.accents.is_empty(),
        Spot::Second => t::asked(skin, light).1.len() > 1,
        Spot::Role(r) => here.roles.contains_key(&r),
    }
}
fn unchoose(skin: &mut Skin, spot: Spot, light: bool) {
    match spot {
        Spot::Background => skin.side_mut(light).background = None,
        Spot::Accent => skin.side_mut(light).accents.clear(),
        Spot::Second => {
            skin.dark.accents.truncate(1);
            skin.light.accents.truncate(1);
        }
        Spot::Role(r) => {
            skin.side_mut(light).roles.remove(&r);
        }
    }
}

/// A picture with its corners round: `radius` of a box `tall`, both logical.
fn rounded(mut pm: tiny_skia::Pixmap, radius: f32, tall: f32) -> Option<tiny_skia::Pixmap> {
    let (w, h) = (pm.width(), pm.height());
    let path = k::round_rect(0.0, 0.0, w as f32, h as f32, radius * h as f32 / tall)?;
    let mut mask = tiny_skia::Mask::new(w, h)?;
    mask.fill_path(&path, tiny_skia::FillRule::Winding, true, tiny_skia::Transform::identity());
    pm.apply_mask(&mask);
    Some(pm)
}

/// The name of a picture that is painted once and kept.
fn gen(of: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

/// How far saturation and value go where a color is picked: a window of the dark
/// half is dark, and all of the box is for it.
type Reach = ((f32, f32), (f32, f32));
fn reach(spot: Spot, light: bool) -> Reach {
    let surface = spot == Spot::Background || matches!(spot, Spot::Role(r) if r.kind() == t::skin::Kind::Surface);
    match (surface, light) {
        (true, false) => ((0.0, 1.0), (0.0, 0.36)),
        (true, true) => ((0.0, 0.4), (0.7, 1.0)),
        _ => ((0.0, 1.0), (0.0, 1.0)),
    }
}
fn along((a, b): (f32, f32), x: f32) -> f32 {
    a + (b - a) * x.clamp(0.0, 1.0)
}
fn place((a, b): (f32, f32), v: f32) -> f32 {
    ((v - a) / (b - a)).clamp(0.0, 1.0)
}

fn of_hsv((h, s, v): (f32, f32, f32)) -> u32 {
    let f = |n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
    };
    f(5.0) << 16 | f(3.0) << 8 | f(1.0)
}
/// Hue, saturation and value of a color: what was picked, if that is what it is of.
fn shade_of(spot: Spot, rgb: u32) -> (f32, f32, f32) {
    let kept = UI.with(|u| u.borrow().picked.get(&spot).filter(|(c, _)| *c == rgb).map(|(_, p)| *p));
    kept.unwrap_or_else(|| hsv([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]))
}

// ---------------------------------------------------------------- what is done

impl ShellApp {
    /// The page was used.
    pub(super) fn themes(&mut self, act: Act) -> Vec<Effect> {
        let light = t::is_light();
        if !matches!(act, Act::Wrong(_)) {
            ui_mut(|u| u.wrong = None);
        }
        match act {
            Act::New => {
                // Of what the one in use is made of: from a glass, a glass.
                let surface = copy_of(t::palette()).surface;
                let mut skin = Skin { name: store::free_name(tr("Mi tema", "My theme")), surface, ..Skin::default() };
                let (background, accent) = (k::bg(), t::notch_accent());
                *skin.side_mut(light) = Side { background: Some(rgb_of(background)), accents: vec![rgb_of(accent)], ..Side::default() };
                self.new_theme(skin, true)
            }
            Act::Edit => match t::palette() {
                p @ Palette::Own(_) => {
                    let slug = p.as_str();
                    ui_mut(|u| *u = Ui { editing: Some(slug), ..Ui::default() });
                    self.page_turns(1)
                }
                // The shell's stay as they are: what is changed is one of its own.
                shell => self.new_theme(copy_of(shell), true),
            },
            Act::Duplicate => self.new_theme(copy_of(t::palette()), false),
            Act::Leave => {
                if edited().is_some_and(|s| s.name.trim().is_empty()) {
                    let name = store::free_name(tr("Mi tema", "My theme"));
                    self.change(false, move |s| s.name = name);
                }
                self.keep();
                ui_mut(|u| (u.editing, u.before, u.after) = (None, Vec::new(), Vec::new()));
                self.page_turns(-1)
            }
            Act::Undo => {
                let (Some(slug), Some(now)) = (editing(), edited()) else { return Vec::new() };
                let Some(b) = ui_mut(|u| u.before.pop()) else { return Vec::new() };
                ui_mut(|u| (u.draft, u.moving, u.held) = (None, false, None));
                ui_mut(|u| u.after.push(now));
                said(store::save(slug, b.skin));
                self.recolor(true)
            }
            Act::Redo => {
                let (Some(slug), Some(now)) = (editing(), edited()) else { return Vec::new() };
                let Some(skin) = ui_mut(|u| u.after.pop()) else { return Vec::new() };
                ui_mut(|u| (u.draft, u.moving, u.held) = (None, false, None));
                ui_mut(|u| u.before.push(Before { skin: now, typed: false }));
                said(store::save(slug, skin));
                self.recolor(true)
            }
            Act::Delete => {
                let own = t::palette();
                let slug = own.as_str();
                let Some(skin) = store::loaded(slug).map(|l| l.skin.clone()) else { return Vec::new() };
                ui_mut(|u| *u = Ui { gone: Some((slug.to_owned(), skin, true)), ..Ui::default() });
                let fx = self.setting_effects("notch.palette", Val::Str(Palette::default().as_str().into()));
                said(store::remove(slug));
                fx
            }
            Act::Restore => {
                let Some((slug, skin, used)) = ui_mut(|u| u.gone.take()) else { return Vec::new() };
                said(store::restore(&slug, skin));
                if used { self.setting_effects("notch.palette", Val::Str(slug)) } else { Vec::new() }
            }
            Act::Spot(spot) => {
                ui_mut(|u| {
                    u.draft = None;
                    match spot {
                        Spot::Role(r) => u.role = if u.role == Some(r) { None } else { Some(r) },
                        s => u.seed = s,
                    }
                });
                // One that is not there yet: the accent there is, or, for the second, the
                // other side of the wheel from it.
                let there = editing().and_then(store::loaded).is_some_and(|l| colors(&l.skin, l.tones(), spot, light).is_some());
                if there {
                    return Vec::new();
                }
                let c = t::Lch::of(rgb_of(t::notch_accent()));
                let far = t::Lch { h: c.h + 2.4, c: c.c.max(0.09), ..c };
                let one = if spot == Spot::Second { far } else { c }.rgb();
                self.change(false, move |s| paint(s, spot, light, one))
            }
            Act::More(on) => {
                ui_mut(|u| (u.more, u.role) = (on, None));
                Vec::new()
            }
            Act::Shade(spot, d) => {
                let Some((h, ..)) = self.shade(spot, light) else { return Vec::new() };
                let (s, v) = reach(spot, light);
                self.drag(spot, light, d.phase, (h, along(s, d.x), along(v, 1.0 - d.y)))
            }
            Act::Hue(spot, d) => {
                let Some((_, s, v)) = self.shade(spot, light) else { return Vec::new() };
                self.drag(spot, light, d.phase, ((d.x.clamp(0.0, 1.0) * 360.0).min(359.9), s, v))
            }
            Act::Material(material) => self.change(false, move |s| s.surface.material = material),
            Act::Glass(what, p) => self.glass(what, p),
            Act::Hex(spot, text) => {
                if schemes::hexes(&text).len() > 1 {
                    return self.themes(Act::Taken(text));
                }
                match cfg::parse_hex(text.trim()) {
                    Some(rgb) => {
                        ui_mut(|u| u.draft = None);
                        self.choose(spot, light, rgb)
                    }
                    None => {
                        ui_mut(|u| u.draft = Some((spot, text.chars().take(24).collect())));
                        Vec::new()
                    }
                }
            }
            Act::Name(text) => {
                let name = t::skin::clean_name(&text);
                // It is typed: a space at its end is on its way to another word.
                ui_mut(|u| u.draft = None);
                self.change_as(true, false, move |s| s.name = if text.ends_with(' ') { format!("{name} ") } else { name })
            }
            Act::Auto(spot) => {
                if spot == Spot::Second {
                    ui_mut(|u| u.seed = Spot::Accent);
                }
                self.change(false, move |s| unchoose(s, spot, light))
            }
            Act::Pick(spot) => {
                ui_mut(|u| u.wants = Some(spot));
                crate::services::screenshot::reader::next_color(|c| tell("color", c.map_or_else(String::new, |[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))));
                Self::run(vec!["screenshot".into(), "color".into()]);
                Vec::new()
            }
            Act::Wallpaper => {
                let Some(path) = wallpaper(&self.st) else { return Vec::new() };
                std::thread::spawn(move || match schemes::of_image(&path) {
                    Some(skin) => tell("colors", skin.to_toml()),
                    None => tell("wrong", path.display().to_string()),
                });
                Vec::new()
            }
            Act::Paste => match crate::services::clipboard::newest_text() {
                Some(text) => self.themes(Act::Taken(text)),
                // It says so, as with a text that has no colors in it.
                None => self.themes(Act::Taken(String::new())),
            },
            Act::Taken(text) => match schemes::read(&text) {
                Ok(skin) => {
                    ui_mut(|u| (u.draft, u.role) = (None, None));
                    // One of only one half is shown as it is.
                    let paper = skin.modes == Modes::Both && skin.dark.background.is_none() && skin.light.background.is_some();
                    let night = skin.modes == Modes::Both && skin.light.background.is_none();
                    // Only a theme says what it is made of: some colors leave the glass, and its
                    // three numbers, as they were.
                    let whole = !skin.name.is_empty() && skin.surface != Surface::default();
                    let mut fx = self.change(false, move |s| {
                        let was = std::mem::take(s);
                        let (shape, surface, motion) = if whole { (skin.shape, skin.surface, skin.motion) } else { (was.shape, was.surface, was.motion) };
                        *s = Skin { name: was.name, shape, surface, motion, ..skin };
                    });
                    if paper && !light || night && light {
                        fx.extend(self.shows(paper));
                    }
                    fx
                }
                Err(e) => self.themes(Act::Wrong(e.to_string())),
            },
            Act::Import => {
                ask(false, None);
                Vec::new()
            }
            Act::Brought(path) => match t::import(&path) {
                Ok((slug, _)) => self.setting_effects("notch.palette", Val::Str(slug)),
                Err(e) => self.themes(Act::Wrong(e)),
            },
            Act::Export => {
                if let Some((_, skin)) = store::by_name(t::palette().as_str()) {
                    ask(true, Some(skin));
                }
                Vec::new()
            }
            Act::Mend(file) => {
                if cfg::live() {
                    said(crate::services::util::spawn("xdg-open", &[&file.to_string_lossy()]));
                }
                Vec::new()
            }
            Act::Wrong(e) => {
                ui_mut(|u| u.wrong = Some(e));
                Vec::new()
            }
        }
    }

    /// `nosbar theme reload`, and what comes back from another thread.
    pub(super) fn themes_told(&mut self, args: &[&str]) -> Option<Vec<Effect>> {
        Some(match args {
            ["reload"] => {
                store::refresh();
                self.recolor(true)
            }
            ["take", "color", rgb] => {
                let Some(spot) = ui_mut(|u| u.wants.take()) else { return Some(Vec::new()) };
                let mut fx = self.comes_back();
                if let Some(rgb) = cfg::parse_hex(rgb) {
                    fx.extend(self.choose(spot, t::is_light(), rgb));
                }
                fx
            }
            ["take", "colors", text] => self.themes(Act::Taken((*text).to_owned())),
            ["take", "file", path] => self.themes(Act::Brought(path.into())),
            ["take", "wrong", e] => self.themes(Act::Wrong((*e).to_owned())),
            _ => return None,
        })
    }

    /// The window left the screen for a color to be picked from it: it opens as it was.
    fn comes_back(&mut self) -> Vec<Effect> {
        if self.st.open.contains(WINDOW) {
            return Vec::new();
        }
        ui_mut(|u| u.back = true);
        let fx = self.set_open(WINDOW, true);
        let page = super::settings::SECTIONS.iter().position(|s| s.id == ID);
        self.st.ui.insert(super::settings::SECTION_KEY, page.unwrap_or(0) as i64);
        fx
    }

    /// The list and the page of a theme are one row, that turns.
    fn page_turns(&mut self, by: i32) -> Vec<Effect> {
        let side = if by > 0 { ui::Side::Right } else { ui::Side::Left };
        vec![Effect::Transition { window: WINDOW.into(), transition: ui::Transition::slide(side).on(super::settings::PAGE).ms(k::MS) }]
    }

    fn new_theme(&mut self, skin: Skin, edit: bool) -> Vec<Effect> {
        match store::create(skin) {
            Ok(slug) => {
                let mut fx = self.setting_effects("notch.palette", Val::Str(slug.clone()));
                if edit {
                    let slug = Palette::parse(&slug).map(Palette::as_str);
                    ui_mut(|u| *u = Ui { editing: slug, ..Ui::default() });
                    fx.extend(self.page_turns(1));
                }
                fx
            }
            Err(e) => self.themes(Act::Wrong(e)),
        }
    }

    /// Light or dark on the screen, as the switch of the page does.
    fn shows(&mut self, light: bool) -> Vec<Effect> {
        let mut fx = self.setting_effects("bar.theme_auto", Val::Str("off".into()));
        fx.extend(self.setting_effects("bar.theme", Val::Str(if light { "light" } else { "dark" }.into())));
        fx
    }

    fn shade(&self, spot: Spot, light: bool) -> Option<(f32, f32, f32)> {
        let l = store::loaded(editing()?)?;
        Some(shade_of(spot, colors(&l.skin, l.tones(), spot, light)?.0))
    }

    /// A color that was said, not dragged. A background of the other half goes to it,
    /// and is seen there.
    fn choose(&mut self, spot: Spot, light: bool, rgb: u32) -> Vec<Effect> {
        let both = edited().is_some_and(|s| s.modes == Modes::Both);
        let to = if spot == Spot::Background && both { t::is_paper(rgb) } else { light };
        ui_mut(|u| u.picked.remove(&spot));
        let mut fx = self.change(false, move |s| paint(s, spot, to, rgb));
        if to != light {
            fx.extend(self.shows(to));
        }
        fx
    }

    fn drag(&mut self, spot: Spot, light: bool, phase: DragPhase, shade: (f32, f32, f32)) -> Vec<Effect> {
        let rgb = of_hsv(shade);
        ui_mut(|u| {
            u.draft = None;
            u.picked.insert(spot, (rgb, shade));
        });
        let moving = phase != DragPhase::End;
        self.change_as(false, moving, move |s| paint(s, spot, light, rgb))
    }

    /// One of the numbers of the glass under the pointer: everything that is open follows it.
    fn glass(&mut self, what: Glass, p: Pointer) -> Vec<Effect> {
        let Some(now) = edited().map(|s| what.of(&s.surface)) else { return Vec::new() };
        let at = GLASS.at(&p);
        let held = ui_mut(|u| u.held).filter(|(w, _)| *w == what).map(|(_, off)| off);
        let (v, moving) = match (p.phase, held) {
            (PointerPhase::Down, _) if p.button == 1 => {
                let off = if at.on_ghost(now) { now - at.value } else { 0.0 };
                ui_mut(|u| u.held = Some((what, off)));
                (at.value + off, true)
            }
            (PointerPhase::Move, Some(off)) => (at.value + off, true),
            (PointerPhase::Up, Some(off)) => {
                ui_mut(|u| u.held = None);
                (at.value + off, false)
            }
            // The keyboard: the wheel is for the page.
            (PointerPhase::Scroll(dir), None) => (now + if dir == ScrollDir::Up { 0.05 } else { -0.05 }, false),
            _ => return Vec::new(),
        };
        self.change(moving, move |s| what.put(&mut s.surface, v.clamp(0.0, 1.0)))
    }

    fn change(&mut self, moving: bool, f: impl FnOnce(&mut Skin)) -> Vec<Effect> {
        self.change_as(false, moving, f)
    }
    /// The theme of the page after `f`, on everything that is open. `moving`: the
    /// pointer has not let go, and its file waits.
    fn change_as(&mut self, typed: bool, moving: bool, f: impl FnOnce(&mut Skin)) -> Vec<Effect> {
        let (Some(slug), Some(was)) = (editing(), edited()) else { return Vec::new() };
        let mut skin = was.clone();
        f(&mut skin);
        let (same, dragged) = (skin == was, ui_mut(|u| u.moving));
        // One that was only taken hold of is as it was: it is on the move, and a step to come
        // back to, once it is another one.
        if same && (moving || !dragged) {
            return Vec::new();
        }
        ui_mut(|u| u.moving = moving);
        if !same && !dragged {
            ui_mut(|u| {
                u.after.clear();
                // The letters of a name are one change.
                if !(typed && u.before.last().is_some_and(|b| b.typed)) {
                    u.before.push(Before { skin: was, typed });
                }
                if u.before.len() > UNDO {
                    u.before.remove(0);
                }
            });
        }
        if moving {
            store::show(slug, skin);
        } else {
            said(store::save(slug, skin));
        }
        // What is on the move follows the pointer; the rest crosses over.
        let fx = self.recolor(!moving && !dragged && !typed);
        if !moving && dragged {
            self.settled();
        }
        fx
    }

    /// What was shown and is not in its file goes to it: also when the window closes with the
    /// pointer still down, that is not told of the rest.
    pub(super) fn keep(&mut self) {
        if let (Some(slug), Some(skin), true) = (editing(), edited(), ui_mut(|u| std::mem::take(&mut u.moving))) {
            said(store::save(slug, skin));
            self.settled();
        }
    }

    /// Another theme is in use, chosen from somewhere else (a preset, the dashboard, a command):
    /// the page of the one before would go on changing what nobody sees.
    pub(super) fn theme_left(&mut self) -> Vec<Effect> {
        if editing().is_none_or(|slug| slug == t::palette().as_str()) {
            return Vec::new();
        }
        self.keep();
        ui_mut(|u| *u = Ui { gone: u.gone.take(), ..Ui::default() });
        self.page_turns(-1)
    }

    /// The colors of the theme in use are others.
    fn recolor(&mut self, fade: bool) -> Vec<Effect> {
        self.sync_notch_accent();
        self.palette_fade = fade;
        // The glass of what has nothing but the wallpaper behind it, the bar and the dock, is
        // made of it by somebody else: also for a step of what is on the move, or they keep
        // the glass of before until the next dark or light.
        crate::services::glass_wall::step(ui_mut(|u| u.moving));
        crate::services::behind::look();
        if fade && cfg::live() {
            t::write_firefox_palette();
        }
        vec![Effect::Repaint]
    }
    /// The desktop and the windows of the apps hear of it once it is still.
    fn settled(&self) {
        k::tell_gnome();
        cfg::with(crate::services::windows::apply);
        if cfg::live() {
            t::write_firefox_palette();
        }
    }
}

const UNDO: usize = 100;

fn edited() -> Option<Skin> {
    store::loaded(editing()?).map(|l| l.skin.clone())
}

fn copy_of(p: Palette) -> Skin {
    let skin = store::loaded(p.as_str()).map_or_else(|| Skin::of(p), |l| l.skin.clone());
    Skin { name: store::free_name(&skin.name), ..skin }
}

/// To `themes_told`, on the thread of the windows.
fn tell(what: &str, v: String) {
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::bus::command_at(vec!["theme".into(), "take".into(), what.into(), v], None, tx);
}

/// The dialog of the desktop for a file, and what is done with it.
fn ask(save: bool, skin: Option<Skin>) {
    use crate::editor::portal::{ask, Ask};
    if !cfg::live() {
        return;
    }
    let home = crate::services::util::home();
    let title = if save { tr("Exportar tema", "Export theme") } else { tr("Importar tema", "Import theme") };
    let what = match &skin {
        Some(s) => Ask::Save(home.join(format!("{}.toml", s.name.replace('/', "-")))),
        None => Ask::File(home, tr("Temas", "Themes"), &["application/toml", "text/plain", "application/yaml", "application/x-yaml", "text/x-yaml"]),
    };
    std::thread::spawn(move || match (ask(what, title, ""), skin) {
        (Ok(Some(to)), Some(skin)) => {
            if let Err(e) = t::export(&skin, &to) {
                tell("wrong", e);
            }
        }
        (Ok(Some(from)), None) => tell("file", from.to_string_lossy().into_owned()),
        (Ok(None), _) => {}
        (Err(e), _) => tell("wrong", e),
    });
}

/// The picture of the wallpaper there is, a small one if there is one.
fn wallpaper(st: &State) -> Option<PathBuf> {
    let all = k::items(&st.topic("wallpapers")["rows"]);
    let one = all.iter().flat_map(k::items).find(|w| w["active"] == true).map(|w| k::vstr(w, "thumb").to_owned());
    let whole = || Some(k::vstr(st.topic("wallpaper_background"), "path").to_owned());
    one.filter(|p| !p.is_empty()).or_else(whole).filter(|p| !p.is_empty() && Path::new(p).is_file()).map(PathBuf::from)
}

// ---------------------------------------------------------------- the list

const COLUMNS: f32 = 3.0;
const PICTURE: f32 = 84.0;
/// Between two parts of the page.
const APART: f32 = 12.0;

/// The themes, or the one that is being made.
pub fn list(st: &State, s: &Settings) -> Element<Msg> {
    if !look::on() {
        return ui::spacer();
    }
    match editing().and_then(|slug| Some((slug, store::loaded(slug)?))) {
        Some((slug, l)) => editor(st, slug, &l),
        None => choices(st, s),
    }
}

fn choices(st: &State, s: &Settings) -> Element<Msg> {
    let room = row_width(st);
    let wide = ((room - (COLUMNS - 1.0) * k::GAP) / COLUMNS).floor();
    let now = s.palette();
    let shell = Palette::ALL.iter().map(|p| {
        let accent = accent_with(*p, |key| s.s(key), st);
        card(p.as_str(), &p.label(), *p == now, wide, face(*p, &p.tones(), accent))
    });
    let own = store::list().into_iter().map(|(slug, l)| match l {
        Ok(l) => {
            let accent = l.tones().accents.first().map_or_else(|| accent_with(Palette::Nosbar, |key| s.s(key), st), |h| h.color);
            card(slug, &l.skin.name, now.as_str() == slug, wide, face(Palette::parse(slug).unwrap_or_default(), l.tones(), accent))
        }
        Err(e) => broken(slug, &e.to_string(), wide),
    });
    let new = ui::column(vec![k::glyph(g::PLUS, 28.0).expand(true)]).with(|s| {
        // As tall as the ones beside it, also alone in its line.
        (s.width, s.height) = (Some(wide), Some(PICTURE + 44.0));
        s.radius = Radius::all(size::BOX_R);
        s.background = Some(k::common());
    });
    let new = k::states(new, false).on_click(msg(Act::New)).key("settings_theme_new").tooltip(tr("Tema nuevo", "New theme"));
    let own: Vec<_> = own.collect();
    let mut lines = Vec::new();
    let mut fill = |cells: Vec<Element<Msg>>| {
        let mut cells = cells.into_iter().peekable();
        while cells.peek().is_some() {
            lines.push(ui::row(cells.by_ref().take(COLUMNS as usize).collect()).spacing(k::GAP));
        }
    };
    // The ones of the shell can't be changed, only copied: the person's are apart.
    if own.is_empty() {
        fill(shell.chain([new]).collect());
    } else {
        fill(shell.collect());
        fill(vec![look::group(tr("Tuyos", "Yours"), true).expand(true)]);
        fill(own.into_iter().chain([new]).collect());
    }
    let grid = ui::column(lines).spacing(k::GAP).nav(Nav::Grid(format!("settings_theme_{}", now.as_str()).into()));
    let button = |icon, act, key: &str, tip| p::button(Over::Card, Is::Plain, icon, msg(act)).key(format!("settings_theme_{key}")).tooltip(tip);
    let is_own = matches!(now, Palette::Own(_));
    let mut tools = vec![
        p::named(Over::Card, Is::Plain, Some(PENCIL), tr("Editar", "Edit"), msg(Act::Edit)).key("settings_theme_edit").with(|s| s.padding = Edges::vh(0.0, size::ALONE)),
        button(g::COPY, Act::Duplicate, "copy", tr("Duplicar", "Duplicate")),
        button(EXPORT, Act::Export, "export", tr("Exportar", "Export")),
    ];
    if is_own {
        tools.push(button(g::TRASH, Act::Delete, "delete", tr("Borrar", "Delete")));
    }
    tools.push(ui::spacer());
    let gone = UI.with(|u| u.borrow().gone.as_ref().map(|(_, s, _)| s.name.clone()));
    if let Some(name) = gone {
        tools.push(p::named(Over::Card, Is::Plain, Some(g::UNDO), &name, msg(Act::Restore)).key("settings_theme_restore").tooltip(tr("Recuperar", "Restore")));
    }
    tools.push(button(IMPORT, Act::Import, "import", tr("Importar", "Import")));
    let mut parts = vec![grid, ui::row(tools).spacing(size::BETWEEN)];
    parts.extend(wrong());
    ui::column(parts).spacing(APART)
}

fn wrong() -> Option<Element<Msg>> {
    let e = UI.with(|u| u.borrow().wrong.clone())?;
    let mark = k::glyph(g::WARNING, 18.0);
    let text = ui::text_with(e, ui::Ellipsize::End, true, None).halign(Align::Start).valign(Align::Center).expand(true);
    Some(ui::row(vec![mark, text]).spacing(8.0).with(|s| {
        s.color = Some(k::red());
        s.font = Some(Font::Condensed);
        s.font_size = Some(k::BODY);
    }))
}

/// A theme to choose: its picture and its name.
fn card(slug: &str, name: &str, on: bool, wide: f32, picture: Element<Msg>) -> Element<Msg> {
    let name = k::bold(name).halign(Align::Center);
    let e = ui::column(vec![picture, name]).spacing(8.0).with(|s| {
        s.width = Some(wide);
        s.padding = Edges::trbl(8.0, 8.0, 10.0, 8.0);
        s.radius = Radius::all(size::BOX_R);
        s.fill(k::cell(on));
        s.color = Some(if on { k::on_row() } else { k::text() });
    });
    let e = e.key(format!("settings_theme_{slug}")).nav(Nav::Picture);
    k::states(e, on).on_click(Msg::Setting("notch.palette", Val::Str(slug.to_owned())))
}

/// One that cannot be read: what is wrong with it, and its file to mend it.
fn broken(slug: &str, why: &str, wide: f32) -> Element<Msg> {
    let text = ui::text_with(why, ui::Ellipsize::End, true, None).halign(Align::Center).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(k::SMALL);
        s.color = Some(k::red());
    });
    let face = ui::column(vec![k::glyph(g::WARNING, 24.0).with(|s| s.color = Some(k::red())), text]).spacing(4.0).valign(Align::Center).expand(true);
    let face = ui::row(vec![face]).with(|s| s.height = Some(PICTURE));
    let e = ui::column(vec![face, k::bold(slug).halign(Align::Center)]).spacing(8.0).with(|s| {
        s.width = Some(wide);
        s.padding = Edges::trbl(8.0, 8.0, 10.0, 8.0);
        s.radius = Radius::all(size::BOX_R);
        s.background = Some(k::common());
    });
    let file = store::dir().map(|d| d.join(format!("{slug}.toml"))).unwrap_or_default();
    k::states(e, false).on_click(msg(Act::Mend(file))).key(format!("settings_theme_{slug}"))
}

/// The desktop behind the picture of a glass: two hues, as a drawn wallpaper has them, as
/// light as the body of a pane is. `dye`: the background of the theme, if it is in the light of
/// its glass (`theme::dye`): the picture is of that color then.
fn behind(accent: Color, dye: Option<Color>, light: bool) -> Element<Msg> {
    let c = t::Lch::of(rgb_of(dye.unwrap_or(accent)));
    let turns = if dye.is_some() { 0.2 } else { 1.0 };
    let (l, most) = if light { (0.87, 0.09) } else { (0.38, 0.12) };
    let of = |turn: f32, l: f32| Color::hex(t::Lch { l, c: c.c.clamp(0.06, most), h: c.h + turn * turns }.rgb());
    let ends = [of(0.0, l), of(1.1, l * 0.86), of(-1.3, l * 0.94)];
    ui::canvas(gen(("theme/behind", ends)), move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let (wide, tall) = (w as f32, h as f32);
        let ink = |c: Color, a: u8| tiny_skia::Color::from_rgba8(c.r, c.g, c.b, a);
        pm.fill(ink(ends[0], 255));
        for (c, (x, y), r) in [(ends[1], (0.95, 0.9), 0.75), (ends[2], (0.1, 1.0), 0.55)] {
            let (at, r) = (tiny_skia::Point::from_xy(wide * x, tall * y), wide * r);
            let stops = vec![tiny_skia::GradientStop::new(0.0, ink(c, 255)), tiny_skia::GradientStop::new(1.0, ink(c, 0))];
            let shader = tiny_skia::RadialGradient::new(at, 0.0, at, r, stops, tiny_skia::SpreadMode::Pad, tiny_skia::Transform::identity())?;
            pm.fill_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, wide, tall)?, &tiny_skia::Paint { shader, ..Default::default() }, tiny_skia::Transform::identity(), None);
        }
        rounded(pm, 9.0, PICTURE)
    })
}

/// The shell in the colors of a theme: a window with a card, a list and its buttons.
fn face(palette: Palette, tones: &Tones, accent: Pair) -> Element<Msg> {
    let light = t::is_light();
    let of = |p: Pair| Color::hex(half(p, light));
    let veil = |v: Veil, or: Pair| t::veil_of(palette, v).unwrap_or(of(or));
    let glass = t::veil_of(palette, Veil::Card).is_some();
    let bar = |w: Option<f32>, h: f32, c: Color| {
        ui::row(vec![]).valign(Align::Center).with(|s| {
            (s.width, s.height) = (w, Some(h));
            s.radius = Radius::all(h / 2.0);
            s.background = Some(c);
        })
    };
    let dots = [tones.red, tones.yellow, tones.green].map(|c| bar(Some(7.0), 7.0, of(c)));
    let head = ui::row([bar(Some(34.0), 9.0, of(accent)), ui::spacer()].into_iter().chain(dots).collect()).spacing(4.0);
    let line = |w: f32, c: Pair| ui::row(vec![bar(Some(w), 4.0, of(c))]);
    let button = |c: Color| bar(Some(24.0), 13.0, c).with(|s| s.radius = Radius::all(5.0));
    let text = ui::column(vec![line(46.0, tones.text), line(34.0, tones.text2)]).spacing(5.0).valign(Align::Center).expand(true);
    let card = ui::row(vec![text, button(veil(Veil::Common, tones.common)), button(of(accent))]).spacing(5.0).expand(true).with(|s| {
        s.padding = Edges::vh(0.0, 8.0);
        s.radius = Radius::all(8.0);
        s.background = Some(veil(Veil::Card, tones.pane));
    });
    let window = ui::column(vec![head, card]).spacing(8.0).with(|s| {
        s.height = Some(PICTURE);
        s.padding = Edges::all(9.0);
        s.radius = Radius::all(9.0);
        s.background = (!glass).then(|| of(tones.bg));
        s.shadows = vec![look::ring(if glass { Color::hex(0xffffff).alpha(if light { 0.8 } else { 0.32 }) } else { of(tones.line) })];
    });
    let dye = Some(of(tones.bg)).filter(|bg| matches!(palette, Palette::Own(_)) && t::Lch::of(rgb_of(*bg)).c >= 0.02);
    if glass { ui::overlay(vec![behind(of(accent), dye, light), window]).with(|s| s.height = Some(PICTURE)) } else { window }
}

// ---------------------------------------------------------------- a theme

fn editor(st: &State, slug: &'static str, l: &store::Loaded) -> Element<Msg> {
    let (room, light) = (row_width(st), t::is_light());
    let (seed, role, more, undo) = UI.with(|u| {
        let u = u.borrow();
        (u.seed, u.role, u.more, (!u.before.is_empty(), !u.after.is_empty()))
    });
    // The accent of a gray wallpaper, or a second one after an undo, is not there any more.
    let seed = if colors(&l.skin, l.tones(), seed, light).is_some() { seed } else { Spot::Background };
    let mut parts = vec![head(slug, &l.skin.name, undo), seeds(st, l, seed, light), material(&l.surface)];
    let gap = 2.0 * APART;
    let left = ((room - gap) * 0.5).floor();
    let picker = ui::column(vec![shades(l, seed, light, left, SHADES), hues(l, seed, light, left), exact(l, seed, light)]).spacing(6.0).with(|s| s.width = Some(left));
    parts.push(ui::row(vec![picker, sample().expand(true)]).spacing(gap));
    parts.extend(wrong());
    parts.push(advanced(more));
    if more {
        parts.push(roles(l, role, light, room));
    }
    ui::column(parts).spacing(APART)
}

fn field(input: Element<Msg>, mono: bool) -> Element<Msg> {
    let mut input = input.style(look::field_style(false)).valign(Align::Center).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges::vh(0.0, size::ENDS);
        if mono {
            s.font = Some(Font::Mono);
        }
    });
    if let ui::Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    input
}

/// Out of the page, its name, whether its file says what is on the screen, and one step back.
fn head(slug: &'static str, name: &str, (undo, redo): (bool, bool)) -> Element<Msg> {
    let changed = undo || redo;
    let back = p::button(Over::Card, Is::Plain, g::ARROW_LEFT, msg(Act::Leave)).key("settings_theme_back").tooltip(tr("Temas", "Themes"));
    let name = field(ui::input(format!("settings_theme_name_{slug}"), name, "", |v| msg(Act::Name(v)), Some(msg(Act::Leave))), false).expand(true);
    let undo = p::button(Over::Card, if undo { Is::Plain } else { Is::Unable }, g::UNDO, msg(Act::Undo)).key("settings_theme_undo").tooltip(tr("Deshacer", "Undo"));
    let mut name = name.with(|s| s.font_weight = Some(FontWeight::Bold));
    // Once something was changed: there while its file says it, away while it is on the move.
    if changed {
        let there = tween::value("settings/theme-saved", f32::from(u8::from(store::is_saved(slug))), k::MS);
        let mark = p::dimmed(k::glyph(g::CHECK, 18.0)).halign(Align::End).valign(Align::Center).tooltip(tr("Guardado", "Saved")).key("settings_theme_saved");
        name.style.padding.right = size::ENDS + 18.0;
        name = ui::overlay(vec![name, mark.with(|s| (s.margin.right, s.opacity) = (size::ENDS, there))]).expand(true);
    }
    // Undone more than once in the same place: the other way comes before it, and does not push it.
    let redo = redo.then(|| p::button(Over::Card, Is::Plain, REDO, msg(Act::Redo)).key("settings_theme_redo").tooltip(tr("Rehacer", "Redo")));
    let parts = [Some(back), Some(name), redo, Some(undo)].into_iter().flatten().collect();
    ui::row(parts).spacing(size::BETWEEN)
}

/// The square of a color: the one that is used, with a corner of the one that was
/// asked for if it is not the same.
fn chip(asked: u32, used: u32, side: f32) -> Element<Msg> {
    let radius = (side * 0.3).round();
    let edge = |c: u32| Color::hex(if t::Lch::of(c).l > 0.55 { 0x000000 } else { 0xffffff }).alpha(0.22);
    let square = |c: u32| {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(side), Some(side));
            s.radius = Radius::all(radius);
            s.background = Some(Color::hex(c));
            s.shadows = vec![ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: edge(c), inset: true }];
        })
    };
    let mut layers = vec![square(used)];
    if asked != used {
        let small = (side * 0.5).round();
        layers.push(square(asked).halign(Align::Start).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(small), Some(small));
            s.radius = Radius { tl: radius, tr: 0.0, br: radius, bl: 0.0 };
        }));
    }
    ui::overlay(layers).valign(Align::Center)
}

/// A color to choose, with its name: all of it is clicked.
fn spot(name: &str, face: Element<Msg>, on: bool, what: Spot, key: String) -> Element<Msg> {
    let name = k::label(name, size::NAME, FontWeight::Bold).valign(Align::Center).expand(true);
    let e = ui::row(vec![face, name]).spacing(10.0).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges { left: 8.0, right: size::SIDES, ..Edges::ZERO };
        s.background = Some(k::common());
        s.color = Some(k::text());
    });
    let ring = |c: Color| vec![look::ring(c)];
    if t::is_glass() && !t::contrasted() {
        // The chosen one is told as in the other pictures.
        let e = if on { e.with(|s| s.fill(k::cell(true))) } else { e };
        return k::states(e, on).on_click(msg(Act::Spot(what))).key(key);
    }
    let e = k::states(e, false).with(|s| if on { s.shadows = ring(k::text()) });
    let mut e = e.on_click(msg(Act::Spot(what))).key(key);
    if let (true, Some(h)) = (on, &mut e.hover) {
        h.shadows = ring(k::text());
    }
    e
}

const CHIP: f32 = 32.0;

/// The colors everything comes from, and where to take them from.
fn seeds(st: &State, l: &store::Loaded, now: Spot, light: bool) -> Element<Msg> {
    let one = |what: Spot, name: &str, key: &str| {
        let face = match colors(&l.skin, l.tones(), what, light) {
            Some((asked, used)) => chip(asked, used, CHIP),
            None => ui::row(vec![k::glyph(g::PLUS, 18.0).expand(true)]).valign(Align::Center).with(|s| (s.width, s.height) = (Some(CHIP), Some(CHIP))),
        };
        spot(name, face, what == now, what, format!("settings_theme_seed_{key}")).expand(true)
    };
    let all = vec![
        one(Spot::Background, tr("Fondo", "Background"), "background"),
        one(Spot::Accent, tr("Acento", "Accent"), "accent"),
        one(Spot::Second, tr("Acento 2", "Accent 2"), "second"),
    ];
    let button = |icon, act, key: &str, tip| p::button(Over::Card, Is::Plain, icon, msg(act)).key(format!("settings_theme_{key}")).tooltip(tip);
    ui::row(vec![
        ui::row(all).spacing(size::BETWEEN).homogeneous(true).expand(true),
        match wallpaper(st) {
            Some(_) => button(g::IMAGE, Act::Wallpaper, "wallpaper", tr("Colores del fondo de pantalla", "Colors of the wallpaper")),
            None => p::button(Over::Card, Is::Unable, g::IMAGE, msg(Act::Wallpaper)),
        },
        button(g::CLIPBOARD_TEXT, Act::Paste, "paste", tr("Pegar colores", "Paste colors")),
    ])
    .spacing(size::BETWEEN)
}

/// Each of the glass: its name, and the track.
const GLASS: p::Track = p::Track::new().head(108.0);

/// What it is made of, and the numbers of a glass.
fn material(s: &Surface) -> Element<Msg> {
    let all = [(Material::Solid, "solid", tr("Sólido", "Solid")), (Material::Glass, "glass", tr("Vidrio", "Glass"))];
    let sel = all.iter().position(|(m, ..)| *m == s.material);
    let cells = all.map(|(m, key, name)| p::Cell { key: format!("settings_theme_material_{key}"), icon: None, name: name.into(), msg: msg(Act::Material(m)) });
    let mut parts = vec![p::cells(Over::Card, "settings/theme-material", sel, true, cells.into())];
    if s.material == Material::Glass {
        let one = |g: Glass| {
            let v = g.of(s);
            p::level(p::Level { value: Some(v), name: g.name(), ..p::Level::new(GLASS) }).on_pointer(move |p| msg(Act::Glass(g, p))).steady().key(g.key()).expand(true)
        };
        parts.push(ui::row(Glass::ALL.into_iter().map(one).collect()).spacing(size::BETWEEN).homogeneous(true));
    }
    ui::column(parts).spacing(size::BETWEEN)
}

const SHADES: f32 = 168.0;
const KNOB: f32 = 22.0;

/// What says where the color is.
fn knob(c: u32, (x, y): (f32, f32), size: f32) -> Element<Msg> {
    let ring = |spread, color| ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread, color, inset: true };
    ui::row(vec![]).halign(Align::Start).valign(Align::Start).untouched().with(|s| {
        (s.width, s.height) = (Some(size), Some(size));
        (s.margin.left, s.margin.top) = (x - size / 2.0, y - size / 2.0);
        s.radius = Radius::all(size / 2.0);
        s.background = Some(Color::hex(c));
        s.shadows = vec![ring(3.0, Color::hex(0xffffff)), ring(4.0, Color::hex(0x000000).alpha(0.35))];
    })
}

/// The shades of a hue: more of it to the right, lighter up.
fn shades(l: &store::Loaded, spot: Spot, light: bool, wide: f32, tall: f32) -> Element<Msg> {
    let Some((asked, used)) = colors(&l.skin, l.tones(), spot, light) else { return ui::spacer() };
    let ((h, s, v), reach) = (shade_of(spot, asked), reach(spot, light));
    let hue = (h * 4.0).round() as u32;
    let bits = [reach.0 .0, reach.0 .1, reach.1 .0, reach.1 .1].map(f32::to_bits);
    let paint = ui::canvas(gen(("theme/shades", hue, bits)), move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let full = Color::hex(of_hsv((hue as f32 / 4.0, 1.0, 1.0)));
        let full = [full.r, full.g, full.b].map(|c| f32::from(c) / 255.0);
        for (y, line) in pm.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
            let v = along(reach.1, 1.0 - y as f32 / (h - 1).max(1) as f32) * 255.0;
            for (x, px) in line.chunks_exact_mut(4).enumerate() {
                let s = along(reach.0, x as f32 / (w - 1).max(1) as f32);
                for (to, c) in px.iter_mut().zip(full) {
                    *to = (v * (1.0 - s * (1.0 - c)) + 0.5) as u8;
                }
                px[3] = 255;
            }
        }
        rounded(pm, size::BOX_R, tall)
    });
    let at = |s: f32, v: f32| {
        let inside = |v: f32, long: f32| (v * long).clamp(KNOB / 2.0, long - KNOB / 2.0);
        (inside(place(reach.0, s), wide), inside(1.0 - place(reach.1, v), tall))
    };
    let mut layers = vec![paint];
    if asked != used {
        // Where it had to go to be read.
        let (_, s, v) = hsv([(used >> 16) as u8, (used >> 8) as u8, used as u8]);
        layers.push(knob(used, at(s, v), KNOB * 0.6));
    }
    layers.push(knob(asked, at(s, v), KNOB));
    ui::overlay(layers)
        .with(|s| {
            (s.width, s.height) = (Some(wide), Some(tall));
            s.radius = Radius::all(size::BOX_R);
        })
        .cursor(ui::Cursor::Crosshair)
        .on_drag(move |d| msg(Act::Shade(spot, d)))
        .key(format!("settings_theme_shades_{spot:?}"))
}

/// All the hues, side by side.
fn hues(l: &store::Loaded, spot: Spot, light: bool, wide: f32) -> Element<Msg> {
    const TALL: f32 = 20.0;
    let Some((asked, _)) = colors(&l.skin, l.tones(), spot, light) else { return ui::spacer() };
    let (h, ..) = shade_of(spot, asked);
    let paint = ui::canvas(gen("theme/hues"), |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let line: Vec<u8> = (0..w).flat_map(|x| {
            let c = Color::hex(of_hsv((x as f32 / w as f32 * 360.0, 0.82, 0.96)));
            [c.r, c.g, c.b, 255]
        }).collect();
        pm.data_mut().chunks_exact_mut(line.len()).for_each(|l| l.copy_from_slice(&line));
        rounded(pm, TALL / 2.0, TALL)
    });
    let strip = ui::overlay(vec![paint]).valign(Align::Center).with(|s| s.height = Some(TALL));
    let x = (h / 360.0 * wide).clamp(KNOB / 2.0, wide - KNOB / 2.0);
    let here = knob(of_hsv((h, 0.82, 0.96)), (x, size::MAIN / 2.0), KNOB + 4.0);
    ui::overlay(vec![strip, here])
        .with(|s| {
            (s.width, s.height) = (Some(wide), Some(size::MAIN));
            s.radius = Radius::all(size::BOX_R);
        })
        .nav(Nav::Level(h / 360.0))
        .on_drag(move |d| msg(Act::Hue(spot, d)))
        .key(format!("settings_theme_hues_{spot:?}"))
}

/// The color as it is written, from the screen, or not chosen; and the one there is
/// if it could not be that one.
fn exact(l: &store::Loaded, spot: Spot, light: bool) -> Element<Msg> {
    let Some((asked, used)) = colors(&l.skin, l.tones(), spot, light) else { return ui::spacer() };
    let draft = UI.with(|u| u.borrow().draft.clone()).filter(|(s, _)| *s == spot).map(|(_, d)| d);
    let bad = draft.is_some();
    let input = ui::input(format!("settings_theme_hex_{spot:?}"), draft.unwrap_or_else(|| hex(asked)), "#", move |v| msg(Act::Hex(spot, v)), None);
    let (chosen, picks) = (is_chosen(&l.skin, spot, light), crate::services::gnome::offers("captura.abrir"));
    let mut parts = vec![field(input, true).with(|s| {
        s.width = Some(108.0);
        if bad {
            s.color = Some(k::red());
        }
    })];
    if asked != used && !bad {
        let arrow = k::dim(k::glyph(g::CARET_RIGHT, 14.0));
        let mut told = vec![arrow, chip(used, used, 20.0)];
        // Beside two buttons there is no room for it whole («#30a…»): the square says it.
        if !(chosen && picks) {
            told.push(k::label(hex(used), k::BODY, FontWeight::Normal).valign(Align::Center).with(|s| s.font = Some(Font::Mono)));
        }
        parts.push(ui::row(told).spacing(6.0).key("settings_theme_nudged").tooltip(hex(used)));
    }
    parts.push(ui::spacer());
    if chosen {
        let (icon, tip) = if spot == Spot::Second { (g::X, tr("Quitar", "Remove")) } else { (AUTO, tr("Automático", "Automatic")) };
        parts.push(p::button(Over::Card, Is::Plain, icon, msg(Act::Auto(spot))).key(format!("settings_theme_auto_{spot:?}")).tooltip(tip));
    }
    if picks {
        parts.push(p::button(Over::Card, Is::Plain, EYEDROPPER, msg(Act::Pick(spot))).key(format!("settings_theme_pick_{spot:?}")).tooltip(tr("Tomar de la pantalla", "Pick from the screen")));
    }
    ui::row(parts).spacing(size::BETWEEN)
}

/// The pieces of the menus in the theme, each in what it can be: nothing has to be
/// opened to see them. They are only to be looked at.
fn sample() -> Element<Msg> {
    let still = || Msg::Many(Vec::new());
    let over = |c: Color| Style { background: Some(c), ..Style::new() };
    let button = |is: Is, icon: &str| p::button(Over::Card, is, icon, still()).expand(true).with(|s| (s.width, s.height) = (None, Some(40.0)));
    let buttons = vec![
        button(Is::Plain, GEAR),
        button(Is::Plain, g::MAGNIFIER).with(|s| s.background = Some(p::raised())),
        button(Is::On(1.0), g::BELL),
        button(Is::Chosen(1.0), g::CHECK),
        button(Is::Unable, g::LOCK),
    ];
    let row = |is: Is, icon: &str, name: &str, aside: &str| {
        p::row(Over::Card, is, size::LEAST, vec![p::row_icon(icon), p::row_name(name), p::row_aside(is, k::label(aside, size::SMALL, FontWeight::Normal).valign(Align::Center))], still())
    };
    let off = ui::row(vec![p::row_icon(g::BLUETOOTH_SLASH), p::row_name("Bluetooth"), p::switch("settings/sample/off", false, true)]);
    let off = off.spacing(size::AIR).with(|s| {
        (s.height, s.color) = (Some(36.0), Some(k::text3()));
        s.padding = Edges::vh(0.0, size::ENDS);
    });
    let on = ui::row(vec![p::row_icon(g::MOON), p::row_name(tr("No molestar", "Do not disturb")), p::switch("settings/sample/on", true, true)]);
    let on = on.spacing(size::AIR).with(|s| {
        s.height = Some(36.0);
        s.padding = Edges::vh(0.0, size::ENDS);
    });
    let list = vec![
        row(Is::Chosen(1.0), g::WIFI, "nosbar", "5 GHz"),
        row(Is::Plain, g::WIFI_MEDIUM, tr("Cafetería", "Coffee shop"), "2.4 GHz").with(|s| s.background = over(p::row_over()).background),
        on,
        off,
    ];
    let hues = [k::red(), k::orange(), k::yellow(), k::green(), t::teal(), k::sky(), t::blue(), k::violet(), k::pink(), k::peach()];
    let hues = hues.map(|c| {
        ui::row(vec![]).valign(Align::Center).expand(true).with(|s| {
            s.height = Some(8.0);
            s.radius = Radius::all(4.0);
            s.background = Some(c);
        })
    });
    let card = p::card(size::BETWEEN, size::ROWS, list);
    ui::column(vec![ui::row(buttons).spacing(size::BETWEEN), card, ui::row(hues.into_iter().collect()).spacing(3.0)]).spacing(size::GAP).untouched().with(|s| {
        s.padding = Edges::all(size::AIR);
        s.radius = Radius::all(size::WINDOW_R);
        // This window is already a pane of that glass.
        s.background = (!t::is_glass()).then(k::bg);
        s.color = Some(k::text());
        s.shadows = vec![look::ring(k::line())];
    })
}

/// What unfolds the colors one by one.
fn advanced(open: bool) -> Element<Msg> {
    let name = k::label(tr("Color por color", "Color by color"), size::NAME, FontWeight::Bold).valign(Align::Center).expand(true);
    let e = ui::row(vec![name, k::caret(f32::from(u8::from(open)))]).with(|s| {
        s.height = Some(size::MAIN);
        s.padding = Edges::vh(0.0, size::ENDS);
        s.radius = Radius::all(size::BOX_R);
        s.background = Some(k::common());
    });
    k::states(e, false).on_click(msg(Act::More(!open))).key("settings_theme_more")
}

/// Every color of the theme; the one that is open has its picker under its line.
fn roles(l: &store::Loaded, open: Option<Role>, light: bool, room: f32) -> Element<Msg> {
    let mut lines = Vec::new();
    for line in Role::ALL.chunks(COLUMNS as usize) {
        let cells = (0..COLUMNS as usize).map(|i| {
            let Some(r) = line.get(i) else { return ui::spacer() };
            let what = Spot::Role(*r);
            let (asked, used) = colors(&l.skin, l.tones(), what, light).unwrap_or_default();
            spot(r.title(), chip(asked, used, CHIP), open == Some(*r), what, format!("settings_theme_role_{}", r.key()))
        });
        lines.push(ui::row(cells.collect()).spacing(size::BETWEEN).homogeneous(true));
        if let Some(r) = open.filter(|r| line.contains(r)) {
            let (what, left) = (Spot::Role(r), ((room - APART) / 2.0).floor());
            let right = ui::column(vec![hues(l, what, light, room - APART - left), exact(l, what, light)]).spacing(6.0).expand(true);
            lines.push(ui::row(vec![shades(l, what, light, left, 2.0 * size::MAIN + 6.0), right]).spacing(APART));
        }
    }
    ui::column(lines).spacing(size::BETWEEN)
}

/// What had to move in the half on screen, for the tests.
#[cfg(test)]
fn nudged(l: &store::Loaded, light: bool) -> Vec<t::What> {
    l.nudges.iter().filter(|n| n.light == light).map(|n| n.what).collect()
}

#[cfg(test)]
mod tests {
    use super::super::settings as page;
    use super::super::{App, BarPos};
    use super::*;
    use crate::theme::store::tests::Here;
    use crate::theme::{scoped, scoped_palette, ColorStyle, Theme};
    use crate::ui::scale::{viewing, Scale};

    fn open(theme: Theme, lang: &str) -> ShellApp {
        scoped(Some((theme, ColorStyle::Nosbar)));
        scoped_palette(Some(Palette::Nosbar));
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("general.language", lang), ("bar.position", "top"), ("notch.accent", "blue"), ("bar.theme", theme.as_str())] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.pos = BarPos::Top;
        app.st.screen = ui::Screen { width: 2048, height: 1280 };
        app.st.ui.insert(page::SECTION_KEY, at() as i64);
        app.st.open = [WINDOW].into();
        app.sync_notch_accent();
        reset_ui();
        app
    }
    fn at() -> usize {
        page::SECTIONS.iter().position(|s| s.id == ID).unwrap()
    }
    fn close() {
        reset_ui();
        scoped(None);
        scoped_palette(None);
        cfg::install(Settings::builtin());
    }

    fn each(el: &Element<Msg>, see: &mut impl FnMut(&Element<Msg>)) {
        if el.untouched {
            return;
        }
        see(el);
        match &el.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().for_each(|c| each(c, see)),
            ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).for_each(|c| each(c, see)),
            ui::Kind::Scroll { child, .. } => each(child, see),
            _ => {}
        }
    }
    fn view(app: &mut ShellApp) -> Element<Msg> {
        App::view(app, WINDOW, app.st.screen)
    }
    fn keys(app: &mut ShellApp) -> Vec<String> {
        let mut all = Vec::new();
        each(&view(app), &mut |e| all.extend(e.key.as_deref().filter(|k| k.starts_with("settings_theme_")).map(str::to_owned)));
        all
    }
    /// The control `key` is pressed.
    fn press(app: &mut ShellApp, key: &str) {
        let mut m = None;
        each(&view(app), &mut |e| if e.key.as_deref() == Some(key) { m = e.on_click.clone() });
        let m = m.unwrap_or_else(|| panic!("no {key}"));
        let _ = App::update(app, m);
    }
    fn drag(app: &mut ShellApp, key: &str, phase: DragPhase, (x, y): (f32, f32)) {
        let mut m = None;
        each(&view(app), &mut |e| if e.key.as_deref() == Some(key) { m = e.on_drag.as_ref().map(|f| f(Drag { phase, x, y, at: (0.0, 0.0) })) });
        let _ = App::update(app, m.unwrap_or_else(|| panic!("no {key}")));
    }
    fn write(app: &mut ShellApp, act: Act) {
        let _ = App::update(app, msg(act));
    }
    fn on_disk(here: &Here, slug: &str) -> Skin {
        Skin::parse(&std::fs::read_to_string(here.path().join(format!("{slug}.toml"))).unwrap()).unwrap()
    }

    /// A theme from nothing to its file: the two colors, the pointer, a step back,
    /// and out.
    #[test]
    fn a_theme_is_made_by_hand() {
        let here = Here::new("page");
        let mut app = open(Theme::Dark, "en");
        assert!(!keys(&mut app).iter().any(|k| k.contains("seed")));
        press(&mut app, "settings_theme_new");
        let slug = editing().unwrap();
        assert_eq!((t::palette().as_str(), cfg::with(|s| s.s("notch.palette"))), (slug, slug.to_owned()));
        // It starts as what there was on the screen.
        assert_eq!((k::bg(), k::accent()), (Color::hex(0), Color::hex(0x60a5fa)));

        // The pointer moves: it is seen, and the file waits for it to let go.
        let shades = "settings_theme_shades_Background";
        let was = on_disk(&here, slug);
        drag(&mut app, "settings_theme_hues_Background", DragPhase::Start, (0.6, 0.5));
        drag(&mut app, "settings_theme_hues_Background", DragPhase::End, (0.6, 0.5));
        drag(&mut app, shades, DragPhase::Start, (0.5, 0.9));
        drag(&mut app, shades, DragPhase::Move, (0.5, 0.6));
        let moving = k::bg();
        assert!(moving != Color::hex(0) && on_disk(&here, slug).dark.background == was.dark.background);
        drag(&mut app, shades, DragPhase::End, (0.5, 0.6));
        assert_eq!(on_disk(&here, slug).dark.background, Some(rgb_of(moving)));
        assert!(k::bg().b > k::bg().r, "the hue that was chosen on a black: {:?}", k::bg());

        // Exact, and with one that cannot be read as it is.
        press(&mut app, "settings_theme_seed_accent");
        write(&mut app, Act::Hex(Spot::Accent, "#1e3a8".into()));
        assert!(UI.with(|u| u.borrow().draft.is_some()) && k::accent() == Color::hex(0x60a5fa));
        write(&mut app, Act::Hex(Spot::Accent, "#1e3a8a".into()));
        assert_ne!(k::accent(), Color::hex(0x1e3a8a));
        assert!(keys(&mut app).contains(&"settings_theme_nudged".to_owned()));
        assert_eq!(nudged(&store::loaded(slug).unwrap(), false), [t::What::Accent(0)]);
        write(&mut app, Act::Hex(Spot::Accent, "7cc4a1".into()));
        assert!(k::accent() == Color::hex(0x7cc4a1) && !keys(&mut app).contains(&"settings_theme_nudged".to_owned()));

        // One color by hand, and back to what it was worked out to be.
        press(&mut app, "settings_theme_more");
        press(&mut app, "settings_theme_role_text2");
        let made = k::text2();
        write(&mut app, Act::Hex(Spot::Role(Role::Text2), "#ffcc00".into()));
        assert_eq!(k::text2(), Color::hex(0xffcc00));
        press(&mut app, "settings_theme_auto_Role(Text2)");
        assert_eq!(k::text2(), made);

        // Back, step by step; a drag is one and a name is one.
        for n in ["S", "Se", "Selva"] {
            write(&mut app, Act::Name(n.into()));
        }
        assert_eq!(on_disk(&here, slug).name, "Selva");
        for _ in 0..3 {
            press(&mut app, "settings_theme_undo");
        }
        assert_eq!((on_disk(&here, slug).name, k::accent()), (was.name.clone(), Color::hex(0x7cc4a1)));
        for _ in 0..4 {
            write(&mut app, Act::Undo);
        }
        assert_eq!(on_disk(&here, slug), was);

        press(&mut app, "settings_theme_back");
        assert!(editing().is_none() && keys(&mut app).contains(&format!("settings_theme_{slug}")));
        press(&mut app, "settings_theme_delete");
        assert_eq!((t::palette(), store::loaded(slug).is_none()), (Palette::Nosbar, true));
        press(&mut app, "settings_theme_restore");
        assert_eq!((t::palette().as_str(), on_disk(&here, slug)), (slug, was));
        press(&mut app, "settings_theme_nosbar");
        assert_eq!((t::palette(), k::accent()), (Palette::Nosbar, Color::hex(0x60a5fa)));
        store::remove(slug).unwrap();
        close();
    }

    /// Editing one of the shell's makes one of the person's, as it was; and what is
    /// changed in it leaves the rest alone.
    #[test]
    fn the_shells_are_edited_in_a_copy() {
        let here = Here::new("copy");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_midnight");
        press(&mut app, "settings_theme_edit");
        let slug = editing().unwrap();
        assert_eq!(on_disk(&here, slug).dark, Skin::of(Palette::Midnight).dark);
        let of = |f: fn(&Tones) -> Pair| (f(&t::palette().tones()), f(&Palette::Midnight.tones()));
        let (own, shell) = of(|t| t.common);
        assert_eq!(own, shell);
        write(&mut app, Act::Hex(Spot::Accent, "#ff9900".into()));
        assert_eq!(t::palette().tones().accents[0].color.0, 0xff9900);
        assert_ne!(t::palette().tones().accents[0].color.1, 0x006488, "the other half goes along");
        assert_eq!(t::palette().tones().bg, Palette::Midnight.tones().bg);
        store::remove(slug).unwrap();
        close();
    }

    /// A copy of one that has no accent of its own takes the one there is, and the
    /// second one goes with it.
    #[test]
    fn an_accent_is_there_when_it_is_asked_for() {
        let _here = Here::new("none");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_edit");
        assert!(t::palette().tones().accents.is_empty());
        press(&mut app, "settings_theme_seed_second");
        let all: Vec<u32> = t::palette().tones().accents.iter().map(|h| h.color.0).collect();
        assert_eq!((all.len(), all[0]), (2, 0x60a5fa));
        press(&mut app, "settings_theme_auto_Second");
        assert_eq!(t::palette().tones().accents.len(), 1);
        store::remove(editing().unwrap()).unwrap();
        close();
    }

    /// Its material, and the two numbers of a glass: they are seen while the pointer moves,
    /// go to the file when it lets go, and each drag is one step back.
    #[test]
    fn a_theme_can_be_of_glass() {
        let here = Here::new("glass");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_new");
        let slug = editing().unwrap();
        assert!(!t::is_glass() && !keys(&mut app).iter().any(|k| k.contains("_glass_")));
        press(&mut app, "settings_theme_material_glass");
        let of = |here: &Here| on_disk(here, slug).surface;
        assert_eq!((t::is_glass(), of(&here)), (true, Surface::GLASS));
        assert_eq!(keys(&mut app).iter().filter(|k| k.contains("_glass_")).count(), 2);
        let to = |app: &mut ShellApp, g: Glass, phase, x: f32| {
            let p = Pointer { phase, x, y: 24.0, w: 300.0, h: size::MAIN, button: 1, mods: 0 };
            write(app, Act::Glass(g, p));
        };
        // Nobody holds it: the pointer only goes by.
        to(&mut app, Glass::Clear, PointerPhase::Move, 299.0);
        assert_eq!(of(&here), Surface::GLASS);
        // A lens, and last night's.
        to(&mut app, Glass::Clear, PointerPhase::Down, 299.0);
        assert_eq!((t::wears().1.opacity, t::wears().1.blur, of(&here).blur), (1.0, 0.0, Surface::GLASS.blur));
        to(&mut app, Glass::Clear, PointerPhase::Move, 109.0);
        to(&mut app, Glass::Clear, PointerPhase::Up, 109.0);
        assert_eq!((of(&here).opacity, of(&here).blur), (0.6, 12.0));
        to(&mut app, Glass::Light, PointerPhase::Down, 299.0);
        to(&mut app, Glass::Light, PointerPhase::Up, 299.0);
        assert_eq!(of(&here).highlight, 1.5);
        for _ in 0..2 {
            press(&mut app, "settings_theme_undo");
        }
        assert_eq!(of(&here), Surface::GLASS);
        press(&mut app, "settings_theme_undo");
        assert!(!t::is_glass());
        store::remove(slug).unwrap();
        close();
    }

    /// A copy of the shell's glass, moved by hand: what was set is what there is on screen, in
    /// its file and once the file is read again. The file says all of its numbers, also the
    /// ones that are the shell's: that one is another with each nosbar, and a copy made of it
    /// is not. A page that goes by under two fingers moves none of them, and a window that
    /// closes with the pointer down leaves them where they were.
    #[test]
    fn what_is_set_of_a_glass_stays() {
        let here = Here::new("stays");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_glass");
        press(&mut app, "settings_theme_copy");
        let slug = t::palette().as_str();
        let said = |here: &Here| std::fs::read_to_string(here.path().join(format!("{slug}.toml"))).unwrap();
        let whole = |here: &Here| {
            let text = said(here);
            for key in ["material", "opacity", "veil", "blur", "tint", "highlight", "smoke"] {
                assert!(text.lines().any(|l| l.starts_with(&format!("{key} = "))), "{key} is not in\n{text}");
            }
            // As somebody who starts with it: nothing of it but its file.
            store::Loaded::new(Skin::parse(&text).unwrap()).surface
        };
        assert_eq!((whole(&here), t::wears().1), (Surface::GLASS, Surface::GLASS));
        press(&mut app, "settings_theme_edit");
        assert_eq!(editing(), Some(slug));
        let to = |app: &mut ShellApp, g: Glass, phase, x: f32| write(app, Act::Glass(g, Pointer { phase, x, y: 24.0, w: 300.0, h: size::MAIN, button: 1, mods: 0 }));
        let mut set = Surface::GLASS;
        for (g, from, by) in [(Glass::Clear, 0.95, -0.02), (Glass::Light, 0.5, -0.05), (Glass::Clear, 0.3, 0.02), (Glass::Light, 0.9, 0.04)] {
            let at = |v: f32| 108.0 + (300.0 - 108.0) * v;
            to(&mut app, g, PointerPhase::Down, at(from));
            for i in 1..=4 {
                to(&mut app, g, PointerPhase::Move, at(from + by * i as f32));
            }
            let held = t::wears().1;
            to(&mut app, g, PointerPhase::Up, at(from + by * 4.0));
            let now = t::wears().1;
            assert!(held == now && g.of(&now) != g.of(&set), "{g:?}: {held:?} {now:?}");
            // And the other one is where it was.
            let other = if g == Glass::Clear { Glass::Light } else { Glass::Clear };
            assert_eq!(other.of(&now), other.of(&set), "{g:?}");
            assert_eq!(whole(&here), now, "{g:?}");
            set = now;
        }
        store::refresh();
        assert_eq!(t::wears().1, set);
        let mut steady = 0;
        each(&view(&mut app), &mut |e| steady += usize::from(e.key.as_deref().is_some_and(|k| k.contains("_glass_")) && e.steady));
        assert_eq!(steady, 2, "the wheel is of the page");
        to(&mut app, Glass::Clear, PointerPhase::Down, 250.0);
        assert!(whole(&here) == set && t::wears().1 != set);
        let _ = app.set_open(WINDOW, false);
        assert_eq!(whole(&here), t::wears().1);

        // The other light with the pointer down: it goes on, and what it said stays.
        let _ = app.set_open(WINDOW, true);
        app.st.ui.insert(page::SECTION_KEY, at() as i64);
        press(&mut app, "settings_theme_edit");
        to(&mut app, Glass::Clear, PointerPhase::Down, 150.0);
        let _ = App::update(&mut app, Msg::Setting("bar.theme", Val::Str("light".into())));
        to(&mut app, Glass::Clear, PointerPhase::Move, 160.0);
        to(&mut app, Glass::Clear, PointerPhase::Up, 160.0);
        let set = t::wears().1;
        assert_eq!(whole(&here), set);
        // Where the pointer is on the track, that has its ends.
        let there = GLASS.at(&Pointer { phase: PointerPhase::Up, x: 160.0, y: 24.0, w: 300.0, h: size::MAIN, button: 1, mods: 0 }).value;
        assert!((Glass::Clear.of(&set) - there).abs() < 0.02, "{there}: {set:?}");
        // One step back takes it away, and one forward brings it: a change ends that.
        let back = "settings_theme_undo";
        let on = |app: &mut ShellApp, key: &str| keys(app).iter().any(|k| k == key);
        assert!(!on(&mut app, "settings_theme_redo") && on(&mut app, "settings_theme_saved"));
        press(&mut app, back);
        assert_ne!(whole(&here), set);
        press(&mut app, "settings_theme_redo");
        assert_eq!((whole(&here), t::wears().1), (set, set));
        press(&mut app, back);
        to(&mut app, Glass::Light, PointerPhase::Down, 200.0);
        assert!(!store::is_saved(slug), "it is on the move");
        // Another theme from somewhere else, with the pointer down: what it said is in its file,
        // and its page is over, for it would go on changing what nobody sees.
        let held = t::wears().1;
        assert!(held != set && !on(&mut app, "settings_theme_redo"));
        let _ = App::update(&mut app, Msg::Setting("notch.palette", Val::Str("nosbar".into())));
        assert_eq!((whole(&here), editing(), store::is_saved(slug)), (held, None, true));
        to(&mut app, Glass::Light, PointerPhase::Up, 280.0);
        assert_eq!(whole(&here), held);
        store::remove(slug).unwrap();
        close();
    }

    /// A list of colors, or the ones of a wallpaper, say nothing of the material: a glass is
    /// still that glass. What is taken hold of where it is, is one step back too; and a color
    /// that is not there any more leaves its picker for the one of the background.
    #[test]
    fn colors_leave_the_glass_as_it_was() {
        let here = Here::new("colors");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_glass");
        press(&mut app, "settings_theme_new");
        let slug = editing().unwrap();
        assert!(t::is_glass(), "from a glass, a glass");
        // Held by its ghost, it moves with it and does not jump.
        let to = |app: &mut ShellApp, phase, x: f32| write(app, Act::Glass(Glass::Clear, Pointer { phase, x, y: 24.0, w: 300.0, h: size::MAIN, button: 1, mods: 0 }));
        let was = on_disk(&here, slug);
        let at = 108.0 + (300.0 - 108.0) * Surface::GLASS.clear();
        for (phase, x) in [(PointerPhase::Down, at), (PointerPhase::Move, at - 60.0), (PointerPhase::Up, at - 60.0)] {
            to(&mut app, phase, x);
        }
        let deep = on_disk(&here, slug);
        assert!(deep.surface.opacity < Surface::GLASS.opacity && deep.surface.blur > Surface::GLASS.blur);
        press(&mut app, "settings_theme_undo");
        assert_eq!(on_disk(&here, slug), was);
        for (phase, x) in [(PointerPhase::Down, at), (PointerPhase::Move, at - 60.0), (PointerPhase::Up, at - 60.0)] {
            to(&mut app, phase, x);
        }
        write(&mut app, Act::Taken("#1f2f3a #2a9d8f #e9c46a".into()));
        let now = on_disk(&here, slug);
        assert_eq!((now.surface, now.dark.background), (deep.surface, Some(0x1f2f3a)));
        // Its light has the hue of that background; a black one leaves the wallpaper's.
        assert!(t::dye().1 > 0.5, "{:?}", t::dye());
        press(&mut app, "settings_theme_seed_accent");
        write(&mut app, Act::Taken("[dark]\nbackground = \"#101010\"".into()));
        assert!(t::dye().1 < 0.05 && on_disk(&here, slug).surface == deep.surface);
        assert!(keys(&mut app).contains(&"settings_theme_shades_Background".to_owned()));
        // The file of somebody's glass is that one.
        write(&mut app, Act::Taken("name = \"X\"\n[dark]\nbackground = \"#101010\"\n[surface]\nmaterial = \"glass\"\nblur = 30".into()));
        assert_eq!(on_disk(&here, slug).surface.blur, 30.0);
        store::remove(slug).unwrap();
        close();
    }

    /// A paper chosen at night is seen by day.
    #[test]
    fn a_background_goes_to_its_half() {
        let _here = Here::new("half");
        let mut app = open(Theme::Dark, "en");
        press(&mut app, "settings_theme_new");
        write(&mut app, Act::Hex(Spot::Background, "#fdf6e3".into()));
        // The mode is the one of the settings; that of the test is pinned.
        let shown = || (cfg::with(|s| s.s("bar.theme")), t::palette().tones().bg);
        assert_eq!((shown().0.as_str(), shown().1 .1), ("light", 0xfdf6e3));
        scoped(Some((Theme::Light, ColorStyle::Nosbar)));
        assert_eq!(k::bg(), Color::hex(0xfdf6e3));
        // A list of colors in the same field is a theme.
        write(&mut app, Act::Hex(Spot::Background, "1f2f3a-2a9d8f-e9c46a-f4a261".into()));
        assert_eq!((shown().0.as_str(), shown().1 .0), ("dark", 0x1f2f3a));
        write(&mut app, Act::Taken("nothing".into()));
        assert!(UI.with(|u| u.borrow().wrong.is_some()));
        store::remove(editing().unwrap()).unwrap();
        close();
    }

    /// Where a thing is clicked, 45 or more of the screen, and nothing sticks out of
    /// the page, in both languages and at the scales there are.
    #[test]
    fn all_of_it_is_big_enough_and_fits() {
        let _here = Here::new("size");
        for lang in ["en", "es"] {
            // Only of this thread: what is pressed tells the services the language of
            // the settings, and they are the ones of all the tests.
            let mut app = open(Theme::Dark, "en");
            for step in ["", "settings_theme_new", "settings_theme_material_glass", "settings_theme_more", "settings_theme_role_text"] {
                if !step.is_empty() {
                    press(&mut app, step);
                }
                for screen in [(2048, 1280), (1280, 800)] {
                    app.st.screen = ui::Screen { width: screen.0, height: screen.1 };
                    for scale in [1.0, 1.25] {
                        crate::i18n::install(lang == "en");
                        viewing(Scale::output(scale), || {
                            let el = cfg::with(|s| t::in_notch_look(true, || list(&app.st, s)));
                            let room = t::in_notch_look(true, || row_width(&app.st));
                            let mut all = Vec::new();
                            each(&el, &mut |e| if let Some(k) = e.key.as_deref().filter(|_| e.on_click.is_some() || e.on_drag.is_some() || e.on_pointer.is_some()) { all.push(k.to_owned()) });
                            assert!(!all.is_empty());
                            let el = ui::column(vec![el]).with(|s| s.width = Some(room));
                            for k in all {
                                let (x, _, w, h) = ui::locate(&el, room, 4000.0, &k).unwrap_or_else(|| panic!("{k}"));
                                assert!(w >= 44.9 && h >= 44.9, "{lang} {scale} {k}: {w} x {h}");
                                assert!(x >= 0.0 && x + w <= room + 1.0, "{lang} {scale} {k}: {x} + {w} in {room}");
                            }
                        });
                    }
                }
            }
            store::remove(editing().unwrap()).unwrap();
            close();
        }
    }

    /// `scripts/dev/cargo-prueba test --profile prueba --lib themes_shots -- --ignored`: the page,
    /// step by step, in the folder of `NOSBAR_SHOTS`.
    #[test]
    #[ignore = "writes pictures"]
    fn themes_shots() {
        let here = Here::new("shots");
        let out = PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap_or_else(|_| "target/visual/themes".into()));
        std::fs::create_dir_all(&out).unwrap();
        ui::transition::set_motion(ui::transition::Motion::Off);
        std::fs::write(here.path().join("roto.toml"), "name = \"Roto\"\n[dark]\nbackground = \"#10141a\"\naccent = \"#7cc4zz\"").unwrap();
        for (slug, name, list) in [("selva", "Selva", [0x10160f, 0x8fce7a, 0xe0a35c]), ("vino", "Vino", [0x1d1016, 0xe5688f, 0x6fb3c8]), ("papel", "Papel", [0xfdf6e3, 0x268bd2, 0xd33682])] {
            let skin = Skin { name: name.into(), ..schemes::of_colors(&list).unwrap() };
            store::save(slug, skin).unwrap();
        }
        for (scale, tag) in [(1.0, "100"), (1.25, "125")] {
            for theme in [Theme::Dark, Theme::Light] {
                let mut app = open(theme, if scale == 1.0 { "en" } else { "es" });
                app.st.screen = ui::Screen { width: (2560.0 / scale) as u32, height: (1600.0 / scale) as u32 };
                let shot = |app: &mut ShellApp, name: &str, off: i64| {
                    page::scroll_to(&mut app.st, at(), off);
                    let sc = Scale::output(scale);
                    let el = viewing(sc, || {
                        let e = page::view_on(&app.st, app.st.screen);
                        let s = ui::size_of(&e, 4000.0, 4000.0);
                        (ui::column(vec![e]).with(|s| s.background = Some(Color::hex(0x59636e))), s)
                    });
                    let (e, (w, h)) = el;
                    ui::render_pixmap_scaled(e, w as u32, h as u32, sc).unwrap().save_png(out.join(format!("{name}-{}-{tag}.png", theme.as_str()))).unwrap();
                };
                shot(&mut app, "1-list", 0);
                press(&mut app, "settings_theme_vino");
                shot(&mut app, "2-own", 0);
                press(&mut app, "settings_theme_new");
                shot(&mut app, "3-new", 0);
                let (bg, accent) = if theme == Theme::Dark { ("#14202b", "#f2a65a") } else { ("#fbf3e4", "#b5482a") };
                write(&mut app, Act::Hex(Spot::Background, bg.into()));
                press(&mut app, "settings_theme_seed_accent");
                write(&mut app, Act::Hex(Spot::Accent, accent.into()));
                shot(&mut app, "4-two", 0);
                press(&mut app, "settings_theme_seed_second");
                shot(&mut app, "5-second", 0);
                press(&mut app, "settings_theme_seed_accent");
                write(&mut app, Act::Hex(Spot::Accent, if theme == Theme::Dark { "#1e3a8a" } else { "#ffe08a" }.into()));
                shot(&mut app, "6-nudged", 0);
                press(&mut app, "settings_theme_material_glass");
                shot(&mut app, "8-glass", 0);
                press(&mut app, "settings_theme_more");
                press(&mut app, "settings_theme_role_text2");
                shot(&mut app, "7-more", 330);
                store::remove(editing().unwrap()).unwrap();
                close();
            }
        }
        for s in ["selva", "vino", "papel"] {
            store::remove(s).unwrap();
        }
    }
}
