//! Sizes of the 12a design, on its 4/8 px
//! grid, and its colors (`theme::pl`, dark and light).

pub use crate::theme::pl::*;

/// Distance between the screen edge and the bar, and between the bar and
/// a popup.
pub const GAP: f32 = 12.0;
/// The bar: a 56 px capsule (radius 28).
pub const BAR: f32 = 56.0;
pub const BAR_RADIUS: f32 = 28.0;
/// Space at the start and the end of the bar's main axis.
pub const BAR_PAD_START: f32 = 8.0;
pub const BAR_PAD_END: f32 = 16.0;
/// Round buttons of the bar (avatar, mini cover) and the workspaces.
pub const BAR_BUTTON: f32 = 40.0;
pub const BAR_IMAGE: f32 = 30.0;

/// Icon size everywhere but the small ones (16) and the bolts (12).
pub const ICON: f32 = 20.0;
pub const ICON_SMALL: f32 = 16.0;

/// Popups: quick settings and music are 384 wide, the toast 400.
pub const PANEL_WIDTH: f32 = 384.0;
pub const TOAST_WIDTH: f32 = 400.0;
pub const PANEL_RADIUS: f32 = 24.0;
pub const PANEL_PAD: f32 = 24.0;

/// "Open" mark on the bar's edge: 3x16, 2 px from it.
pub const MARK_LONG: f32 = 16.0;
pub const MARK_SHORT: f32 = 3.0;
pub const MARK_INSET: f32 = 2.0;

/// Slider: 6 px track, 24x20 thumb with a 2 px accent outline.
pub const TRACK: f32 = 6.0;
pub const THUMB_W: f32 = 24.0;
pub const THUMB_H: f32 = 20.0;
pub const THUMB_LINE: f32 = 2.0;

/// Text sizes.
pub const TITLE: f32 = 17.0;
pub const BODY_L: f32 = 15.0;
pub const BODY: f32 = 13.0;
pub const SMALL: f32 = 12.0;
pub const TINY: f32 = 11.0;
pub const CLOCK: f32 = 16.0;

/// Space the bar keeps from the windows: edge gap plus the capsule, minus
/// the part of i3's gap the capsule's margin already covers.
pub const RESERVED: f32 = GAP + BAR - 4.0;
/// Thickness of the dock window: the capsule with a gap on both sides
/// (room for most of its shadow).
pub const DOCK: f32 = GAP + BAR + GAP;

/// Ajustes → Barra → Separación: space between the capsule and the
/// screen edge (12, the 12a's `GAP`, by default). Beside the notch it is in
/// screen px, like the pills' own: the bar's size doesn't change it.
pub fn edge_gap() -> f32 {
    let gap = crate::settings::with(crate::settings::Settings::bar_gap);
    if crate::views::notch::on() { gap / crate::views::bar_factor() } else { gap }
}

/// Space at the ends of the capsule and on the windows' side (its shadow).
pub fn ends() -> (f32, f32) {
    if crate::views::notch::on() {
        let f = crate::views::bar_factor();
        (crate::views::EDGE / f, crate::views::DOCK_SHADOW / f)
    } else {
        (GAP, GAP)
    }
}

/// `RESERVED` with the edge gap of Ajustes.
pub fn reserved() -> f32 {
    RESERVED - GAP + edge_gap()
}

/// `DOCK` with the edge gap of Ajustes.
pub fn dock() -> f32 {
    DOCK - GAP + edge_gap()
}
