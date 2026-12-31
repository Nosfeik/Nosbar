//! How the windows look: `windows.*` and the effects as Hyprland
//! options, and its borders in the notch's colors.
//!
//! Methods: `aspecto {radio, margen, titulos}` (once it is here, Ajustes shows
//! the page of the windows, with `windows.layout` and `windows.border`),
//! `colores {…}`, `tema.gtk {claro, oscuro}`.
//!
//! A change goes to Hyprland at once (`eval`), and to its file a moment later
//! (`config`): what only `eval` said is lost when Hyprland reads its files again.
//! Both leave what `user.lua` sets as it is there: the file is read before it,
//! and the `eval` leaves it out (`hyprland::apply`).

use serde_json::{json, Value};

use std::sync::Mutex;

use super::super::{game, gnome, guard, hyprland, util};
use super::config;
use crate::settings::Settings;

/// Everything the windows take from Ajustes.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub radius: u32,
    /// Between the windows, and from them to the edge.
    pub gap: u32,
    pub border: u32,
    pub layout: String,
    pub blur: bool,
    pub shadows: bool,
    pub animations: bool,
    pub reduced: bool,
    /// On the time of the animations.
    pub slower: f32,
    pub glass: Glass,
    pub paint: Paint,
}

/// What Hyprland has to do for the shell's panes of glass (`services/behind.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Glass {
    /// There are none.
    #[default]
    None,
    /// Nothing: the bar has pictures of what is behind them.
    Own,
    /// Blur it: the bar has none. The surfaces say behind which of their pieces
    /// (`ui/wayland/blur.rs`).
    Blurred,
}

/// The notch's colors, as `colores` gives them.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    accent: String,
    on_accent: String,
    line: String,
    back: String,
    text: String,
    /// Of the shadow, 0 to 1.
    shadow: f64,
}

impl Paint {
    /// What the bar said last; until it says, the ones of a new install.
    pub fn read(v: &Value) -> Self {
        let color = |key: &str, or: &str| {
            let hex = v[key].as_str().and_then(|c| c.strip_prefix('#')).filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()));
            hex.unwrap_or(or).to_owned()
        };
        Self {
            accent: color("acento", "8fb4ff"),
            on_accent: color("sobre_acento", "171717"),
            line: color("linea", "2b2d33"),
            back: color("fondo", "171717"),
            text: color("texto", "eeeeee"),
            shadow: v["sombra"].as_f64().unwrap_or(0.35).clamp(0.0, 1.0),
        }
    }
}

const LAYOUTS: [&str; 3] = ["dwindle", "master", "scrolling"];

impl Look {
    pub fn of(s: &Settings, colors: &Value) -> Self {
        let e = s.effects(false);
        Self {
            // `animations.corners` is i3's switch; here none is 0.
            radius: s.window_radius(),
            gap: s.window_gap(),
            border: s.get("windows.border").as_float().unwrap_or(2.0).clamp(0.0, 6.0).round() as u32,
            layout: LAYOUTS.into_iter().find(|l| *l == s.s("windows.layout")).unwrap_or(LAYOUTS[0]).to_owned(),
            blur: e.blur,
            shadows: e.shadows,
            animations: e.animations,
            reduced: e.reduced,
            slower: s.anim_duration(),
            glass: super::super::behind::asks(),
            paint: Paint::read(colors),
        }
    }

