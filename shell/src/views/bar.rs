//! Vertical (left) and horizontal (top) bar: eww/yuck/windows/{vbar,hbar}.yuck,
//! eww/yuck/widgets/bar_widgets.yuck, eww/scss/windows/{vbar,hbar}.scss,
//! eww/scss/widgets/bar_widget.scss and the "option C" groups of eww/i3.scss.
//!
//! GTK resolves `em` in paddings/margins against the element's own font
//! size, so values below are written as `em * <font size of that element>`.

use super::qsnoti::ph;
use serde_json::Value;

use super::notch::{self, side, Pop};
use super::{BarPos, Msg, State};
use crate::services::sys;
use crate::theme::{self, bg, fg, green, magenta, orange, red, yellow};
use crate::ui::{
    center_box, column, rotated_text, row, text, Align, Color, Direction, Edges, Element,
    Font, FontWeight, Radius, Screen, ScrollDir, Shadow,
};

// Aylur's `* { font-size: 14px }` matches every node, so a font-size set on
// a container is not inherited: every label is 14px unless a rule names it,
// and `em` font sizes are relative to the (14px) parent.
const EM: f32 = theme::FONT_SIZE;
/// `.vpanel .icon { font-size: 1.3em }`
const V_ICON: f32 = EM * 1.3;
/// Labels of the horizontal bar (`.hpanel { font-size: 1.1em }` only sizes
/// the panel node itself).
const H_FONT: f32 = EM;
/// `.hpanel`'s own font size: only its `min-height: 2.2em` uses it.
const H_PANEL_FONT: f32 = EM * 1.1;
/// `.hpanel .button .icon { font-size: 1.2em }`
const H_ICON: f32 = EM * 1.2;

const LAUNCHER: &str = "\u{f327}";
/// Avatar shown instead of LAUNCHER when present in the assets dir.
pub(super) const AVATAR: &str = "avatar.png";
/// Avatar diameter relative to the icon font size.
const AVATAR_SCALE: f32 = 1.25;
const POWER: &str = "\u{f011}";
/// Battery percentage font, relative to the indicator icons.
const BATTERY_PCT_V: f32 = 0.56;
const BATTERY_PCT_H: f32 = 0.7;
/// Workspace indicators (Nerd Font): ghost only on the focused workspace,
/// a circle with a dot in the middle (fa dot-circle-o) on the other ones that
/// have windows, and the empty circle (fa circle-o) on empty ones.
const WS_GHOST: &str = "\u{f02a0}";
const WS_OCCUPIED: &str = "\u{f192}";
const WS_EMPTY: &str = "\u{f10c}";

fn ws_glyph(focused: bool, occupied: bool) -> &'static str {
    if focused {
        WS_GHOST
    } else if occupied {
        WS_OCCUPIED
    } else {
        WS_EMPTY
    }
}

/// App icons on occupied workspaces: the side of the icon relative to the
/// glyphs' font size (it sits inside the ring glyph's box, so the bar keeps
/// its size).
const WS_ICON_SCALE: f32 = 0.9;
/// Lines of the workspace tooltip before "and N more".
const WS_TIP_LINES: usize = 8;
/// Characters of a window title in that tooltip.
const WS_TIP_TITLE: usize = 48;

/// A window title cut to `max` characters with an ellipsis.
fn short_title(title: &str, max: usize) -> String {
    if title.chars().count() <= max {
        return title.to_owned();
    }
    let mut out: String = title.chars().take(max.saturating_sub(1)).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// What an occupied workspace that isn't focused shows.
#[derive(Debug, PartialEq)]
enum WsMark {
    Glyph(&'static str),
    Image(String),
}
const KEYBOARD: &str = "\u{f030c}";
// Phosphor (Font::Icons), the line icons of Ambxst, for the vertical bar.
const PH_CLIPBOARD: &str = "\u{e196}";
const PH_DISPLAY: &str = "\u{e32e}"; // monitor
const PH_WALLPAPERS: &str = "\u{e2ca}";
const PH_PICKER: &str = "\u{e568}";
const PH_POWER: &str = "\u{e3da}"; // power
const PH_GEAR: &str = "\u{e270}";
const GEAR: &str = "\u{f0493}";
const CLIPBOARD: &str = "\u{f0147}";
const DISPLAY: &str = "\u{f0379}";
const WALLPAPERS: &str = "\u{f0e09}";
const PICKER: &str = "\u{f020a}";
const PREV: &str = "\u{f04ae}";
const PAUSE: &str = "\u{f03e6}";
const PLAY: &str = "\u{f040d}";
const NEXT: &str = "\u{f04ad}";

/// The color picker button: ours over the frozen screen, where it can be;
/// xcolor can't see Wayland windows.
pub(super) fn pick_color() -> Msg {
    if crate::services::gnome::offers("captura.abrir") {
        return run(&["screenshot", "color"]);
    }
    Msg::Spawn("pkill -x xcolor; xcolor | xclip -r -selection clipboard".into())
}

// ---------------------------------------------------------------- gtk lengths

/// GTK3 turns CSS box lengths (margin, padding, border, min-size) into whole
/// pixels: values under 1 are rounded up, the rest truncated
/// (`get_number()` in gtkcssgadget.c). `.4em` at 14px is 5px, not 5.6.
pub(super) fn px(v: f32) -> f32 {
    if v < 1.0 {
        v.ceil()
    } else {
        v.floor()
    }
}
pub(super) fn gvh(v: f32, h: f32) -> Edges {
    Edges::vh(px(v), px(h))
}
pub(super) fn gall(v: f32) -> Edges {
    Edges::all(px(v))
}
pub(super) fn gtrbl(t: f32, r: f32, b: f32, l: f32) -> Edges {
    Edges::trbl(px(t), px(r), px(b), px(l))
}

// ---------------------------------------------------------------- json

pub(super) fn json_str<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
pub(super) fn json_f64(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}
pub(super) fn json_bool(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}
pub(super) fn json_list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}
/// Numbers (or numeric strings) as text, like eww interpolation.
fn json_text(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn scroll_word(d: ScrollDir) -> String {
    match d {
        ScrollDir::Up => "up".into(),
        ScrollDir::Down => "down".into(),
    }
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}

// ---------------------------------------------------------------- pieces

fn label(t: impl Into<String>, size: f32) -> Element<Msg> {
    text(t).with(|s| s.font_size = Some(size))
}

fn ph_volume(vol: &Value) -> &'static str {
    let level = json_f64(vol, "level");
    if json_bool(vol, "muted") {
        "\u{e45c}"
    } else if level <= 0.0 {
        "\u{e44e}"
    } else if level < 50.0 {
        "\u{e44c}"
    } else {
        "\u{e44a}"
    }
}

fn ph_network(net: &Value) -> &'static str {
    match (json_str(net, "type"), json_str(net, "style")) {
        ("wired", _) => "\u{edde}",
        ("wifi", "high") => "\u{e4ea}",
        ("wifi", "medium") => "\u{e4ee}",
        ("wifi", _) => "\u{e4ec}",
        _ => "\u{e4f2}",
    }
}

/// Font Awesome `bolt` (Nerd Font): the charging bolt. The clearest of the
/// bolts at the ~10 px it gets inside the compact bar's battery.
const BOLT: &str = "\u{f0e7}";

/// `over` painted on top of `base`, as one opaque color.
fn composite(base: Color, over: Color) -> Color {
    base.mix(Color { a: base.a, ..over }, 1.0 - over.a as f32 / 255.0)
}

/// The charging bolt over the battery's body (`w` x `h`), centered, with a
/// cutout ring in `ground` (the color behind the battery) so it reads the same
/// over the fill and over the empty part at any percentage.
fn battery_bolt(size: f32, w: f32, h: f32, ground: Color) -> Element<Msg> {
    // Ink as tall as the inside of the outline: the outline stays whole and
    // only the fill is cut.
    let font = 0.48 * size;
    // About 1 px at the compact bar, 2 at the big one.
    let ring = 0.045 * size;
    let glyph = |cut: Option<(f32, f32)>| {
        label(BOLT, font).with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.font = Some(crate::ui::Font::Sans);
            s.font_weight = Some(FontWeight::Normal);
            match cut {
                // The ring is the bolt's shadow, offset all around: text
                // colors get darkened for contrast in the light theme,
                // shadows keep theirs.
                Some((x, y)) => {
                    s.color = Some(Color::TRANSPARENT);
                    s.text_shadow = Some(Shadow { x, y, blur: 0.0, spread: 0.0, color: ground, inset: false });
                }
                None => s.color = Some(fg()),
            }
        })
    };
    let mut layers: Vec<Element<Msg>> = (0..16)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 8.0;
            glyph(Some((ring * a.cos(), ring * a.sin())))
        })
        .collect();
    layers.push(glyph(None));
    crate::ui::overlay(layers)
}

/// Battery drawn with the engine (outline, nub and a fill that follows the
/// exact percentage), since the glyphs only step every 10%. Proportions are
/// measured from the Phosphor-Bold `battery-full` glyph the other icons use
/// (`ph` draws them at 1.05 x size), so stroke and size match. `ground` is the
/// color behind it, for the charging bolt's cutout.
fn battery_icon(b: &super::battery::Battery, size: f32, ground: Color) -> Element<Msg> {
    let color = b.bar_color();
    let stroke = 0.105 * size;
    let (body_w, body_h) = (0.93 * size, 0.65 * size);
    let pad = 0.06 * size;
    let inner_w = body_w - 2.0 * (stroke + pad);
    let fill = row(vec![])
        .with(|s| {
            s.width = Some((inner_w * b.percent as f32 / 100.0).max(0.0));
            s.background = Some(color);
            s.radius = Radius::all(0.04 * size);
        })
        .halign(Align::Start);
    let body = row(vec![fill])
        .with(|s| {
            s.width = Some(body_w);
            s.height = Some(body_h);
            s.border_width = stroke;
            s.border_color = Some(color);
            // Concentric with the fill: its radius + padding + stroke.
            s.radius = Radius::all(0.04 * size + pad + stroke);
            s.padding = Edges::all(pad);
        })
        .valign(Align::Center);
    let body = if b.charging() {
        crate::ui::overlay(vec![body, battery_bolt(size, body_w, body_h, ground)])
            .valign(Align::Center)
    } else {
        body
    };
    let nub = row(vec![])
        .with(|s| {
            s.width = Some(0.09 * size);
            s.height = Some(0.28 * size);
            s.margin.left = 0.04 * size;
            s.background = Some(color);
            s.radius = Radius { tl: 0.0, tr: 0.045 * size, br: 0.045 * size, bl: 0.0 };
        })
        .valign(Align::Center);
    // Wider than the indicator column, so it overflows from the start like
    // the glyphs do; the negative margin puts its center on the column's axis
    // with theirs. Same height as the glyphs, so the block keeps its rhythm.
    let battery = crate::ui::flex(Direction::Row, 0.0, false, vec![body, nub])
        .with(|s| s.margin.left = -0.09 * size)
        .valign(Align::Center);
    row(vec![battery]).with(|s| s.min_height = Some(size))
}

