//! Pildora: Ajustes. The view of the other styles, restyled here: its
//! radii move to the style's (24 for the panel, 16 for the rows and
//! fields, 12 for the small boxes) and its Nerd Font glyphs become the
//! matching Phosphor (line) icons, so the window reads like the other
//! pildora popups. The 12a's switches, selectors and sliders come from
//! `views::settings` itself (`theme::pildora()`).

use super::super::{Msg, State};
use super::kit;
use super::tokens as t;
use crate::ui::{Element, Font, Kind, Radius, Screen, Style};

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let mut el = super::super::settings::view_on(st, screen);
    restyle(&mut el);
    el
}

/// The old radius (all four corners) mapped to the pildora token.
fn radius(r: f32) -> Option<f32> {
    match r as i32 {
        22 => Some(t::PANEL_RADIUS),
        12 | 14 | 15 => Some(kit::ROW_RADIUS),
        9 | 10 => Some(12.0),
        _ => None,
    }
}

fn round(r: &mut Radius) {
    let same = r.tl == r.tr && r.tr == r.br && r.br == r.bl && r.tl.fract() == 0.0;
    if let Some(v) = radius(r.tl).filter(|_| same) {
        *r = Radius::all(v);
    }
}

fn round_style(s: &mut Style) {
    round(&mut s.radius);
}

/// Nerd Font glyph of the Ajustes pages → Phosphor regular.
pub fn phosphor(nerd: &str) -> Option<&'static str> {
    Some(match nerd {
        // Categories (the rest have icons of our own, `ui::icons`).
        "\u{f0379}" => "\u{e32e}", // display: monitor
        "\u{f05a9}" => "\u{e4ea}", // network: wifi-high
        "\u{f00af}" => "\u{e0da}", // bluetooth
        "\u{f057e}" => "\u{e44a}", // sound: speaker-high
        "\u{f009a}" => "\u{e0ce}", // notifications: bell
        "\u{f030c}" => "\u{e2d8}", // keyboard
        "\u{f0425}" => "\u{e2de}", // power: lightning
        "\u{f0493}" => "\u{e270}", // general: gear (the bar's and the panel's)
        // Search, close, steps, checks.
        "\u{f002}" => "\u{e30c}",
        "\u{f0156}" => "\u{e4f6}",
        "\u{f0450}" => "\u{e036}", // refresh: arrow-clockwise
        "\u{f0374}" => "\u{e32a}",
        "\u{f0415}" => "\u{e3d4}",
        "\u{f012c}" => "\u{e182}",
        "\u{f327}" => "\u{e4c2}", // default avatar: user
        "\u{f0143}" => "\u{e13c}",
        "\u{f0140}" => "\u{e136}",
        "\u{f0141}" => "\u{e138}",
        "\u{f0142}" => "\u{e13a}",
        "\u{f005d}" => "\u{e08e}", // arrow-up
        "\u{f0045}" => "\u{e03e}", // arrow-down
        // Devices and sound.
        "\u{f033e}" => "\u{e2fa}",
        "\u{f00b1}" => "\u{e0dc}",
        "\u{f037d}" => "\u{e33a}",
        "\u{f011c}" => "\u{e1e0}",
        "\u{f0297}" => "\u{e26e}",
        "\u{f0322}" => "\u{e586}",
        "\u{f04c3}" => "\u{ea08}",
        "\u{f02cb}" => "\u{e2a6}",
        "\u{f036c}" => "\u{e326}",
        "\u{f036d}" => "\u{e328}",
        "\u{f075f}" => "\u{e45c}",
        "\u{f0208}" => "\u{e220}",
        "\u{f0209}" => "\u{e224}",
        "\u{f00e0}" => "\u{e472}",
        // Battery levels (10 % … 100 %, empty).
        "\u{f007a}" | "\u{f007b}" | "\u{f007c}" => "\u{e0c4}",
        "\u{f007d}" | "\u{f007e}" | "\u{f007f}" => "\u{e0c6}",
        "\u{f0080}" | "\u{f0081}" => "\u{e0c2}",
        "\u{f0082}" | "\u{f0079}" => "\u{e0c0}",
        "\u{f008e}" => "\u{e0be}",
        // Wi-Fi levels.
        "\u{f092f}" => "\u{e4f0}",
        "\u{f091f}" => "\u{e4ec}",
        "\u{f0922}" => "\u{e4ee}",
        "\u{f0925}" | "\u{f0928}" => "\u{e4ea}",
        // Folder, trash, image.
        "\u{f024b}" => "\u{e24a}",
        "\u{f0a7a}" => "\u{e4a6}",
        "\u{f02e9}" => "\u{e2ca}",
        _ => return None,
    })
}

fn restyle(el: &mut Element<Msg>) {
    round_style(&mut el.style);
    if let Some(h) = el.hover.as_mut() {
        round_style(h);
    }
    if let Some(p) = el.pressed.as_mut() {
        round_style(p);
    }
    let plain = matches!(el.style.font, None | Some(Font::Sans));
    match &mut el.kind {
        Kind::Text { text, .. } if plain => {
            if let Some(g) = phosphor(text) {
                *text = g.to_owned();
                el.style.font = Some(Font::Icons);
            }
        }
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter_mut().for_each(restyle),
        Kind::CenterBox { start, center, end, .. } => {
            for c in [start, center, end].into_iter().flatten() {
                restyle(c);
            }
        }
        Kind::Ring { child: Some(c), .. } => restyle(c),
        Kind::Scroll { child, .. } => restyle(child),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(el: &Element<Msg>, out: &mut Vec<(String, Option<Font>)>) {
        match &el.kind {
            Kind::Text { text, .. } => out.push((text.clone(), el.style.font)),
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| glyphs(c, out)),
            Kind::CenterBox { start, center, end, .. } => {
                for c in [start, center, end].into_iter().flatten() {
                    glyphs(c, out);
                }
            }
            Kind::Ring { child: Some(c), .. } => glyphs(c, out),
            Kind::Scroll { child, .. } => glyphs(child, out),
            _ => {}
        }
    }

    /// Every page in pildora: no Nerd Font glyph left (the Material Design
    /// range U+F0000.. and the old U+F000..U+F8FF), and each Phosphor one
    /// in the icon font.
    #[test]
    fn every_page_draws_phosphor_icons() {
        let mut app = super::super::super::ShellApp::new();
        app.st.screen = Screen { width: 1600, height: 1000 };
        // The tree the other styles build (no global style change: tests
        // run in parallel); `view` maps it the same way.
        for (i, _) in super::super::super::settings::SECTIONS.iter().enumerate() {
            app.st.ui.insert(super::super::super::settings::SECTION_KEY, i as i64);
            let mut el = super::super::super::settings::view_on(&app.st, app.st.screen);
            restyle(&mut el);
            let mut found = Vec::new();
            glyphs(&el, &mut found);
            for (text, font) in found {
                for c in text.chars() {
                    let nerd = ('\u{f0000}'..='\u{fffff}').contains(&c) || ('\u{f000}'..='\u{f8ff}').contains(&c);
                    assert!(!nerd, "page {i}: nerd glyph {:x} left", c as u32);
                    if ('\u{e000}'..='\u{edff}').contains(&c) {
                        assert_eq!(font, Some(Font::Icons), "page {i}: {:x}", c as u32);
                    }
                }
            }
        }
    }
}