    /// The options, in one `hl.config`.
    pub fn options(&self) -> String {
        let p = &self.paint;
        // Hyprland's inner gap is on each side of a window: two of them meet.
        let (inner, border) = (self.gap / 2, self.border);
        let shade = (p.shadow * 255.0).round() as u8;
        format!(
            r#"hl.config({{
    general = {{
        gaps_in = {inner}, gaps_out = {gap}, border_size = {border}, layout = "{layout}",
        col = {{ active_border = "rgb({accent})", inactive_border = "rgb({line})" }},
    }},
    decoration = {{
        rounding = {radius}, rounding_power = 2.4,
        shadow = {{ enabled = {shadows}, range = 22, render_power = 3, offset = {{ 0, 4 }}, color = "rgba(101420{shade:02x})", color_inactive = "rgba(101420{dim:02x})" }},
        blur = {{ enabled = {blur}, size = 7, passes = 3, noise = 0.012, vibrancy = 0.18, popups = true, popups_ignorealpha = 0.5 }},
    }},
    animations = {{ enabled = {animations} }},
    group = {{
        col = {{ border_active = "rgb({accent})", border_inactive = "rgb({line})", border_locked_active = "rgb({accent})", border_locked_inactive = "rgb({line})" }},
        groupbar = {{ col = {{ active = "rgb({accent})", inactive = "rgb({back})" }}, text_color = "rgb({on_accent})", text_color_inactive = "rgb({text})" }},
    }},
}})
"#,
            gap = self.gap,
            layout = self.layout,
            radius = self.radius,
            shadows = self.shadows,
            // Hyprland blurs nothing without it: `windows` keeps them out of it.
            blur = self.blur || self.glass == Glass::Blurred,
            animations = self.animations,
            dim = shade / 2,
            accent = p.accent,
            on_accent = p.on_accent,
            line = p.line,
            back = p.back,
            text = p.text,
        )
    }

    /// The curves and the times. Reduced: things appear and go in place.
    pub fn motion(&self) -> String {
        // What crosses the whole screen has GNOME's: an ease-out cubic of 250 ms.
        // The last pixels of the other one take too long to get there.
        let mut out = String::from(
            "hl.curve(\"nosbar\", { type = \"bezier\", points = { { 0.22, 1 }, { 0.36, 1 } } })\n\
             hl.curve(\"nosbar-workspaces\", { type = \"bezier\", points = { { 0.33, 1 }, { 0.68, 1 } } })\n",
        );
        // Reduced, a fade is as long as it takes not to be a blink.
        let slower = |time: f32| if self.reduced { (time * self.slower).min(1.0) } else { time * self.slower };
        let mut leaf = |name: &str, on: bool, time: f32, style: &str| {
            let curve = if name.to_lowercase().contains("workspace") { "nosbar-workspaces" } else { "nosbar" };
            let style = if style.is_empty() { String::new() } else { format!(", style = \"{style}\"") };
            out += &format!("hl.animation({{ leaf = \"{name}\", enabled = {on}, speed = {:.2}, bezier = \"{curve}\"{style} }})\n", slower(time));
        };
        let moves = !self.reduced;
        leaf("global", true, 3.0, "");
        leaf("border", true, 2.5, "");
        leaf("windows", moves, 3.4, "");
        leaf("windowsIn", moves, 3.0, "popin 88%");
        leaf("windowsOut", moves, 2.0, "popin 92%");
        leaf("fade", true, 2.2, "");
        leaf("layers", true, 2.4, "fade");
        leaf("workspaces", true, if moves { 2.5 } else { 2.0 }, if moves { "slide" } else { "fade" });
        leaf("specialWorkspace", true, if moves { 2.5 } else { 2.0 }, if moves { "slidevert" } else { "fade" });
        // `no_anim` (`layers`) doesn't reach the fade of a new layer, and no rule
        // does: a menu that is one black shape with the bar came out of it half
        // clear. Hyprland says who opens before it draws it: it is off when it is
        // one of ours, and as it was for the ones of anybody else.
        out += &format!(
            r#"if nosbar_fade then pcall(function() nosbar_fade:remove() end) end
nosbar_fade = hl.on("layer.opened", function(l) (nosbar_ours or hl).animation({{ leaf = "fadeLayersIn", enabled = not (l and l.namespace:sub(1, {}) == "{OURS}"), speed = {:.2}, bezier = "nosbar" }}) end)
"#,
            OURS.len(),
            slower(2.2),
        );
        out
    }

    /// The rules of our own surfaces.
    pub fn layers(&self) -> String {
        // Nosbar moves its own; the other rule is a fade more on top of it.
        let mut out = format!("hl.layer_rule({{ name = \"nosbar\", match = {{ namespace = \"^{OURS}\" }}, no_anim = true }})\n");
        // Over the alpha of their shadows, which would get a halo, and under the
        // least the bar can have (`bar.opacity`). The shadow of a pane of glass has
        // up to 0.42; where it asks for the blur itself, it is of a surface that is
        // as good as clear, and the rule would only be in its way.
        out += &format!(
            "hl.layer_rule({{ name = \"nosbar-blur\", match = {{ namespace = \"^{OURS}({})$\" }}, blur = {}, ignore_alpha = {} }})\n",
            BLURRED.join("|"),
            self.blur && self.glass != Glass::Blurred,
            match self.glass {
                Glass::None => 0.38,
                Glass::Own => 0.6,
                Glass::Blurred => 0.0,
            },
        );
        out
    }

    /// The blur is on for our glass and nobody asked it for the windows.
    fn only_ours(&self) -> bool {
        self.glass == Glass::Blurred && !self.blur
    }
    fn windows(&self) -> String {
        format!("hl.window_rule({{ name = \"nosbar-no-blur\", match = {{ class = \".*\" }}, no_blur = {} }})\n", self.only_ours())
    }

    pub fn lua(&self) -> String {
        self.options() + &self.motion() + &self.layers() + &if self.only_ours() { self.windows() } else { String::new() }
    }
}