/// Indicators capsule of the vertical bar: a shade lighter than the panel.
fn capsule_bg() -> Color {
    fg().transparentize(0.93)
}

/// The battery indicator: the drawn battery and, unless Ajustes → Barra turns
/// it off, its percentage, small, under it (beside it in the top bar).
fn battery_indicator(b: &super::battery::Battery, size: f32, vertical: bool) -> Element<Msg> {
    let ground = if vertical {
        composite(bg(), capsule_bg())
    } else {
        let (normal, _, _) = theme::button(false, theme::PANEL_BUTTON_RADIUS);
        composite(bg(), normal.background.unwrap_or(Color::TRANSPARENT))
    };
    let icon = battery_icon(b, size, ground);
    if !crate::settings::with(crate::settings::Settings::battery_percent) {
        return icon;
    }
    let color = b.text_color();
    if vertical {
        let number = label(b.percent_text(), BATTERY_PCT_V * size).with(|s| {
            s.color = Some(color);
            // Tucked under the body, inside the battery's box.
            s.margin.top = -0.16 * size;
        });
        column(vec![icon, number])
    } else {
        // Room for "100", the number at its start: the indicators before
        // it stay put while the battery charges (the top bar packs them
        // against its end).
        let font = BATTERY_PCT_H * size;
        let room = super::steady::width("100", font, FontWeight::Bold, crate::ui::Font::Sans);
        let number = label(b.percent_text(), font).with(|s| {
            s.color = Some(color);
            s.font_weight = Some(FontWeight::Bold);
        });
        let number = row(vec![number.halign(Align::Start)]).with(|s| {
            s.min_width = Some(room);
            s.margin.left = 0.22 * size;
        });
        row(vec![icon, number])
    }
}

/// GTK button: a bin whose child takes the whole allocation.
fn button(child: Element<Msg>, flat: bool, radius: f32, msg: Option<Msg>) -> Element<Msg> {
    let (normal, hover, active) = theme::button(flat, radius);
    // Not a row: a child wider than the bar would only spill to its right.
    let e = crate::ui::overlay(vec![child])
        .style(normal)
        .hover(hover)
        .pressed(active);
    match msg {
        Some(m) => e.on_click(m),
        None => e,
    }
}

/// `button($interactive: false)`: the look without hover/active.
fn group(dir: Direction, children: Vec<Element<Msg>>) -> Element<Msg> {
    let (normal, _, _) = theme::button(false, theme::PANEL_BUTTON_RADIUS);
    crate::ui::flex(dir, 0.0, false, children).style(normal)
}

/// `on`: the menu of the notch that a piece opens is on screen.
fn lit(e: Element<Msg>, on: bool) -> Element<Msg> {
    if !on || !notch::on() {
        return e;
    }
    let tint = |v: f32| Some(theme::accent().transparentize(1.0 - v));
    e.with(|s| s.background = tint(0.3)).hover(crate::ui::Style { background: tint(0.4), ..crate::ui::Style::new() })
}

/// Color set by a more specific rule after the mixin (`&.launcher { color }`),
/// so hover/active keep it.
fn keep_color(mut e: Element<Msg>, c: Color) -> Element<Msg> {
    e.style.color = Some(c);
    if let Some(h) = e.hover.as_mut() {
        h.color = None;
    }
    if let Some(p) = e.pressed.as_mut() {
        p.color = None;
    }
    e
}

/// `.group-divider` (i3.scss): 1 px line, orientation of the block.
fn divider(vertical_bar: bool) -> Element<Msg> {
    row(vec![]).with(|s| {
        s.background = Some(fg().transparentize(0.82));
        if vertical_bar {
            s.min_height = Some(1.0);
            s.margin = gvh(0.15 * EM, 0.6 * EM);
        } else {
            s.min_width = Some(1.0);
            s.margin = gvh(0.45 * H_FONT, 0.15 * H_FONT);
        }
    })
}

fn player_color(name: &str) -> Option<Color> {
    match name {
        "spotify" => Some(green()),
        "firefox" => Some(orange()),
        "mpv" => Some(magenta()),
        _ => None,
    }
}

/// `panel_separator`: a row of dots spread over the width.
fn separator(n: usize, dot: f32, color: Color) -> Element<Msg> {
    row((0..n)
        .map(|_| {
            row(vec![])
                .with(|s| {
                    s.min_width = Some(px(dot));
                    s.min_height = Some(px(dot));
                    s.radius = Radius::all(theme::RADII);
                    s.background = Some(color);
                })
                .halign(Align::Center)
                .valign(Align::Center)
                .expand(true)
        })
        .collect())
}

// ---------------------------------------------------------------- shared blocks

/// What a bar too long for its edge lets go of, one more at a time
/// (every style: `pildora::bar` too): the date beside the clock, the tools
/// by how little they are needed, the music, the clock's a. m./p. m., the
/// keyboard layout, then the empty workspaces (`Drop::ws`) and the tray.
/// The avatar, the indicators (quick settings) and the gear always stay.
pub(super) const DROPS: [&str; 9] = [
    "bar-date",
    "bar-tool-picker",
    "bar-tool-wallpapers",
    "bar-tool-clipboard",
    "bar-tool-display",
    "bar-media",
    "bar-meridiem",
    "bar-kb",
    "bar-tray",
];
/// The empty workspaces go after this many of `DROPS` (before the tray).
const WS_AFTER: usize = 8;

/// How much a bar leaves out: the first `named` of `DROPS` and `ws` of the
/// empty workspaces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Drop {
    pub named: usize,
    pub ws: usize,
}

impl Drop {
    pub fn has(self, what: &str) -> bool {
        DROPS[..self.named].contains(&what)
    }

    /// Every step, from nothing out to everything that can go, with `ws`
    /// empty workspaces that can.
    pub fn steps(ws: usize) -> impl Iterator<Item = Drop> {
        (0..=WS_AFTER)
            .map(|named| Drop { named, ws: 0 })
            .chain((1..=ws).map(|ws| Drop { named: WS_AFTER, ws }))
            .chain((WS_AFTER + 1..=DROPS.len()).map(move |named| Drop { named, ws }))
    }
}

/// The current workspace on the bar being drawn and, with the workspaces
/// split between two monitors (`workspaces.split`), the ones that are its own.
/// If not, all of them are of every bar.
pub(super) fn own_workspaces(wm: &Value, output: &str) -> (i64, std::ops::RangeInclusive<i64>) {
    let num = |v: &Value| v.as_i64();
    let own = &wm["monitors"][output];
    match (num(&own["active"]), num(&own["from"]), num(&own["to"])) {
        (Some(active), Some(from), Some(to)) => (active, from..=to),
        _ => (json_f64(wm, "active") as i64, i64::MIN..=i64::MAX),
    }
}

/// `own_workspaces` of the bar being drawn.
pub(super) fn here(st: &State) -> (i64, std::ops::RangeInclusive<i64>) {
    own_workspaces(st.topic("wm"), &super::notch::bar::output())
}

/// The workspaces a bar shows, of its own: up to Ajustes → Workspaces → Cantidad, and
/// the focused one and any with windows always (no window is left out of
/// the bar); `hide` of the empty ones go, the farthest from the focused one
/// first, and all of them with Ajustes → Workspaces → Vacíos off.
pub(super) fn shown_workspaces(st: &State, hide: usize) -> Vec<&Value> {
    let (active, own) = here(st);
    let (count, empties) = crate::settings::with(|s| (s.workspace_count(), s.b("workspaces.empty")));
    let hide = if empties { hide } else { usize::MAX };
    let id = |w: &Value| json_f64(w, "id") as i64;
    let empty = |w: &Value| id(w) != active && json_f64(w, "windows") <= 0.0;
    let mut list: Vec<&Value> = json_list(st.topic("wm"), "workspaces")
        .iter()
        .filter(|w| own.contains(&id(w)))
        .filter(|w| id(w) <= count || id(w) == active || json_f64(w, "windows") > 0.0)
        .collect();
    let mut far: Vec<i64> = list.iter().filter(|w| empty(w)).map(|w| id(w)).collect();
    far.sort_by_key(|i| (std::cmp::Reverse(i.abs_diff(active)), std::cmp::Reverse(*i)));
    far.truncate(hide);
    list.retain(|w| !far.contains(&id(w)));
    list
}

/// How many workspaces `shown_workspaces` can leave out.
pub(super) fn hideable_workspaces(st: &State) -> usize {
    let (active, _) = here(st);
    shown_workspaces(st, 0)
        .iter()
        .filter(|w| json_f64(w, "id") as i64 != active && json_f64(w, "windows") <= 0.0)
        .count()
}

struct Bar<'a> {
    st: &'a State,
    vertical: bool,
    /// What is left out to fit the monitor.
    drop: Drop,
}

