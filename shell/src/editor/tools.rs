//! Gradia's drawing tools, their shortcuts, palettes and options.

use serde::{Deserialize, Serialize};

use super::frame::{Rgba, TRANSPARENT};
use crate::settings::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    #[default]
    Select,
    Pen,
    Text,
    Line,
    Arrow,
    Rect,
    Oval,
    Highlighter,
    Censor,
    Number,
}

/// Gradia's order (also the number keys 0..9).
pub const ALL: [Tool; 10] = [
    Tool::Select,
    Tool::Pen,
    Tool::Text,
    Tool::Line,
    Tool::Arrow,
    Tool::Rect,
    Tool::Oval,
    Tool::Highlighter,
    Tool::Censor,
    Tool::Number,
];

// Keysyms (first level of the key).
const XK_GRAVE: u32 = 0x60;
const XK_KP_HOME: u32 = 0xff95;
const XK_KP_INSERT: u32 = 0xff9e;

impl Tool {
    /// Phosphor-Bold glyph.
    pub fn icon(self) -> &'static str {
        match self {
            Tool::Select => "\u{e1dc}",
            Tool::Pen => "\u{e3b4}",
            Tool::Text => "\u{e48a}",
            Tool::Line => "\u{e6d2}",
            Tool::Arrow => "\u{e092}",
            Tool::Rect => "\u{e45e}",
            Tool::Oval => "\u{e18a}",
            Tool::Highlighter => "\u{ec76}",
            Tool::Censor => "\u{e8c4}",
            Tool::Number => "\u{e36a}",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => tr("Seleccionar", "Select"),
            Tool::Pen => tr("Lápiz", "Pen"),
            Tool::Text => tr("Texto", "Text"),
            Tool::Line => tr("Línea", "Line"),
            Tool::Arrow => tr("Flecha", "Arrow"),
            Tool::Rect => tr("Rectángulo", "Rectangle"),
            Tool::Oval => tr("Óvalo", "Oval"),
            Tool::Highlighter => tr("Resaltador", "Highlighter"),
            Tool::Censor => tr("Censurar", "Censor"),
            Tool::Number => tr("Números", "Numbers"),
        }
    }

    /// Gradia's shortcut letter, shown in the tooltip.
    pub fn letter(self) -> &'static str {
        match self {
            Tool::Select => "S",
            Tool::Pen => "P",
            Tool::Text => "T",
            Tool::Line => "L",
            Tool::Arrow => "A",
            Tool::Rect => "R",
            Tool::Oval => "O",
            Tool::Highlighter => "H",
            Tool::Censor => "C",
            Tool::Number => "N",
        }
    }

    /// The tool of a key without modifiers: 0..9 (also on the keypad) or
    /// Gradia's letters.
    pub fn from_key(sym: u32) -> Option<Tool> {
        let by_index = |i: u32| ALL.get(i as usize).copied();
        match sym {
            0x30..=0x39 => by_index(sym - 0x30),
            // KP_0..KP_9.
            0xffb0..=0xffb9 => by_index(sym - 0xffb0),
            // Shortcuts get a key's first level, which on the keypad is Home..Insert.
            XK_KP_HOME..=XK_KP_INSERT => by_index([7, 4, 8, 6, 2, 9, 3, 1, 5, 0][(sym - XK_KP_HOME) as usize]),
            XK_GRAVE | 0x73 => Some(Tool::Select),
            0x64 | 0x70 => Some(Tool::Pen),
            0x74 => Some(Tool::Text),
            0x6c => Some(Tool::Line),
            0x61 => Some(Tool::Arrow),
            0x72 => Some(Tool::Rect),
            0x6f => Some(Tool::Oval),
            0x68 => Some(Tool::Highlighter),
            0x63 => Some(Tool::Censor),
            0x6e => Some(Tool::Number),
            _ => None,
        }
    }

    /// Smallest and biggest size, and the step between sizes: the stroke's
    /// width, the text's points or the censor's blocks.
    pub fn sizes(self) -> Option<(f32, f32, f32)> {
        match self {
            Tool::Select => None,
            Tool::Text => Some((8.0, 72.0, 2.0)),
            Tool::Censor => Some((8.0, 40.0, 4.0)),
            // Gradia's: odd sizes.
            _ => Some((3.0, 25.0, 2.0)),
        }
    }

    pub fn snap(self, v: f32) -> f32 {
        match self.sizes() {
            Some((lo, hi, step)) => (((v - lo) / step).round() * step + lo).clamp(lo, hi),
            None => v,
        }
    }

    pub fn has_color(self) -> bool {
        !matches!(self, Tool::Select | Tool::Censor)
    }
}

