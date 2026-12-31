//! The sky in color: small drawings of our own, so the bar doesn't need
//! the emoji font (loading the system's fonts for one sun is too much).

use super::super::Msg;
use crate::ui::{self, Align, Element};

const SUN: &str = r##"<g stroke="#f7a325" stroke-width="2.4" stroke-linecap="round"><path d="M12 2.2v1.6M12 20.2v1.6M2.2 12h1.6M20.2 12h1.6M5.1 5.1l1.1 1.1M17.8 17.8l1.1 1.1M5.1 18.9l1.1-1.1M17.8 6.2l1.1-1.1"/></g><circle cx="12" cy="12" r="5.6" fill="#ffc83d"/>"##;
const MOON: &str = r##"<path fill="#ffd76e" d="M10 3a9.2 9.2 0 1 0 11 11.4A7.6 7.6 0 0 1 10 3z"/>"##;
/// The sun and the moon behind a cloud.
const SUN_BACK: &str = r##"<g stroke="#f7a325" stroke-width="2" stroke-linecap="round"><path d="M9 2v1.2M2 9h1.2M4 4l.9.9M14 4l-.9.9"/></g><circle cx="9" cy="9" r="4.4" fill="#ffc83d"/>"##;
const MOON_BACK: &str = r##"<path fill="#ffd76e" d="M8.2 2.4a6.4 6.4 0 1 0 7.8 7.8A5.4 5.4 0 0 1 8.2 2.4z"/>"##;
const CLOUD: &str = r##"<path fill="#a9b9d6" d="M7.4 20.5a4.7 4.7 0 0 1-.5-9.4 6 6 0 0 1 11.4 1.1 4.2 4.2 0 0 1-.6 8.3z"/>"##;
/// The cloud higher, with room for what falls.
const CLOUD_UP: &str = r##"<path fill="#a9b9d6" d="M7.4 15.5a4.7 4.7 0 0 1-.5-9.4 6 6 0 0 1 11.4 1.1 4.2 4.2 0 0 1-.6 8.3z"/>"##;
const RAIN: &str = r##"<path stroke="#4aa3ff" stroke-width="2" stroke-linecap="round" d="M8.4 18.4l-1 3M12.6 18.4l-1 3M16.8 18.4l-1 3"/>"##;
const SNOW: &str = r##"<g fill="#7cc7f5"><circle cx="8" cy="18.6" r="1.3"/><circle cx="12.4" cy="21.2" r="1.3"/><circle cx="16.6" cy="18.6" r="1.3"/></g>"##;
const BOLT: &str = r##"<path fill="#ffc83d" d="M13.4 12.6l-5 6.2h3l-1.4 4.4 5.6-6.6h-3.2z"/>"##;
const FOG: &str = r##"<path stroke="#a9b9d6" stroke-width="2" stroke-linecap="round" d="M5 18.6h14M7.6 22h8.8"/>"##;

/// Parts of the drawing for a WMO weather code, back to front.
fn parts(code: i64, day: bool) -> &'static [&'static str] {
    match code {
        0 | 1 => if day { &[SUN] } else { &[MOON] },
        2 => if day { &[SUN_BACK, CLOUD] } else { &[MOON_BACK, CLOUD] },
        45 | 48 => &[CLOUD_UP, FOG],
        51..=67 | 80..=82 => &[CLOUD_UP, RAIN],
        71..=77 | 85 | 86 => &[CLOUD_UP, SNOW],
        95..=99 => &[CLOUD_UP, BOLT],
        _ => &[CLOUD],
    }
}

/// The weather as a picture `size` px wide.
pub fn icon(code: i64, day: bool, size: f32) -> Element<Msg> {
    let parts = parts(code, day);
    // On white the moon and the clouds need more body.
    let light = crate::theme::is_light();
    let gen = 0x5c1_0000_0000 | parts.iter().fold(1 + u64::from(light), |h, p| h * 31 + p.len() as u64);
    ui::canvas(gen, move |w, h| {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">{}</svg>"#, parts.concat());
        let svg = if light { svg.replace("#ffd76e", "#eba70c").replace("#a9b9d6", "#8197c0") } else { svg };
        let tree = resvg::usvg::Tree::from_str(&svg, &Default::default()).ok()?;
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let k = w.min(h) as f32 / tree.size().width();
        resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
        Some(pm)
    })
    .expand(false)
    .halign(Align::Center)
    .valign(Align::Center)
    .with(|s| {
        s.width = Some(size);
        s.height = Some(size);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sky_is_a_picture_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for (code, day) in [(0, true), (0, false), (2, true), (2, false), (3, true), (45, true), (61, true), (73, true), (95, true)] {
            let ui::Kind::Canvas { gen, draw } = icon(code, day, 20.0).kind else { panic!() };
            assert!(seen.insert(gen), "{code} {day}");
            assert!(draw(40, 40).unwrap().pixels().iter().any(|p| p.alpha() == 255), "{code} {day}");
        }
    }
}