impl Bar<'_> {
    fn drops(&self, what: &str) -> bool {
        self.drop.has(what)
    }

    fn icon_size(&self) -> f32 {
        if self.vertical {
            V_ICON
        } else {
            H_ICON
        }
    }

    fn launcher(&self) -> Element<Msg> {
        let pad = if self.vertical {
            // No sides: wider than the bar, the avatar ended off its center.
            gvh(0.4 * V_ICON, 0.0)
        } else {
            gvh(0.0, 0.7 * H_ICON)
        };
        let size = self.icon_size();
        // Settings → Avatar writes its own copy; otherwise the plain one of eww/assets.
        let chosen = crate::settings::with(|s| !s.avatar().is_empty())
            .then(crate::services::avatars::avatar_file)
            .filter(|p| p.is_file());
        let avatar = chosen.unwrap_or_else(|| super::assets_dir().join(AVATAR));
        let child = if avatar.is_file() {
            // The glyph stays as an invisible sizer so the bar keeps its footprint.
            let sizer = label(LAUNCHER, size).with(|s| s.color = Some(Color::TRANSPARENT));
            let img = crate::ui::image(avatar, true)
                .with(|s| {
                    s.width = Some(size * AVATAR_SCALE);
                    s.height = Some(size * AVATAR_SCALE);
                    s.radius = Radius::all(size * AVATAR_SCALE / 2.0);
                })
                .halign(Align::Center)
                .valign(Align::Center);
            crate::ui::overlay(vec![sizer, img])
                .with(|s| s.padding = pad)
                .hover(crate::ui::Style {
                    opacity: 0.85,
                    ..crate::ui::Style::new()
                })
                .pressed(crate::ui::Style {
                    opacity: 0.7,
                    ..crate::ui::Style::new()
                })
        } else {
            label(LAUNCHER, size).with(|s| s.padding = pad)
        };
        let e = keep_color(
            button(
                child,
                true,
                theme::PANEL_BUTTON_RADIUS,
                Some(Msg::Toggle(super::settings::WINDOW)),
            ),
            theme::accent(),
        )
        .tooltip(crate::settings::tr("Ajustes", "Settings"));
        side::name(e, "launcher")
    }

    /// Ajustes → Workspaces → Indicadores (`ws_app_mark`), at this bar's
    /// icon size and tinted with its text color in the grey style.
    fn ws_mark(&self, w: &Value, icon_style: &str) -> WsMark {
        let c = fg();
        ws_app_mark(self.st, w, icon_style, (self.icon_size() * WS_ICON_SCALE).round(), [c.r, c.g, c.b])
    }

    fn ws_tooltip(&self, w: &Value) -> Option<String> {
        workspace_tooltip(self.st, w)
    }

    fn workspaces(&self) -> Element<Msg> {
        let buttons = self.ws_buttons(None);
        let pad = if self.vertical {
            gvh(0.2 * EM, 0.4 * EM)
        } else {
            gvh(0.0, 0.7 * H_FONT)
        };
        let dir = if self.vertical {
            Direction::Column
        } else {
            Direction::Row
        };
        side::name(ws_wheel(crate::ui::flex(dir, 0.0, false, buttons)).with(|s| s.padding = pad), "workspaces")
    }

    /// The workspace buttons, also the pildora bar's (`workspace_buttons`).
    /// With `along`, each is that long on the bar's axis, so none moves
    /// when the ghost or an app glyph (another width) takes its place.
    fn ws_buttons(&self, along: Option<f32>) -> Vec<Element<Msg>> {
        let (active, _) = here(self.st);
        let size = self.icon_size();
        let (icons, icon_style) =
            crate::settings::with(|s| (s.ws_icons(), s.ws_icon_style()));
        // The glyphs in Ubuntu Nerd Font in every style (pildora's Sans is
        // Lexend): the same look, centered on their advance.
        let glyph = |g: &str| label(g, size).with(|s| s.font = Some(Font::Nerd));
        shown_workspaces(self.st, self.drop.ws)
            .into_iter()
            .map(|w| {
                let id = json_f64(w, "id") as i64;
                let occupied = json_f64(w, "windows") > 0.0;
                let is_active = id == active;
                let mark = if icons && occupied && !is_active {
                    self.ws_mark(w, icon_style)
                } else {
                    WsMark::Glyph(ws_glyph(is_active, occupied))
                };
                let (color, hover) = if is_active {
                    (fg(), fg())
                } else if occupied {
                    (fg().transparentize(0.18), fg())
                } else {
                    (fg().transparentize(0.34), fg().transparentize(0.18))
                };
                let child = match mark {
                    // The ghost is the indicator of the focused workspace: it
                    // slides from one button to the other (view transition).
                    WsMark::Glyph(g) if is_active => glyph(g).transition("ws-active"),
                    WsMark::Glyph(g) => glyph(g),
                    WsMark::Image(path) => {
                        // The ring stays as an invisible sizer, as the avatar does.
                        let side = (size * WS_ICON_SCALE).round();
                        let sizer = glyph(WS_OCCUPIED).with(|s| s.color = Some(Color::TRANSPARENT));
                        let img = crate::ui::image(path, false)
                            .with(|s| {
                                s.width = Some(side);
                                s.height = Some(side);
                            })
                            .halign(Align::Center)
                            .valign(Align::Center);
                        crate::ui::overlay(vec![sizer, img])
                            .hover(crate::ui::Style { opacity: 0.85, ..crate::ui::Style::new() })
                            .pressed(crate::ui::Style { opacity: 0.7, ..crate::ui::Style::new() })
                    }
                };
                let tip = self.ws_tooltip(w);
                let mut b = row(vec![child.expand(true)])
                    .with(|s| s.color = Some(color))
                    .hover(crate::ui::Style {
                        color: Some(hover),
                        ..crate::ui::Style::new()
                    })
                    .pressed(crate::ui::Style {
                        color: Some(theme::accent()),
                        ..crate::ui::Style::new()
                    })
                    .on_click(run(&["workspace", &id.to_string()]))
                    .key(format!("bar_ws_{id}"))
                    .transition(format!("ws-{id}"))
                    .valign(Align::Center);
                match (along, self.vertical) {
                    (Some(len), true) => b = b.with(|s| s.height = Some(len)),
                    (Some(len), false) => b = b.with(|s| s.width = Some(len)),
                    (None, false) => b = b.with(|s| s.margin = gall(2.0)),
                    (None, true) => {}
                }
                if let Some(tip) = tip {
                    b = b.tooltip(tip);
                }
                b
            })
            .collect()
    }

    /// `panel_nav`: launcher | workspaces.
    fn nav(&self) -> Element<Msg> {
        let dir = if self.vertical {
            Direction::Column
        } else {
            Direction::Row
        };
        // Ajustes → Barra → Módulos: the avatar and the workspaces.
        let (avatar, spaces) = crate::settings::with(|s| (s.shows("avatar"), s.shows("workspaces")));
        // Nothing under the divider before the window manager answers.
        let spaces = spaces && !json_list(self.st.topic("wm"), "workspaces").is_empty();
        let children = match (avatar, spaces) {
            (true, true) => vec![self.launcher(), divider(self.vertical), self.workspaces()],
            (true, false) => vec![self.launcher()],
            (false, true) => vec![self.workspaces()],
            (false, false) => return row(vec![]),
        };
        group(dir, children)
    }

    /// `panel_mode`: i3 binding mode, hidden in "default".
    fn mode(&self) -> Option<Element<Msg>> {
        let mode = json_str(self.st.topic("wm"), "mode");
        if mode.is_empty() || mode == "default" {
            return None;
        }
        let font = if self.vertical { EM } else { H_FONT };
        let pad = if self.vertical {
            gall(0.4 * font)
        } else {
            gvh(0.0, 0.7 * font)
        };
        let angle = if self.vertical { 90.0 } else { 0.0 };
        // "passthrough" = a VM has the focus and gets the Super keys.
        let text = if mode == "passthrough" { "VM" } else { mode };
        let child = rotated_text(text, angle).with(|s| {
            s.padding = pad;
            s.color = Some(fg());
        });
        Some(button(
            child,
            false,
            theme::PANEL_BUTTON_RADIUS,
            Some(run(&["i3", "mode", "default"])),
        ))
    }

    fn keyboard(&self) -> Option<Element<Msg>> {
        let kb = self.st.topic("keyboard");
        let layout = json_str(kb, "layout");
        if layout.is_empty() {
            return None;
        }
        let font = if self.vertical { EM } else { H_FONT };
        let mut parts = Vec::with_capacity(3);
        if !self.vertical {
            parts.push(
                label(KEYBOARD, H_ICON).with(|s| s.margin = gtrbl(0.0, 0.3 * H_ICON, 0.0, 0.0)),
            );
        }
        parts.push(label(json_str(kb, "short"), 0.95 * font));
        if json_bool(kb, "caps") {
            let f = 0.8 * font;
            parts.push(label("A", f).with(|s| {
                s.margin = gall(0.2 * f);
                s.padding = gvh(0.0, 0.3 * f);
                s.min_width = Some(px(f));
                s.radius = Radius::all(theme::RADII * 0.4);
                s.background = Some(yellow());
                s.color = Some(theme::accent_fg());
            }));
        }
        let dir = if self.vertical {
            Direction::Column
        } else {
            Direction::Row
        };
        let pad = if self.vertical {
            gvh(0.2 * EM, 0.4 * EM)
        } else {
            gvh(0.0, 0.7 * H_FONT)
        };
        let inner = crate::ui::flex(dir, 0.0, false, parts)
            .halign(Align::Center)
            .with(|s| s.padding = pad);
        let e = button(
            inner,
            true,
            theme::PANEL_BUTTON_RADIUS,
            Some(Msg::Toggle("keyboard")),
        )
        .tooltip(format!("{}: {layout}", crate::settings::tr("Distribución", "Layout")));
        Some(side::name(lit(e, side::shows(self.st, "keyboard")), "keyboard"))
    }

    /// Indicator glyph: Phosphor in the vertical bar, Nerd Font otherwise.
    fn ind_icon(&self, nerd: &str, ph_glyph: &str, size: f32) -> Element<Msg> {
        if self.vertical {
            ph(ph_glyph, size)
        } else {
            label(nerd, size)
        }
    }

    fn tool(&self, glyph: &str, ph_glyph: &str, msg: Msg, tip: String) -> Element<Msg> {
        let pad = if self.vertical {
            gvh(0.2 * V_ICON, 0.4 * V_ICON)
        } else {
            gvh(0.0, 0.45 * H_ICON)
        };
        let icon = if self.vertical {
            ph(ph_glyph, self.icon_size())
        } else {
            label(glyph, self.icon_size())
        };
        let open = matches!(&msg, Msg::Toggle(w) if side::shows(self.st, w));
        let e = button(
            icon.with(|s| s.padding = pad),
            true,
            theme::PANEL_BUTTON_RADIUS,
            Some(msg),
        );
        lit(e, open).tooltip(tip)
    }

    /// One `controls_icon`: the icon alone. The value shows in a tooltip beside
    /// the bar, so hovering never resizes the block that opens quicksettings.
    fn control(&self, icon: Element<Msg>, tip: String) -> Element<Msg> {
        let icon = icon.with(|s| s.margin = gvh(0.1 * self.icon_size(), 0.0));
        let dir = if self.vertical {
            Direction::Column
        } else {
            Direction::Row
        };
        let e = crate::ui::flex(dir, 0.0, false, vec![icon]).tooltip(tip);
        if self.vertical {
            e
        } else {
            e.with(|s| s.padding = gvh(0.0, 0.3 * H_FONT))
        }
    }

    /// `panel_controls`: mute, volume, network, notifications.
    fn indicators(&self) -> Element<Msg> {
        let st = self.st;
        let size = self.icon_size();
        let vol = st.topic("volume");
        let sys = st.topic("sys");
        let net = sys.get("network").unwrap_or(&Value::Null);
        let notes = st.topic("notifications");
        let mut controls = Vec::with_capacity(4);

        let mute = vol.get("mute").unwrap_or(&Value::Null);
        if json_str(mute, "state") == "on" {
            controls.push(
                self.control(label(json_str(mute, "icon"), size), crate::settings::tr("Silenciado", "Muted").into()).transition("ind-mute"),
            );
        }

        let level = json_f64(vol, "level").clamp(0.0, 100.0);
        controls.push(
            self.control(
                self.ind_icon(json_str(vol, "icon"), ph_volume(vol), size),
                format!("{} {level:.0}%", crate::settings::tr("Volumen", "Volume")),
            )
            .transition("ind-vol")
            .on_scroll(|d| Msg::Run(vec!["volume".into(), scroll_word(d)])),
        );
        if notch::on() {
            // Its own menu, not the dashboard of the rest.
            let e = controls.pop().expect("just added");
            controls.push(own_menu(st, e, "controls", Pop::Controls));
        }

        // Radio off: the crossed-out icon, dimmed instead of red.
        let off = super::wifi_menu::radio_off(st);
        let net_color = match json_str(net, "style") {
            _ if off => None,
            "none" | "low" => Some(red()),
            // The vertical bar keeps every indicator white, as in the design.
            "high" if !self.vertical => Some(theme::accent()),
            _ => None,
        };
        let (icon, tip) = if off {
            (
                self.ind_icon("󰤮", "\u{e4f2}", size).with(|s| s.opacity = 0.55),
                crate::settings::tr("Wi-Fi apagado", "Wi-Fi off").to_string(),
            )
        } else {
            (self.ind_icon(json_str(net, "icon"), ph_network(net), size), json_text(net, "label"))
        };
        // Click: quick settings on the Wi-Fi list; right click: the radio on/off.
        let e = super::live_tip(self.control(icon, tip), sys::NETWORK_TIP)
            .key("bar_network")
            .transition("ind-net")
            .with(|s| s.color = net_color)
            .on_click(Msg::WifiList)
            .on_right_click(Msg::Run(vec!["wifi".into(), "toggle".into()]));
        controls.push(if notch::on() { own_menu(st, e, "network", Pop::Wifi) } else { e });

        if let Some(battery) = super::battery::Battery::from_sys(sys).filter(|_| crate::settings::with(|s| s.shows("battery"))) {
            let e = super::live_tip(self.control(battery_indicator(&battery, size, self.vertical), battery.tooltip()), sys::BATTERY_TIP)
                .transition("ind-bat");
            controls.push(if notch::on() { own_menu(st, e, "battery", Pop::Battery) } else { e });
        }

        let count = json_f64(notes, "count");
        let quiet = notes["dnd"]["active"] == true;
        let tip = super::notes_tip(count as i64);
        controls.push(
            self.control(
                self.ind_icon(
                    json_str(notes, "icon"),
                    match count > 0.0 {
                        _ if quiet => "\u{e0d4}",
                        true => "\u{e5e8}",
                        false => "\u{e0ce}",
                    },
                    size,
                ),
                tip,
            )
            .transition("ind-notes")
            .with(|s| s.color = (count > 0.0 && !quiet).then_some(yellow())),
        );

        let (dir, pad) = if self.vertical {
            (Direction::Column, gvh(0.2 * EM, 0.4 * EM))
        } else {
            (Direction::Row, gvh(0.0, 0.7 * H_FONT))
        };
        // Inside the block the indicators are flat and never highlighted.
        crate::ui::flex(dir, 0.0, false, controls)
            .with(|s| {
                s.padding = pad;
                s.radius = Radius::all(theme::PANEL_BUTTON_RADIUS);
            })
            .on_click(Msg::Toggle("quicksettings"))
    }

    /// `panel_system`: keyboard | tools | indicators.
    fn system(&self) -> Element<Msg> {
        let mut children = Vec::with_capacity(9);
        if let Some(k) = self.keyboard().filter(|_| !self.drops("bar-kb")) {
            children.push(k.transition("bar-kb"));
            // Vertical bar: no dividers, the indicators get their own capsule.
            if !self.vertical {
                children.push(divider(self.vertical));
            }
        }
        let (tools, indicators) =
            crate::settings::with(|s| (s.module("tools"), s.module("indicators")));
        if tools {
            let display = json_str(self.st.topic("display"), "current");
            let all = [
                (CLIPBOARD, PH_CLIPBOARD, Msg::Toggle("clipboard"), crate::settings::tr("Portapapeles", "Clipboard").to_string(), "bar-tool-clipboard"),
                (DISPLAY, PH_DISPLAY, Msg::Toggle("display"), format!("{}: {display}", crate::settings::tr("Pantalla", "Display")), "bar-tool-display"),
                (
                    WALLPAPERS,
                    PH_WALLPAPERS,
                    Msg::Toggle("wallpapers"),
                    crate::settings::tr("Fondos", "Wallpapers").into(),
                    "bar-tool-wallpapers",
                ),
                (PICKER, PH_PICKER, pick_color(), crate::settings::tr("Selector de color", "Color picker").into(), "bar-tool-picker"),
            ];
            for (glyph, ph_glyph, msg, tip, name) in all {
                if !self.drops(name) {
                    let tool = self.tool(glyph, ph_glyph, msg, tip).transition(name);
                    // The picker takes the pointer.
                    children.push(if name == "bar-tool-picker" { tool.on_release() } else { tool });
                }
            }
        }
        // The gear stays even without the tools module, and on any monitor.
        children.push(
            self.tool(GEAR, PH_GEAR, Msg::Toggle(super::settings::WINDOW), crate::settings::tr("Ajustes", "Settings").into())
                .transition("bar-gear"),
        );
        if indicators && self.vertical {
            // Volume, network, battery and notifications in one capsule a
            // shade lighter than the block, instead of a divider above them.
            children.push(lit(self.indicators().with(|s| s.background = Some(capsule_bg())), side::shows(self.st, "quicksettings")).with(|s| {
                // The last piece of the bar: as wide and as far from its
                // end as the avatar's block at the other one.
                let end = if crate::settings::with(|s| s.module("power")) { 0.25 * EM } else { 0.0 };
                s.margin = gtrbl(0.3 * EM, end, end, end);
            }));
        } else if indicators {
            children.push(divider(self.vertical));
            children.push(self.indicators());
        }
        if self.vertical {
            // Design 2: tools sit flat on the panel, only the indicators'
            // capsule is highlighted.
            return group(Direction::Column, children).with(|s| {
                s.background = None;
                s.shadows.clear();
            });
        }
        group(Direction::Row, children)
    }

    fn power(&self) -> Element<Msg> {
        let pad = if self.vertical {
            gall(0.4 * V_ICON)
        } else {
            gvh(0.0, 0.7 * H_ICON)
        };
        let child = if self.vertical { ph(PH_POWER, self.icon_size()) } else { label(POWER, self.icon_size()) }
            .with(|s| s.padding = pad);
        let e = keep_color(
            button(
                child,
                true,
                theme::PANEL_BUTTON_RADIUS,
                Some(Msg::Toggle("powermenu")),
            ),
            red(),
        );
        side::name(lit(e, side::shows(self.st, "powermenu")), "power")
    }
}