const fn rgb(r: f32, g: f32, b: f32) -> Rgba {
    [(r * 255.0 + 0.5) as u8, (g * 255.0 + 0.5) as u8, (b * 255.0 + 0.5) as u8, 255]
}
const fn with_alpha(c: Rgba, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

pub const RED: Rgba = rgb(0.88, 0.11, 0.14);
pub const GREEN: Rgba = rgb(0.18, 0.76, 0.49);
pub const BLUE: Rgba = rgb(0.21, 0.52, 0.89);
pub const YELLOW: Rgba = rgb(0.96, 0.83, 0.18);
pub const BLACK: Rgba = [0, 0, 0, 255];
pub const WHITE: Rgba = [255, 255, 255, 255];

pub const PRIMARY: [Rgba; 6] = [RED, GREEN, BLUE, YELLOW, BLACK, WHITE];
pub const SECONDARY: [Rgba; 7] = [RED, GREEN, BLUE, YELLOW, BLACK, WHITE, TRANSPARENT];
pub const TEXT: [Rgba; 6] = [rgb(0.65, 0.11, 0.18), rgb(0.15, 0.64, 0.41), rgb(0.1, 0.37, 0.71), rgb(0.9, 0.65, 0.04), BLACK, WHITE];
pub const TEXT_BG: [Rgba; 7] = [
    rgb(0.96, 0.38, 0.32),
    rgb(0.56, 0.94, 0.64),
    rgb(0.6, 0.76, 0.95),
    rgb(0.98, 0.94, 0.42),
    WHITE,
    BLACK,
    TRANSPARENT,
];
pub const HIGHLIGHT: [Rgba; 6] = [
    with_alpha(RED, 102),
    with_alpha(GREEN, 102),
    with_alpha(BLUE, 102),
    with_alpha(YELLOW, 102),
    with_alpha(rgb(0.51, 0.24, 0.61), 102),
    with_alpha(WHITE, 102),
];

/// Color names for tooltips, by palette position.
pub fn color_name(c: Rgba) -> &'static str {
    if c[3] == 0 {
        return tr("Transparente", "Transparent");
    }
    let opaque = [c[0], c[1], c[2], 255];
    let find = |list: &[Rgba]| list.iter().position(|x| [x[0], x[1], x[2], 255] == opaque);
    let names = [
        tr("Rojo", "Red"),
        tr("Verde", "Green"),
        tr("Azul", "Blue"),
        tr("Amarillo", "Yellow"),
        tr("Negro", "Black"),
        tr("Blanco", "White"),
    ];
    if let Some(i) = find(&PRIMARY).or_else(|| find(&TEXT)) {
        return names[i];
    }
    if let Some(i) = find(&TEXT_BG[..4]) {
        return names[i];
    }
    if opaque == with_alpha(HIGHLIGHT[4], 255) {
        return tr("Morado", "Purple");
    }
    ""
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FontKind {
    #[default]
    Sans,
    Serif,
    Mono,
    /// The bar's font.
    Bar,
}

impl FontKind {
    pub const ALL: [FontKind; 4] = [FontKind::Sans, FontKind::Serif, FontKind::Mono, FontKind::Bar];
    pub fn label(self) -> &'static str {
        match self {
            FontKind::Sans => "Sans",
            FontKind::Serif => "Serif",
            FontKind::Mono => "Mono",
            FontKind::Bar => "Ubuntu",
        }
    }
}