/// The surfaces of nosbar (`ui/wayland/wl.rs`): what their namespaces start
/// with, and the ones with something behind worth a blur.
const OURS: &str = "nosbar-";
const BLURRED: &[&str] = &["bar", "live", "dock", "notch", "popup", "dialog", "notification", "osd", "tooltip", "switcher"];

pub fn init() {
    // Its arguments are GNOME's: the rest of the look is in the same settings,
    // which are in their file before anybody is told.
    super::serve("aspecto", |_| show());
    super::serve("colores", |a| {
        config::change(|d| d.colors = a.clone());
        show()
    });
    super::serve("tema.gtk", |a| {
        let (Some(light), Some(dark)) = (a["claro"].as_str(), a["oscuro"].as_str()) else {
            return Err("tema.gtk: expected {claro, oscuro}".into());
        };
        *lock(&THEMES) = Some([light.to_owned(), dark.to_owned()]);
        gtk_theme(gnome::last("tema").as_ref())
    });
    // Whoever changed the mode of the desktop.
    gnome::subscribe("tema", |t| {
        if let Err(e) = gtk_theme(Some(t)) {
            eprintln!("nosbar: {e}");
        }
    });
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

static LAST: Mutex<Option<Look>> = Mutex::new(None);

/// Hyprland read files that are not ours: what was said is gone. Nothing to
/// say again if nothing was said.
pub fn again() {
    if lock(&LAST).take().is_some() {
        if let Err(e) = show() {
            eprintln!("nosbar: Hyprland: {e}");
        }
    }
}

/// The look of now, at once. What is the same as before is not said again:
/// a drag of a slider says it many times.
fn show() -> super::Reply {
    let mut look = config::look();
    // The game mode has them off, and knows how they were.
    look.animations &= !game::on();
    let mut last = lock(&LAST);
    if last.as_ref() != Some(&look) {
        // What the one before kept out comes back.
        let back = last.as_ref().is_some_and(Look::only_ours) && !look.only_ours();
        hyprland::apply(&(look.lua() + &if back { look.windows() } else { String::new() }))?;
        *last = Some(look);
        config::later();
    }
    Ok(Value::Null)
}

/// Our GTK themes, of the light mode and of the dark one.
static THEMES: Mutex<Option<[String; 2]>> = Mutex::new(None);

/// GTK3 has a theme for each mode: the one of now. `mode`: the topic `tema`;
/// without it, the bar's. It lives in the user's dconf, whatever a test says
/// its folders are.
fn gtk_theme(mode: Option<&Value>) -> super::Reply {
    static LAST: Mutex<String> = Mutex::new(String::new());
    let dark = mode.map_or_else(|| config::with(|d| d.colors["claro"] != true), |m| m["oscuro"] == true);
    let Some(name) = lock(&THEMES).as_ref().map(|t| t[usize::from(dark)].clone()) else { return Ok(Value::Null) };
    let mut last = lock(&LAST);
    if *last == name {
        return Ok(Value::Null);
    }
    if !guard::side_effects_allowed(&format!("gsettings set gtk-theme {name}")) {
        return Ok(json!("test"));
    }
    let out = util::command("gsettings")
        .args(["set", "org.gnome.desktop.interface", "gtk-theme", name.as_str()])
        .output()
        .map_err(|e| format!("gsettings: {e}"))?;
    if out.status.success() {
        *last = name;
        return Ok(Value::Null);
    }
    Err(format!("gsettings: {}", String::from_utf8_lossy(&out.stderr).trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look::of(&Settings::builtin(), &json!({"acento": "#ff8800", "linea": "#112233", "sombra": 0.2}))
    }

    #[test]
    fn settings_become_options() {
        let l = look();
        let text = l.options();
        assert!(text.contains("gaps_in = 4, gaps_out = 8, border_size = 2, layout = \"dwindle\""), "{text}");
        assert!(text.contains("rounding = 12") && text.contains("active_border = \"rgb(ff8800)\"") && text.contains("rgba(10142033)"), "{text}");
        let none = Look { radius: 0, gap: 0, border: 0, ..l }.options();
        assert!(none.contains("gaps_in = 0, gaps_out = 0, border_size = 0") && none.contains("rounding = 0"));
    }

    /// Without glass it says what it always said, and with it only what it takes.
    #[test]
    fn the_blur_is_for_the_glass_alone() {
        let ink = look();
        assert_eq!((ink.glass, ink.blur), (Glass::None, false));
        assert!(ink.layers().ends_with("blur = false, ignore_alpha = 0.38 })\n") && ink.options().contains("blur = { enabled = false,"));
        assert!(!ink.lua().contains("no_blur"));
        // With pictures of its own Hyprland has nothing to do.
        let own = Look { glass: Glass::Own, ..ink.clone() };
        assert!(own.layers().contains("blur = false, ignore_alpha = 0.6 ") && own.options() == ink.options() && !own.lua().contains("no_blur"));
        // The surfaces ask for it: it has to be on, and no window gets it.
        let asked = Look { glass: Glass::Blurred, ..ink.clone() };
        assert!(asked.layers().contains("blur = false, ignore_alpha = 0 ") && asked.options().contains("blur = { enabled = true,") && asked.lua().contains("no_blur = true"));
        // Who wants the windows blurred keeps them so, and the whole screen is
        // not blurred behind a surface that covers it all.
        let both = Look { blur: true, ..asked };
        assert!(!both.lua().contains("no_blur") && both.layers().contains("blur = false,"));
    }

    #[test]
    fn a_color_that_is_not_one_is_the_default() {
        let odd = Paint::read(&json!({"acento": "red\", x = \"", "linea": "#12345g", "sombra": 7}));
        assert_eq!((odd.accent.as_str(), odd.line.as_str(), odd.shadow), ("8fb4ff", "2b2d33", 1.0));
    }

    #[test]
    fn speed_and_less_motion_reach_the_animations() {
        let l = look();
        let usual = l.motion();
        assert!(usual.contains("leaf = \"workspaces\", enabled = true, speed = 2.50, bezier = \"nosbar-workspaces\", style = \"slide\""), "{usual}");
        assert!(usual.contains("leaf = \"specialWorkspace\", enabled = true, speed = 2.50, bezier = \"nosbar-workspaces\", style = \"slidevert\""));
        assert!(usual.contains("leaf = \"windows\", enabled = true, speed = 3.40, bezier = \"nosbar\""));
        let slow = Look { slower: 1.5, reduced: true, ..l }.motion();
        assert!(slow.contains("leaf = \"workspaces\", enabled = true, speed = 1.00, bezier = \"nosbar-workspaces\", style = \"fade\""), "{slow}");
        assert!(slow.contains("leaf = \"windows\", enabled = false"));
        // Nobody but nosbar moves what comes out of the bar, and the layers of
        // other programs keep their fade.
        let own = "leaf = \"fadeLayersIn\", enabled = not (l and l.namespace:sub(1, 7) == \"nosbar-\")";
        assert!(slow.contains(own) && look().motion().contains(own) && slow.contains("speed = 1.00"), "{slow}");
    }
}