/// An indicator with a popup of its own in the notch.
fn own_menu(st: &State, e: Element<Msg>, name: &str, pop: Pop) -> Element<Msg> {
    let e = e.with(|s| s.radius = Radius::all(theme::PANEL_BUTTON_RADIUS * 0.5)).on_click(Msg::Notch(notch::Act::Pop(pop)));
    side::name(lit(e, side::shows_pop(st, pop)), name)
}

// ---------------------------------------------------------------- shared with pildora

/// Settings → Avatar's copy, or the plain one of eww/assets.
pub(super) fn avatar_path() -> std::path::PathBuf {
    crate::settings::with(|s| !s.avatar().is_empty())
        .then(crate::services::avatars::avatar_file)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| super::assets_dir().join(AVATAR))
}

/// Ajustes → Workspaces → Indicadores: the last used app of an occupied
/// workspace (`wm` → `top`), as a Nerd Font glyph (Nerd Font style) or an
/// icon `logical` px wide drawn by services/wsicons.rs, tinted `grey` in the
/// grey style and for apps the Nerd Font style has no glyph for (so they go
/// with the glyphs); the ring while it loads or without one.
fn ws_app_mark(st: &State, w: &Value, icon_style: &str, logical: f32, grey: [u8; 3]) -> WsMark {
    let apps = json_list(w, "apps");
    let Some(app) = w.get("top").and_then(Value::as_u64).and_then(|i| apps.get(i as usize)) else {
        return WsMark::Glyph(WS_OCCUPIED);
    };
    let (class, instance) = (json_str(app, "class"), json_str(app, "instance"));
    if icon_style == "nerd" {
        if let Some(glyph) = super::app_glyphs::known(class, instance) {
            return WsMark::Glyph(glyph.nerd());
        }
    }
    // Drawn at the bar's device size, so the UI only loads it.
    let scale = crate::ui::scale::global().times(super::bar_factor());
    let size = scale.px(logical).round().max(1.0) as u32;
    match app_icon(st, app, size, (icon_style != "color").then_some(grey)) {
        Some(path) => WsMark::Image(path),
        None => WsMark::Glyph(WS_OCCUPIED),
    }
}