/// Options of one tool.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opts {
    /// Stroke, text or number color.
    pub color: Rgba,
    /// Rectangle/oval/number fill, text background.
    pub fill: Rgba,
    /// Text outline, number border.
    pub outline: Rgba,
    /// In `Tool::sizes`.
    pub size: f32,
    pub font: FontKind,
    /// The censor blurs instead of making blocks.
    pub soft: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Self { color: RED, fill: TRANSPARENT, outline: TRANSPARENT, size: 7.0, font: FontKind::Sans, soft: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolOpts {
    pub tool: Tool,
    pub pen: Opts,
    pub text: Opts,
    pub line: Opts,
    pub arrow: Opts,
    pub rect: Opts,
    pub oval: Opts,
    pub highlighter: Opts,
    pub number: Opts,
    pub censor: Opts,
    #[serde(skip)]
    none: Opts,
}

impl Default for ToolOpts {
    fn default() -> Self {
        let o = Opts::default();
        Self {
            tool: Tool::Arrow,
            pen: o,
            text: Opts { color: TEXT[0], fill: TRANSPARENT, outline: TRANSPARENT, size: 22.0, ..o },
            line: o,
            arrow: o,
            rect: o,
            oval: o,
            highlighter: Opts { color: HIGHLIGHT[3], size: 14.0, ..o },
            number: Opts { color: WHITE, fill: RED, outline: TRANSPARENT, size: 11.0, ..o },
            censor: Opts { size: 12.0, ..o },
            none: o,
        }
    }
}

impl ToolOpts {
    pub fn get(&self, t: Tool) -> Opts {
        match t {
            Tool::Pen => self.pen,
            Tool::Text => self.text,
            Tool::Line => self.line,
            Tool::Arrow => self.arrow,
            Tool::Rect => self.rect,
            Tool::Oval => self.oval,
            Tool::Highlighter => self.highlighter,
            Tool::Number => self.number,
            Tool::Censor => self.censor,
            Tool::Select => self.none,
        }
    }

    pub fn get_mut(&mut self, t: Tool) -> &mut Opts {
        match t {
            Tool::Pen => &mut self.pen,
            Tool::Text => &mut self.text,
            Tool::Line => &mut self.line,
            Tool::Arrow => &mut self.arrow,
            Tool::Rect => &mut self.rect,
            Tool::Oval => &mut self.oval,
            Tool::Highlighter => &mut self.highlighter,
            Tool::Number => &mut self.number,
            Tool::Censor => &mut self.censor,
            Tool::Select => &mut self.none,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_pick_gradias_tools() {
        assert_eq!(Tool::from_key(0x30), Some(Tool::Select));
        assert_eq!(Tool::from_key(0x39), Some(Tool::Number));
        assert_eq!(Tool::from_key(0xffb4), Some(Tool::Arrow));
        // KP_Home, KP_Left, KP_End and KP_Insert: 7, 4, 1 and 0.
        assert_eq!(Tool::from_key(0xff95), Some(Tool::Highlighter));
        assert_eq!(Tool::from_key(0xff96), Some(Tool::Arrow));
        assert_eq!(Tool::from_key(0xff9c), Some(Tool::Pen));
        assert_eq!(Tool::from_key(0xff9e), Some(Tool::Select));
        assert_eq!(Tool::from_key(0x70), Some(Tool::Pen));
        assert_eq!(Tool::from_key(0x64), Some(Tool::Pen));
        assert_eq!(Tool::from_key(0x68), Some(Tool::Highlighter));
        assert_eq!(Tool::from_key(0x7a), None);
        for (i, t) in ALL.iter().enumerate() {
            assert_eq!(Tool::from_key(0x30 + i as u32), Some(*t));
        }
    }

    #[test]
    fn sizes_snap_like_gradia() {
        assert_eq!(Tool::Pen.snap(14.0), 15.0);
        assert_eq!(Tool::Arrow.snap(0.0), 3.0);
        assert_eq!(Tool::Number.snap(99.0), 25.0);
        assert_eq!(Tool::Text.snap(21.0), 22.0);
        assert_eq!(Tool::Censor.snap(1.0), 8.0);
    }

    #[test]
    fn options_round_trip() {
        let mut o = ToolOpts::default();
        o.get_mut(Tool::Pen).size = 9.0;
        o.tool = Tool::Pen;
        let back: ToolOpts = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(back, o);
        assert_eq!(color_name(RED), crate::settings::tr("Rojo", "Red"));
    }
}
