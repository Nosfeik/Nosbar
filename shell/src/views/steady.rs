//! Room for text that changes on its own (the clock, the battery
//! percentage): the width of its widest form, so what sits beside it does
//! not move when a digit changes. Lexend's digits are proportional (a "1"
//! is narrower than a "4") and it has no tabular figures to turn on.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::ui::{self, Align, Font, FontWeight};

type Key = (String, u32, u8, u8, bool, u32);

thread_local! {
    /// Logical widths by text, size, weight, font, style (the same `Font` is
    /// another face under pildora) and scale. Bounded: only digit-free
    /// templates and the ten digits get here.
    static WIDTHS: RefCell<HashMap<Key, f32>> = RefCell::new(HashMap::new());
}

fn measure(text: &str, size: f32, weight: FontWeight, font: Font) -> f32 {
    let key = (text.to_owned(), size.to_bits(), weight as u8, font as u8, crate::theme::pildora(), ui::scale::global().factor().to_bits());
    if let Some(w) = WIDTHS.with(|c| c.borrow().get(&key).copied()) {
        return w;
    }
    let probe = ui::row::<()>(vec![ui::text(text)
        .with(|s| {
            s.font = Some(font);
            s.font_size = Some(size);
            s.font_weight = Some(weight);
        })
        .key("steady")
        .halign(Align::Start)
        .valign(Align::Start)]);
    let w = ui::locate(&probe, 4000.0, 400.0, "steady").map_or(0.0, |r| r.2);
    WIDTHS.with(|c| c.borrow_mut().insert(key, w));
    w
}

/// The font's widest digit at that size and weight.
fn widest_digit(size: f32, weight: FontWeight, font: Font) -> char {
    let mut best = ('0', 0.0);
    for d in '0'..='9' {
        let w = measure(&d.to_string(), size, weight, font);
        if w > best.1 {
            best = (d, w);
        }
    }
    best.0
}

/// Logical width of the widest text of `text`'s shape: every digit turned
/// into the widest one, plus a pixel for hinting at other scales.
pub fn width(text: &str, size: f32, weight: FontWeight, font: Font) -> f32 {
    let widest = widest_digit(size, weight, font);
    let shape: String = text.chars().map(|c| if c.is_ascii_digit() { widest } else { c }).collect();
    measure(&shape, size, weight, font).ceil() + 1.0
}

/// The widest of several texts (a. m. and p. m.).
pub fn widest(texts: &[&str], size: f32, weight: FontWeight, font: Font) -> f32 {
    texts.iter().map(|t| width(t, size, weight, font)).fold(0.0, f32::max)
}

/// `text` with tabular figures made by hand: every digit centered in a
/// cell as wide as the widest one, the rest as it is. A minute ticking
/// changes one glyph in its cell and moves nothing else, not even the
/// other digits.
pub fn tabular<M>(text: &str, size: f32, weight: FontWeight, font: Font) -> ui::Element<M> {
    let d = widest_digit(size, weight, font);
    let cell = measure(&d.to_string(), size, weight, font).ceil();
    // Each digit in its cell; what is between digits as one run (kerned).
    let mut runs: Vec<(String, bool)> = Vec::new();
    for c in text.chars() {
        match runs.last_mut() {
            Some((run, false)) if !c.is_ascii_digit() => run.push(c),
            _ => runs.push((c.to_string(), c.is_ascii_digit())),
        }
    }
    let glyphs = runs
        .into_iter()
        .map(|(run, digit)| {
            ui::text(run).with(|s| {
                s.font = Some(font);
                s.font_size = Some(size);
                s.font_weight = Some(weight);
                if digit {
                    s.min_width = Some(cell);
                }
            })
        })
        .collect();
    ui::row(glyphs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, ColorStyle, Theme};

    #[test]
    fn any_time_fits_the_room_of_the_widest_one() {
        for style in [ColorStyle::Aylur, ColorStyle::Pildora] {
            theme::scoped(Some((Theme::Dark, style)));
            let room = width("08:49", 16.0, FontWeight::Medium, Font::Sans);
            for t in ["01:11", "12:59", "04:44", "10:00"] {
                let w = measure(t, 16.0, FontWeight::Medium, Font::Sans);
                assert!(w <= room, "{t}: {w} > {room} ({style:?})");
            }
        }
        theme::scoped(None);
    }

    #[test]
    fn tabular_digits_keep_every_glyph_in_place() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let at = |t: &str| {
            let row = ui::row::<()>(vec![tabular(t, 16.0, FontWeight::Medium, Font::Sans).key("t").halign(Align::Start)]);
            ui::locate(&row, 400.0, 100.0, "t").map(|r| r.2).unwrap_or(0.0)
        };
        let w = at("01:37");
        for t in ["01:38", "11:11", "08:49", "12:00"] {
            assert_eq!(at(t), w, "{t}");
        }
        theme::scoped(None);
    }
}