/// The PNG of a window's app (`services/wsicons.rs`), `size` device px wide:
/// None while it is being drawn, or without an icon.
fn app_icon(st: &State, app: &Value, size: u32, tint: Option<[u8; 3]>) -> Option<String> {
    use crate::services::wsicons;
    let (class, instance) = (json_str(app, "class"), json_str(app, "instance"));
    let key = wsicons::key(&wsicons::app_id(class, instance), size, tint);
    let known = st.topic("wsicons")["icons"].get(&key).and_then(Value::as_str);
    if known.is_none() {
        wsicons::want(wsicons::Want {
            class: class.to_owned(),
            instance: instance.to_owned(),
            window: app.get("window").and_then(Value::as_u64).unwrap_or(0) as u32,
            render: Some((size, tint)),
        });
    }
    known.filter(|p| !p.is_empty()).map(str::to_owned)
}

/// The last used app of a workspace.
pub(super) fn workspace_app(w: &Value) -> Option<&Value> {
    json_list(w, "apps").get(w.get("top")?.as_u64()? as usize)
}

/// Its icon for the top bar, `logical` px wide; in the grey style tinted with
/// `text`.
pub(super) fn workspace_icon(st: &State, w: &Value, logical: f32, text: Color) -> Option<String> {
    let app = workspace_app(w)?;
    let grey = crate::settings::with(|s| s.ws_icon_style() == "grey");
    let size = crate::ui::scale::global().px(logical).round().max(1.0) as u32;
    app_icon(st, app, size, grey.then_some([text.r, text.g, text.b]))
}

/// The windows of a workspace, one per line: app name (or class) and title.
pub(super) fn workspace_tooltip(st: &State, w: &Value) -> Option<String> {
    use crate::services::wsicons;
    let apps = json_list(w, "apps");
    if apps.is_empty() {
        return None;
    }
    let names = &st.topic("wsicons")["names"];
    let mut lines: Vec<String> = apps
        .iter()
        .take(WS_TIP_LINES)
        .map(|a| {
            let (class, instance) = (json_str(a, "class"), json_str(a, "instance"));
            let id = wsicons::app_id(class, instance);
            let name = match names.get(&id).and_then(Value::as_str) {
                Some(n) if !n.is_empty() => n.to_owned(),
                known => {
                    if known.is_none() {
                        wsicons::want(wsicons::Want {
                            class: class.to_owned(),
                            instance: instance.to_owned(),
                            window: a.get("window").and_then(Value::as_u64).unwrap_or(0) as u32,
                            render: None,
                        });
                    }
                    if id.is_empty() { "?".to_owned() } else { id }
                }
            };
            // "Draft - Text Editor" of Text Editor: the name goes once.
            let title = json_str(a, "title").trim();
            let short = title.strip_suffix(name.as_str()).and_then(|t| t.trim_end().strip_suffix(['-', '—', '–', '|']));
            let title = short.map_or(title, str::trim_end);
            if title.is_empty() || title == name {
                name
            } else {
                format!("{name} — {}", short_title(title, WS_TIP_TITLE))
            }
        })
        .collect();
    if apps.len() > WS_TIP_LINES {
        let more = apps.len() - WS_TIP_LINES;
        lines.push(crate::i18n::with(crate::i18n::tr("y {} más", "and {} more"), &more));
    }
    Some(lines.join("\n"))
}

/// On a full desktop the wheel changes workspace, as on the top bar.
pub fn ws_wheel(e: Element<Msg>) -> Element<Msg> {
    use super::notch::{bar, bar_ws, Act};
    if !crate::session::full() || !crate::settings::with(|s| s.b("workspaces.wheel")) {
        return e;
    }
    let out = bar::output();
    e.on_scroll(move |d| Msg::Notch(Act::Bar(bar::Act::Ws(bar_ws::Act::Scroll(d, out.clone())))))
}

/// The workspace buttons of the other styles for the pildora bar, each
/// `along` px on the bar's axis, with `hide` empty ones left out
/// (`shown_workspaces`).
pub(super) fn workspace_buttons(st: &State, vertical: bool, along: f32, hide: usize) -> Vec<Element<Msg>> {
    Bar { st, vertical, drop: Drop { ws: hide, ..Drop::default() } }.ws_buttons(Some(along))
}

fn bin(e: Element<Msg>, margin: Edges) -> Element<Msg> {
    e.with(|s| s.margin = margin)
}

// ---------------------------------------------------------------- vertical

/// The clock text with Settings' format. The default keeps the sys topic's
/// hour and minutes (fixtures and the exact old output); others format now.
fn clock_text() -> Option<String> {
    let fmt = crate::settings::with(|s| s.clock_effective(false));
    if fmt == crate::settings::DEFAULT_CLOCK {
        return None;
    }
    crate::settings::format_clock(&fmt, &chrono::Local::now())
}

/// `meridiem`: false when the bar is too short for a custom format's
/// AM/PM (`DROPS`).
fn v_clock(st: &State, meridiem: bool) -> Element<Msg> {
    let clock = st.topic("sys").get("clock").unwrap_or(&Value::Null);
    let f = 1.4 * EM;
    let sep = || {
        separator(2, 0.15 * EM, fg()).with(|s| {
            s.min_height = Some(px(0.2 * EM));
            s.padding = gvh(0.0, 0.3 * EM);
        })
    };
    let groups = match clock_text() {
        Some(text) => crate::settings::clock_lines(&text),
        None => vec![
            vec![json_str(clock, "hour").to_owned()],
            vec![json_str(clock, "minutes").to_owned()],
        ],
    };
    let mut lines = Vec::new();
    for (i, group) in groups.into_iter().enumerate() {
        if i > 0 {
            lines.push(sep());
        }
        // Words (AM/PM, day names) a bit smaller than the digits.
        lines.extend(group.into_iter().filter(|w| meridiem || !is_meridiem(w)).map(|w| {
            let size = if w.chars().all(|c| c.is_ascii_digit()) { f } else { 0.85 * EM };
            label(w, size)
        }));
    }
    let inner = column(lines).with(|s| s.padding = gall(0.4 * EM));
    // `&.clock { @include button($flat: false) }`: default $radii.
    let e = button(inner, false, theme::RADII, Some(Msg::Toggle("calendar")));
    side::name(lit(e, side::shows(st, "calendar")), "clock")
}

fn v_media(st: &State) -> Option<Element<Msg>> {
    let media = st.topic("media");
    if json_list(media, "players").is_empty() {
        return None;
    }
    let p = media.get("preferred").unwrap_or(&Value::Null);
    let name = json_str(p, "name");
    let r = theme::PANEL_BUTTON_RADIUS;
    let bin_margin = gvh(0.2 * EM, 0.4 * EM);
    let mut out = Vec::with_capacity(2);
    if !name.is_empty() {
        // `.media .controls button { .icon }`: the button is 1.3em and its
        // label another 1.3em of that.
        let ctl = |glyph: &str, enabled: bool, action: &str| {
            let mut b = row(vec![label(glyph, V_ICON * 1.3).expand(true)])
                .with(|s| s.color = Some(fg().transparentize(0.3)))
                .hover(crate::ui::Style {
                    color: Some(fg().transparentize(0.15)),
                    ..crate::ui::Style::new()
                })
                .pressed(crate::ui::Style {
                    color: Some(fg()),
                    ..crate::ui::Style::new()
                });
            if enabled {
                b = b.on_click(run(&["player", name, action]));
            }
            b
        };
        let status = json_str(p, "status");
        let (normal, hover, _) = theme::button(false, r);
        let controls = column(vec![
            ctl(PREV, json_bool(p, "canPrev"), "prev"),
            ctl(
                if status == "Playing" { PAUSE } else { PLAY },
                json_bool(p, "canPlay"),
                "play-pause",
            ),
            ctl(NEXT, json_bool(p, "canNext"), "next"),
        ])
        .style(normal)
        .hover(hover);
        out.push(bin(controls, bin_margin));
    }
    let owned = name.to_owned();
    let icon = label(json_str(p, "icon"), V_ICON).with(|s| s.color = player_color(name));
    let player = lit(button(icon, true, r, Some(Msg::Toggle("media"))), side::shows(st, "media"));
    let player = side::name(player, "notch")
        .with(|s| s.min_height = Some(px(2.6 * EM)))
        .on_scroll(move |d| Msg::Run(vec!["player".into(), owned.clone(), scroll_word(d)]));
    out.push(bin(player, bin_margin));
    Some(column(out))
}

/// A clock word that says a. m. or p. m. (chrono's %p, %P or the 12a's).
pub(super) fn is_meridiem(w: &str) -> bool {
    matches!(w.to_ascii_lowercase().as_str(), "am" | "pm" | "a. m." | "p. m." | "a.m." | "p.m.")
}

/// `bar` (vbar.yuck): window bar_left, on the session's screen.
pub fn vertical(st: &State) -> Element<Msg> {
    vertical_on(st, st.screen)
}

/// Main-axis length of `parts` laid one after the other with the bar's
/// font (what a center box needs not to cut or overlap any of them).
fn length(dir: Direction, parts: Vec<Element<Msg>>) -> f32 {
    let probe = crate::ui::flex(dir, 0.0, false, parts)
        .with(|s| {
            s.font_size = Some(EM);
            s.font_weight = Some(FontWeight::Bold);
        })
        .key("bar_fit_probe")
        .halign(Align::Start)
        .valign(Align::Start);
    let r = crate::ui::locate(&row(vec![probe]), 20000.0, 20000.0, "bar_fit_probe");
    r.map_or(0.0, |(_, _, w, h)| if dir == Direction::Column { h } else { w })
}

/// The first `Drop::steps` that lets `parts(drop)` fit `room` px (None =
/// unknown size: everything shows), or the last one.
fn fitted(st: &State, dir: Direction, room: Option<f32>, parts: impl Fn(Drop) -> Vec<Element<Msg>>) -> Drop {
    let Some(room) = room.filter(|r| *r > 0.0) else {
        return Drop::default();
    };
    let mut last = Drop::default();
    for d in Drop::steps(hideable_workspaces(st)) {
        last = d;
        if length(dir, parts(d)) <= room {
            break;
        }
    }
    last
}

/// The vertical bar's start, center and end with `drop` left out.
fn vertical_parts(st: &State, drop: Drop) -> [Element<Msg>; 3] {
    let b = Bar { st, vertical: true, drop };
    let top_m = gtrbl(0.4 * EM, 0.4 * EM, 0.0, 0.4 * EM);
    let mid_m = gvh(0.2 * EM, 0.4 * EM);
    let bot_m = gtrbl(0.0, 0.4 * EM, 0.4 * EM, 0.4 * EM);

    let mut left = vec![bin(b.nav(), top_m)];
    if let Some(m) = b.mode() {
        left.push(bin(m, top_m).transition("bar-mode"));
    }
    if let Some(rec) = super::snip::indicator(st, true) {
        left.push(bin(rec, top_m).transition("bar-rec"));
    }
    let (show_clock, show_media, show_tray) =
        crate::settings::with(|s| (s.module("clock"), s.module("media"), s.module("tray")));
    let mut center = Vec::new();
    if show_clock {
        center.push(bin(v_clock(st, !b.drops("bar-meridiem")), mid_m).transition("bar-clock"));
    }
    if let Some(media) = v_media(st).filter(|_| show_media && !b.drops("bar-media")) {
        if show_clock {
            center.push(separator(3, 0.3 * EM, fg().transparentize(0.6)).with(|s| {
                s.margin = gvh(0.3 * EM, 0.0);
                s.padding = gvh(0.0, 0.8 * EM);
            }));
        }
        center.push(media.transition("bar-media"));
    }
    let mut right = vec![bin(b.system(), bot_m)];
    if crate::settings::with(|s| s.module("power")) {
        right.push(bin(b.power(), bot_m).transition("bar-power"));
    }
    if let Some(tray) = super::tray::bar(st, true).filter(|_| show_tray && !b.drops("bar-tray")) {
        right.insert(0, bin(tray, bot_m).transition("bar-tray"));
    }
    [column(left).valign(Align::Start), column(center), column(right).valign(Align::End)]
}

/// Where a piece of the side bar is (x, y, w, h on the screen), for the menu
/// that comes out of it: the one with the key `side/<name>`. `None` when the
/// bar doesn't show it.
pub fn item_box(st: &State, screen: Screen, name: &str) -> Option<(f32, f32, f32, f32)> {
    let dock = super::left_dock();
    let on = Screen { width: dock as u32, ..screen };
    let window = st.pos.window();
    let (x, y, w, h) = if theme::nosbar() {
        side::piece_box(st, window, on, name)?
    } else {
        // Laid out in its own size, which the engine scales.
        let f = super::bar_factor();
        let (x, y, w, h) = crate::ui::locate(&super::side_view(st, window, on), dock / f, screen.height as f32 / f, &format!("side/{name}"))?;
        (x * f, y * f, w * f, h * f)
    };
    let left = if st.pos == BarPos::Right { screen.width as f32 - dock } else { 0.0 };
    Some((left + x, y, w, h))
}

/// The vertical bar on a monitor of `screen` logical size: when its
/// content is longer than the monitor, it lets go of `DROPS` one by one.
pub fn vertical_on(st: &State, screen: Screen) -> Element<Msg> {
    let m = vertical_margin(st.pos);
    let room = (screen.height > 0)
        .then(|| screen.height as f32 / super::bar_factor() - m.top - m.bottom - 2.0 * theme::BORDER_WIDTH);
    let drop = fitted(st, Direction::Column, room, |d| vertical_parts(st, d).into());
    let [left, center, right] = vertical_parts(st, drop);
    center_box(Direction::Column, Some(left), Some(center), Some(right))
    .with(|s| {
        s.min_width = Some(px(2.2 * EM));
        // Explicit, so the bar size factor also scales unsized labels.
        s.font_size = Some(EM);
        s.font_weight = Some(FontWeight::Bold);
        s.color = Some(fg());
        s.background = Some(bar_bg());
        s.radius = Radius::all(theme::PANEL_RADIUS);
        s.border_width = theme::BORDER_WIDTH;
        s.border_color = Some(theme::popover_border_color());
        s.shadows = vec![Shadow {
            x: 0.0,
            y: 0.0,
            blur: 5.0,
            spread: 0.0,
            color: Color::rgba(0, 0, 0, 77),
            inset: false,
        }];
        s.margin = m;
    })
}

/// Room around the vertical panel in its window, before the size setting.
fn vertical_margin(pos: BarPos) -> Edges {
    if !super::notch::on() {
        return theme::vbar_margin();
    }
    let f = super::bar_factor();
    let (edge, inner) = (super::EDGE / f, super::DOCK_SHADOW / f);
    if pos == BarPos::Right {
        Edges::trbl(edge, edge, edge, inner)
    } else {
        Edges::trbl(edge, inner, edge, edge)
    }
}

// ---------------------------------------------------------------- horizontal

/// `with_date`: false when the bar is too narrow for it (`DROPS`).
fn h_clock(st: &State, with_date: bool) -> Element<Msg> {
    let clock = st.topic("sys").get("clock").unwrap_or(&Value::Null);
    // Ajustes → Barra → Fecha (on by default here).
    let date = with_date && crate::settings::with(|s| s.clock_date(true));
    // The date in the bar's language (the service writes it in English).
    let day = || crate::settings::format_clock("%b. %d. %A", &chrono::Local::now()).unwrap_or_default();
    let panel = match (clock_text(), date) {
        (Some(t), true) => format!("{t}  |  {}", day()),
        (Some(t), false) => t,
        (None, true) => {
            let panel = json_str(clock, "panel");
            match panel.split_once("  |  ") {
                Some((time, _)) => format!("{time}  |  {}", day()),
                None => panel.to_owned(),
            }
        }
        (None, false) => format!("{}:{}", json_str(clock, "hour"), json_str(clock, "minutes")),
    };
    let child = text(panel).with(|s| s.padding = gvh(0.0, 0.7 * H_FONT));
    button(
        child,
        true,
        theme::PANEL_BUTTON_RADIUS,
        Some(Msg::Toggle("calendar")),
    )
}

fn h_media(st: &State) -> Option<Element<Msg>> {
    let p = st.topic("media").get("preferred").unwrap_or(&Value::Null);
    let name = json_str(p, "name");
    if name.is_empty() {
        return None;
    }
    let inner = row(vec![
        label(json_str(p, "icon"), H_ICON).with(|s| {
            s.color = player_color(name);
            s.margin = gtrbl(0.0, 0.2 * H_ICON, 0.0, 0.0);
        }),
        text(format!(
            "{} - {}",
            json_str(p, "artist"),
            json_str(p, "title")
        )),
    ])
    .with(|s| s.padding = gvh(0.0, 0.7 * H_FONT));
    let owned = name.to_owned();
    Some(
        button(
            inner,
            true,
            theme::PANEL_BUTTON_RADIUS,
            Some(run(&["player", name, "play-pause"])),
        )
        .on_scroll(move |d| Msg::Run(vec!["player".into(), owned.clone(), scroll_word(d)])),
    )
}

/// `hbar` (hbar.yuck): window bar_top, on the session's screen.
pub fn horizontal(st: &State) -> Element<Msg> {
    horizontal_on(st, st.screen)
}

/// The horizontal bar's start and end groups with `drop` of `DROPS` out
/// (the music in the middle takes what they leave).
fn horizontal_sides(st: &State, drop: Drop) -> [Element<Msg>; 2] {
    let b = Bar { st, vertical: false, drop };
    let m = gvh(3.0, 2.0);
    let show_clock = crate::settings::with(|s| s.module("clock"));
    let show_tray = crate::settings::with(|s| s.module("tray"));
    let mut left = vec![bin(b.nav(), m)];
    if show_clock {
        left.push(bin(h_clock(st, !b.drops("bar-date")), m).transition("bar-clock"));
    }
    if let Some(mode) = b.mode() {
        left.push(bin(mode, m).transition("bar-mode"));
    }
    if let Some(rec) = super::snip::indicator(st, false) {
        left.push(bin(rec, m).transition("bar-rec"));
    }
    let mut right = vec![bin(b.system(), m)];
    if crate::settings::with(|s| s.module("power")) {
        right.push(bin(b.power(), gtrbl(3.0, 4.0, 3.0, 2.0)).transition("bar-power"));
    }
    if let Some(tray) = super::tray::bar(st, false).filter(|_| show_tray && !b.drops("bar-tray")) {
        right.insert(0, bin(tray, m).transition("bar-tray"));
    }
    [row(left), row(right).halign(Align::End)]
}

/// The horizontal bar on a monitor of `screen` logical size: when its
/// sides are wider than the monitor, it lets go of `DROPS` one by one.
pub fn horizontal_on(st: &State, screen: Screen) -> Element<Msg> {
    let m = gvh(3.0, 2.0);
    let show_media = crate::settings::with(|s| s.module("media"));
    let room = (screen.width > 0).then(|| screen.width as f32 / super::bar_factor());
    let drop = fitted(st, Direction::Row, room, |d| horizontal_sides(st, d).into());
    let [left, right] = horizontal_sides(st, drop);
    let center = h_media(st)
        .filter(|_| show_media)
        .map(|e| bin(e, m))
        .unwrap_or_else(|| row(vec![]));

    let panel = center_box(Direction::Row, Some(left), Some(center), Some(right))
        .with(|s| s.min_height = Some(px(2.2 * H_PANEL_FONT)))
        .expand(true);
    // border-bottom: $border_width solid $popover_border_color
    let border = row(vec![]).with(|s| {
        s.min_height = Some(theme::BORDER_WIDTH);
        s.background = Some(theme::popover_border_color());
    });
    // On the windows' side.
    let parts = if st.pos == BarPos::Bottom { vec![border, panel] } else { vec![panel, border] };
    column(parts).with(|s| {
        s.font_size = Some(EM);
        s.font_weight = Some(FontWeight::Bold);
        s.color = Some(fg());
        s.background = Some(bar_bg());
    })
}

/// The bar's background with Ajustes → Barra → Opacidad.
fn bar_bg() -> Color {
    let opacity = super::bar_opacity();
    if opacity < 1.0 {
        bg().alpha(opacity)
    } else {
        bg()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cut_with_an_ellipsis() {
        assert_eq!(short_title("kitty", 48), "kitty");
        assert_eq!(short_title("abcdef", 4), "abc…");
        assert_eq!(short_title("ab  cdef", 4), "ab…");
        assert_eq!(short_title("ñañañaña", 5), "ñañañ".chars().take(4).collect::<String>() + "…");
    }

    #[test]
    fn occupied_workspaces_show_the_last_used_app() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let ws = json!({"id": 2, "windows": 2, "top": 1, "apps": [
            {"class": "kitty", "instance": "kitty", "title": "~/src", "window": 11},
            {"class": "firefox", "instance": "Navigator", "title": "GitHub — Mozilla Firefox", "window": 12}]});
        app.st.topics.insert("wm", json!({"workspaces": [ws.clone()], "active": 1}));
        let bar = Bar { st: &app.st, vertical: true, drop: Drop::default() };
        // Nerd Font: straight from the map.
        assert_eq!(bar.ws_mark(&ws, "nerd"), WsMark::Glyph("\u{f0239}"));
        // Color: the ring until the service publishes the icon, then the PNG.
        assert_eq!(bar.ws_mark(&ws, "color"), WsMark::Glyph(WS_OCCUPIED));
        let size = crate::ui::scale::global()
            .times(super::super::bar_factor())
            .px((V_ICON * WS_ICON_SCALE).round())
            .round() as u32;
        let key = crate::services::wsicons::key("firefox", size, None);
        let grey = crate::services::wsicons::key("firefox", size, Some([0xee, 0xee, 0xee]));
        app.st.topics.insert(
            "wsicons",
            json!({"names": {"kitty": "kitty", "firefox": "Firefox"},
                   "icons": {key: "/run/x/firefox.png", grey: ""}}),
        );
        let bar = Bar { st: &app.st, vertical: true, drop: Drop::default() };
        assert_eq!(bar.ws_mark(&ws, "color"), WsMark::Image("/run/x/firefox.png".into()));
        // No icon anywhere: the ring.
        assert_eq!(bar.ws_mark(&ws, "grey"), WsMark::Glyph(WS_OCCUPIED));
        // Without `top` (an older topic): the ring.
        assert_eq!(bar.ws_mark(&json!({"id": 3, "windows": 1}), "color"), WsMark::Glyph(WS_OCCUPIED));
        assert_eq!(
            bar.ws_tooltip(&ws).unwrap(),
            "kitty — ~/src\nFirefox — GitHub — Mozilla Firefox"
        );
        assert_eq!(bar.ws_tooltip(&json!({"id": 4, "windows": 0, "apps": []})), None);
        // The name of the app at the end of its title goes once.
        let tip = |title: &str| bar.ws_tooltip(&json!({"apps": [{"class": "kitty", "title": title}]})).unwrap();
        assert_eq!((tip("Notes - kitty"), tip("Open kitty")), ("kitty — Notes".into(), "kitty — Open kitty".into()));
        // Many windows: the first ones and a count.
        let many: Vec<_> = (0..10).map(|i| json!({"class": format!("c{i}"), "title": ""})).collect();
        let tip = bar.ws_tooltip(&json!({"apps": many})).unwrap();
        assert_eq!(tip.lines().count(), WS_TIP_LINES + 1);
        assert!(tip.starts_with("c0\nc1"));
    }

    #[test]
    fn nerd_style_shows_apps_without_a_glyph_by_their_grey_icon() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let ws = |class: &str, instance: &str| {
            json!({"id": 2, "windows": 1, "top": 0, "apps": [{"class": class, "instance": instance, "title": "", "window": 7}]})
        };
        // vesktop is a Discord client: Discord's glyph.
        let bar = Bar { st: &app.st, vertical: true, drop: Drop::default() };
        assert_eq!(bar.ws_mark(&ws("vesktop", ""), "nerd"), WsMark::Glyph("\u{f066f}"));
        // heron-app has no glyph: its own icon, grey like the glyphs (the
        // ring until it is drawn), not the ring for good.
        let heron = ws("heron-app", "heron-app");
        assert_eq!(bar.ws_mark(&heron, "nerd"), WsMark::Glyph(WS_OCCUPIED));
        let size = crate::ui::scale::global()
            .times(super::super::bar_factor())
            .px((V_ICON * WS_ICON_SCALE).round())
            .round() as u32;
        let c = fg();
        let id = crate::services::wsicons::app_id("heron-app", "heron-app");
        let grey = crate::services::wsicons::key(&id, size, Some([c.r, c.g, c.b]));
        let color = crate::services::wsicons::key(&id, size, None);
        app.st.topics.insert("wsicons", json!({"icons": {grey: "/run/x/heron-grey.png", color: "/run/x/heron.png"}}));
        let bar = Bar { st: &app.st, vertical: true, drop: Drop::default() };
        assert_eq!(bar.ws_mark(&heron, "nerd"), WsMark::Image("/run/x/heron-grey.png".into()));
        assert_eq!(bar.ws_mark(&heron, "grey"), WsMark::Image("/run/x/heron-grey.png".into()));
        assert_eq!(bar.ws_mark(&heron, "color"), WsMark::Image("/run/x/heron.png".into()));
    }

    /// Offscreen PNGs of the workspace icons with the host's real icons, in
    /// every style, both positions and all sizes:
    /// `scripts/dev/cargo-prueba test --release --lib render_ws_icons -- --ignored`
    /// (writes target/wsicons-shots/). Changes the global theme: run alone.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_ws_icons() {
        use crate::services::wsicons;
        use crate::settings::{self as cfg, Settings, Val};
        use serde_json::{json, Map};
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wsicons-shots");
        let dir = out.join("icons");
        let mut app = super::super::ShellApp::new();
        app.st.topics.insert(
            "sys",
            json!({"clock": {"hour": "14", "minutes": "05", "panel": "14:05  |  Dec. 07. Monday"},
                   "network": {"type": "wifi", "style": "high", "icon": "x", "label": "Casa"}}),
        );
        let windows = [
            ("kitty", "kitty", "~/src"),
            ("firefox", "Navigator", "GitHub — Mozilla Firefox"),
            ("Code", "code", "bar.rs - shell - Visual Studio Code"),
            ("org.gnome.Nautilus", "org.gnome.Nautilus", "Downloads"),
            ("XEyes", "xeyes", "xeyes"),
            ("Spotify", "spotify", "Spotify Premium"),
            ("burp-StartBurp", "burp-StartBurp", "Burp Suite Community Edition"),
        ];
        let ws: Vec<_> = (1..=9)
            .map(|i| match windows.get(i - 1) {
                Some((class, instance, title)) => json!({"id": i, "windows": 1, "top": 0,
                    "apps": [{"class": class, "instance": instance, "title": title, "window": 0}]}),
                None => json!({"id": i, "windows": 0, "apps": []}),
            })
            .collect();
        app.st.topics.insert("wm", json!({"workspaces": ws, "active": 1}));
        let mut s = Settings::builtin();
        s.set("workspaces.count", Val::Int(9)).unwrap();
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for size in ["compact", "normal", "big"] {
                for style in ["color", "grey", "nerd"] {
                    s.set("bar.size", Val::Str(size.into())).unwrap();
                    s.set("workspaces.icon_style", Val::Str(style.into())).unwrap();
                    cfg::install(s.clone());
                    let f = super::super::bar_factor();
                    let scale = crate::ui::scale::global().times(f);
                    let mut names = Map::new();
                    let mut icons = Map::new();
                    for vertical in [true, false] {
                        let font = if vertical { V_ICON } else { H_ICON };
                        let px = scale.px((font * WS_ICON_SCALE).round()).round() as u32;
                        let tint = (style != "color").then(|| [fg().r, fg().g, fg().b]);
                        for (class, instance, _) in windows {
                            let (name, path) = wsicons::draw_now(class, instance, px, tint, &dir);
                            let id = wsicons::app_id(class, instance);
                            names.insert(id.clone(), name.into());
                            icons.insert(wsicons::key(&id, px, tint), path.into());
                        }
                    }
                    app.st.topics.insert("wsicons", json!({"names": names, "icons": icons}));
                    let tag = format!("{}-{size}-{style}", theme.as_str());
                    let w = super::super::left_dock();
                    app.st.pos = super::super::BarPos::Left;
                    crate::ui::render_to_png_scaled(vertical(&app.st), (w / f).round() as u32, (760.0 / f) as u32, scale, None, &out.join(format!("left-{tag}.png"))).unwrap();
                    app.st.pos = super::super::BarPos::Top;
                    crate::ui::render_to_png_scaled(horizontal(&app.st), (1200.0 / f) as u32, 35, scale, None, &out.join(format!("top-{tag}.png"))).unwrap();
                }
            }
        }
        // The tooltip text of the Firefox workspace.
        let b = Bar { st: &app.st, vertical: true, drop: Drop::default() };
        let tips: Vec<_> = json_list(app.st.topic("wm"), "workspaces").iter().filter_map(|w| b.ws_tooltip(w)).collect();
        std::fs::write(out.join("tooltips.txt"), tips.join("\n---\n")).unwrap();
        crate::theme::set(crate::theme::Theme::Dark);
        cfg::install(Settings::builtin());
    }

    /// Texts of a tree with the direction of the box that holds each one.
    fn texts(el: &Element<Msg>, dir: Option<Direction>, out: &mut Vec<(String, Option<Direction>, Option<Color>)>) {
        use crate::ui::Kind;
        match &el.kind {
            Kind::Text { text, .. } => out.push((text.clone(), dir, el.style.color)),
            Kind::Box { children, dir, .. } => children.iter().for_each(|c| texts(c, Some(*dir), out)),
            Kind::Overlay { children } => children.iter().for_each(|c| texts(c, None, out)),
            _ => {}
        }
    }

    #[test]
    fn battery_percentage_beside_the_drawn_battery() {
        use crate::settings::{self as cfg, Settings, Val};
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        let mut shown = |percent: u32, status: &str, vertical: bool| {
            app.st.topics.insert(
                "sys",
                json!({"network": {"type": "wifi", "style": "high"},
                       "battery": {"percent": percent, "status": status}}),
            );
            let mut out = Vec::new();
            texts(&Bar { st: &app.st, vertical, drop: Drop::default() }.indicators(), None, &mut out);
            out
        };
        let number = |out: &[(String, Option<Direction>, Option<Color>)], n: &str| {
            out.iter().find(|(t, _, _)| t == n).map(|(_, d, c)| (*d, *c))
        };
        let bolts = |out: &[(String, Option<Direction>, Option<Color>)]| {
            out.iter().filter(|(t, _, _)| t == BOLT).count()
        };
        // On by default: under the battery on the left, beside it on top.
        assert!(cfg::with(Settings::battery_percent));
        let out = shown(87, "Discharging", true);
        assert_eq!(number(&out, "87"), Some((Some(Direction::Column), Some(fg()))));
        assert_eq!(bolts(&out), 0);
        let out = shown(100, "Full", false);
        assert_eq!(number(&out, "100"), Some((Some(Direction::Row), Some(fg()))));
        assert!(number(&out, "100%").is_none());
        // Red only while low.
        assert_eq!(number(&shown(15, "Discharging", true), "15"), Some((Some(Direction::Column), Some(red()))));
        assert_eq!(number(&shown(15, "Charging", true), "15").unwrap().1, Some(fg()));
        // The bolt (with its cutout ring) only while charging, in both bars.
        for vertical in [true, false] {
            assert!(bolts(&shown(50, "Charging", vertical)) > 1);
            assert_eq!(bolts(&shown(80, "Not charging", vertical)), 0);
            assert_eq!(bolts(&shown(100, "Full", vertical)), 0);
        }
        // The switch hides the number; the battery and its bolt stay.
        let mut s = Settings::builtin();
        s.set("bar.battery_percent", Val::Bool(false)).unwrap();
        cfg::install(s);
        for vertical in [true, false] {
            let out = shown(87, "Charging", vertical);
            assert!(number(&out, "87").is_none());
            assert!(bolts(&out) > 1);
        }
        cfg::install(Settings::builtin());
        // No battery, nothing.
        app.st.topics.insert("sys", json!({"network": {"type": "wired"}, "battery": null}));
        let mut out = Vec::new();
        texts(&Bar { st: &app.st, vertical: true, drop: Drop::default() }.indicators(), None, &mut out);
        assert_eq!(bolts(&out), 0);
        assert!(out.iter().all(|(t, _, _)| t.parse::<u32>().is_err()));
    }

    #[test]
    fn battery_percentage_keeps_the_bar_width() {
        use crate::settings::{self as cfg, Settings, Val};
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        // Natural size of the indicators block, as the bar lays it out.
        let mut block = |on: bool, percent: u32, vertical: bool| {
            let mut s = Settings::builtin();
            s.set("bar.battery_percent", Val::Bool(on)).unwrap();
            cfg::install(s);
            app.st.topics.insert(
                "sys",
                json!({"network": {"type": "wifi", "style": "high"},
                       "battery": {"percent": percent, "status": "Charging"}}),
            );
            let ind = Bar { st: &app.st, vertical, drop: Drop::default() }.indicators().key("ind");
            let wrap = row(vec![ind.valign(Align::Start)]);
            let (_, _, w, h) = crate::ui::locate(&wrap, 2000.0, 2000.0, "ind").unwrap();
            (w, h)
        };
        let off = block(false, 100, true);
        for percent in [100, 88, 7] {
            // Left: as wide as without the number (the battery is wider than
            // "100"), a bit taller.
            let on = block(true, percent, true);
            assert!(on.0 <= off.0 + 0.01, "{percent}: {on:?} vs {off:?}");
            assert!(on.1 > off.1 && on.1 < off.1 + V_ICON, "{percent}: {on:?} vs {off:?}");
        }
        // Top: the bar keeps its height, the number only adds width.
        let off = block(false, 100, false);
        let on = block(true, 100, false);
        assert!(on.1 <= off.1 + 0.01 && on.0 > off.0, "{on:?} vs {off:?}");
        cfg::install(Settings::builtin());
    }

    /// Offscreen PNGs of the battery indicator: 100, 87, 15 (low), charging
    /// and the switch off, dark and light, every size, both positions, at the
    /// laptop's 1.6: `scripts/dev/cargo-prueba test --release --lib render_battery_percent -- --ignored`
    /// (writes target/battery-pct-shots/). Changes the global theme: run alone.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_battery_percent() {
        use crate::settings::{self as cfg, Settings, Val};
        use serde_json::json;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/battery-pct-shots");
        let mut app = super::super::ShellApp::new();
        let cases: &[(&str, u32, &str, bool)] = &[
            ("100", 100, "Full", true),
            ("87", 87, "Discharging", true),
            ("15-low", 15, "Discharging", true),
            ("87-charging", 87, "Charging", true),
            ("50-charging", 50, "Charging", true),
            ("15-charging", 15, "Charging", true),
            ("100-charging", 100, "Charging", true),
            ("87-off", 87, "Discharging", false),
            ("50-charging-off", 50, "Charging", false),
        ];
        let ws: Vec<_> = (1..=5).map(|i| json!({"id": i, "windows": i % 2})).collect();
        app.st.topics.insert("wm", json!({"workspaces": ws, "active": 1}));
        app.st.topics.insert("notifications", json!({"count": 0, "icon": "\u{f009a}"}));
        app.st.topics.insert("volume", json!({"level": 60, "icon": "\u{f057e}"}));
        let mut s = Settings::builtin();
        s.set("workspaces.count", Val::Int(5)).unwrap();
        s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for size in crate::settings::SIZES {
                for &(name, percent, status, on) in cases {
                    s.set("bar.size", Val::Str((*size).into())).unwrap();
                    s.set("bar.battery_percent", Val::Bool(on)).unwrap();
                    cfg::install(s.clone());
                    app.st.topics.insert(
                        "sys",
                        json!({"clock": {"hour": "02", "minutes": "05", "panel": "02:05 PM  |  Dec. 14. Monday"},
                               "network": {"type": "wifi", "style": "high", "label": "Casa", "icon": "\u{f05a9}"},
                               "battery": {"percent": percent, "status": status}}),
                    );
                    let f = super::super::bar_factor();
                    let scale = crate::ui::scale::Scale::new(1.6).times(f);
                    let tag = format!("{}-{size}-{name}", theme.as_str());
                    let w = super::super::left_dock();
                    app.st.pos = super::super::BarPos::Left;
                    crate::ui::render_to_png_scaled(vertical(&app.st), (w / f).round() as u32, (1000.0 / f) as u32, scale, None, &out.join(format!("left-{tag}.png"))).unwrap();
                    app.st.pos = super::super::BarPos::Top;
                    crate::ui::render_to_png_scaled(horizontal(&app.st), (1600.0 / f) as u32, 35, scale, None, &out.join(format!("top-{tag}.png"))).unwrap();
                }
            }
        }
        crate::theme::set(crate::theme::Theme::Dark);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_network_icon_opens_the_wifi_list_and_toggles_the_radio() {
        use crate::ui::Kind;
        use serde_json::json;
        fn right_clicks(el: &Element<Msg>, out: &mut Vec<String>) {
            let toggles = matches!(&el.on_right_click, Some(Msg::Run(a)) if a == &["wifi", "toggle"]);
            if toggles && matches!(el.on_click, Some(Msg::WifiList)) {
                out.push(el.tooltip.clone().unwrap_or_default());
            }
            match &el.kind {
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| right_clicks(c, out)),
                Kind::CenterBox { start, center, end, .. } => {
                    [start, center, end].into_iter().flatten().for_each(|c| right_clicks(c, out))
                }
                Kind::Scroll { child, .. } => right_clicks(child, out),
                _ => {}
            }
        }
        let mut app = super::super::ShellApp::new();
        app.st.topics.insert(
            "sys",
            json!({"network": {"type": "wifi", "style": "high", "icon": "x", "label": "Casa"}}),
        );
        for bar in [vertical(&app.st), horizontal(&app.st)] {
            let mut found = vec![];
            right_clicks(&bar, &mut found);
            assert_eq!(found, ["Casa"]);
        }
        // Radio off (from the last wifi topic): the icon says so.
        app.st.topics.insert("wifi", json!({"available": true, "enabled": false}));
        for bar in [vertical(&app.st), horizontal(&app.st)] {
            let mut found = vec![];
            right_clicks(&bar, &mut found);
            assert_eq!(found, ["Wi-Fi off"]);
        }
        // A cable in use wins over the radio.
        app.st.topics.insert("sys", json!({"network": {"type": "wired", "icon": "x", "label": "eth0"}}));
        let mut found = vec![];
        right_clicks(&vertical(&app.st), &mut found);
        assert_eq!(found, ["eth0"]);
    }

    #[test]
    fn ghost_only_on_the_focused_workspace() {
        assert_eq!(ws_glyph(true, true), WS_GHOST);
        assert_eq!(ws_glyph(true, false), WS_GHOST);
        assert_eq!(ws_glyph(false, true), WS_OCCUPIED);
        assert_eq!(ws_glyph(false, false), WS_EMPTY);
    }
}
