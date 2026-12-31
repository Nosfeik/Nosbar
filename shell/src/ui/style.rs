//! Effective style of an element: hover/pressed merging and inherited text
//! properties.

use std::borrow::Cow;

use super::element::{Color, Edges, Element, Font, FontWeight, Radius, Shadow, Style};
use super::state::ViewState;

/// Text properties inherited from ancestors (CSS inheritance).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inherit {
    pub color: Color,
    pub font: Font,
    pub size: f32,
    pub weight: FontWeight,
    pub shadow: Option<Shadow>,
}

impl Default for Inherit {
    /// Aylur's `* { font-size: 14px; font-family: 'Ubuntu Nerd Font' }`, fg #eee.
    fn default() -> Self {
        Self {
            color: crate::theme::fg(),
            font: Font::Sans,
            size: 14.0,
            weight: FontWeight::Normal,
            shadow: None,
        }
    }
}

impl Inherit {
    pub fn child(&self, s: &Style) -> Inherit {
        Inherit {
            // Inverse theme controls intentionally use the background as text,
            // on their own fill or on one drawn apart (a selection that
            // slides under the names). Apply contrast correction only at an
            // explicit color declaration; descendants must preserve the
            // resolved color of their parent.
            color: s.color.map_or(self.color, |color| {
                if s.raw_color || color == crate::theme::bg() {
                    color
                } else {
                    crate::theme::readable_text(color)
                }
            }),
            font: s.font.unwrap_or(self.font),
            size: s.font_size.unwrap_or(self.size),
            weight: s.font_weight.unwrap_or(self.weight),
            shadow: s.text_shadow.or(self.shadow),
        }
    }
}

fn is_default_edges(e: &Edges) -> bool {
    *e == Edges::ZERO
}

fn is_default_radius(r: &Radius) -> bool {
    *r == Radius::default()
}

/// Merge `top` over `base`: only fields that are Some / non-default in `top`
/// override. `opacity` overrides when it is not 1.0 (nor 0.0, the value of
/// `Style::default()`), `shadows` when non-empty.
pub fn merge(base: &Style, top: &Style) -> Style {
    let mut s = base.clone();
    if top.background.is_some() {
        (s.background, s.made, s.rim) = (top.background, top.made, top.rim);
    }
    if top.border_width != 0.0 {
        s.border_width = top.border_width;
    }
    if top.border_sides.is_some() {
        s.border_sides = top.border_sides;
    }
    if top.border_color.is_some() {
        s.border_color = top.border_color;
    }
    if !is_default_radius(&top.radius) {
        s.radius = top.radius;
    }
    if top.joint != 0.0 {
        s.joint = top.joint;
    }
    if top.hug.is_some() {
        s.hug = top.hug;
    }
    if top.past != (0.0, 0.0) {
        s.past = top.past;
    }
    if !top.shadows.is_empty() {
        s.shadows = top.shadows.clone();
    }
    if !is_default_edges(&top.padding) {
        s.padding = top.padding;
    }
    if !is_default_edges(&top.margin) {
        s.margin = top.margin;
    }
    macro_rules! opt {
        ($($f:ident),*) => { $( if top.$f.is_some() { s.$f = top.$f; } )* };
    }
    opt!(
        min_width,
        min_height,
        width,
        height,
        max_width,
        max_height,
        color,
        font,
        font_size,
        font_weight,
        text_shadow,
        image_position,
        meter
    );
    if top.color.is_some() {
        s.raw_color = top.raw_color;
    }
    if top.opacity != 1.0 && top.opacity != 0.0 {
        s.opacity = top.opacity;
    }
    s
}

/// Style of `el` given its interaction state.
pub fn effective<M>(el: &Element<M>, hovered: bool, pressed: bool) -> Cow<'_, Style> {
    let h = if hovered { el.hover.as_deref() } else { None };
    let p = if pressed { el.pressed.as_deref() } else { None };
    match (h, p) {
        (None, None) => Cow::Borrowed(&el.style),
        (Some(h), None) => Cow::Owned(merge(&el.style, h)),
        (None, Some(p)) => Cow::Owned(merge(&el.style, p)),
        (Some(h), Some(p)) => Cow::Owned(merge(&merge(&el.style, h), p)),
    }
}

/// `effective` of the one at `path`, with what it takes from the one around it
/// that is under the pointer (`Element::lifts`).
pub fn seen<'e, M>(el: &'e Element<M>, vs: &ViewState, path: &[u32]) -> Cow<'e, Style> {
    let lit = lit(el, vs, path);
    if lit.is_none() && el.hover.is_none() && el.pressed.is_none() {
        return Cow::Borrowed(&el.style);
    }
    let (hovered, pressed) = (vs.is_hovered(path), vs.is_pressed(path));
    let Some(fill) = lit else { return effective(el, hovered, pressed) };
    // Its own come over it.
    let own = |s: &Option<Box<Style>>, on: bool| s.as_ref().filter(|_| on).and_then(|s| s.background);
    let mut st = effective(el, hovered, pressed).into_owned();
    if own(&el.pressed, pressed).or(own(&el.hover, hovered)).is_none() {
        st.background = Some(fill);
    }
    Cow::Owned(st)
}
/// The background it has because of the one around it.
pub fn lit<M>(el: &Element<M>, vs: &ViewState, path: &[u32]) -> Option<Color> {
    let (out, fill) = el.lifted?;
    let around = path.len().checked_sub(out as usize)?;
    vs.is_hovered(&path[..around]).then_some(fill)
}

/// GTK CSS integer sizes: preserve nonzero subpixel requests as one pixel.
pub fn css_pixel(v: f32) -> f32 {
    if v < 1.0 {
        v.ceil()
    } else {
        v.floor()
    }
}

pub fn css_edges(e: Edges) -> Edges {
    Edges::trbl(
        css_pixel(e.top),
        css_pixel(e.right),
        css_pixel(e.bottom),
        css_pixel(e.left),
    )
}

/// Margin, padding and least size as laid out.
pub fn css_box(s: &Style) -> (Edges, Edges, Option<f32>, Option<f32>) {
    (css_edges(s.margin), css_edges(s.padding), s.min_width.map(css_pixel), s.min_height.map(css_pixel))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The buttons of a row go up with it, each under what it does by itself,
    /// and what is painted again is only what changed.
    #[test]
    fn what_is_in_the_one_under_the_pointer_lifts() {
        let c = Color::hex;
        let fill = |v| Style { background: Some(c(v)), ..Style::new() };
        let button = || crate::ui::row::<()>(vec![]).with(|s| s.background = Some(c(0x222222))).hover(fill(0x444444));
        let row = crate::ui::row(vec![crate::ui::row(vec![button()]), button(), crate::ui::row(vec![])]).hover(fill(0x111111)).lifts(c(0x222222), c(0x333333));
        let el = crate::ui::column(vec![row, crate::ui::row(vec![button()])]);
        let at = |hover: Option<&[u32]>, path: &[u32]| {
            let vs = ViewState { hover: hover.map(<[u32]>::to_vec), ..ViewState::default() };
            let e = crate::ui::element_at(&el, path).unwrap();
            (seen(e, &vs, path).background, crate::ui::hash::local_hash(e, &vs, path))
        };
        let (inside, beside, other): (&[u32], &[u32], &[u32]) = (&[0, 0, 0], &[0, 1], &[1, 0]);
        let rest = [inside, beside, other].map(|p| at(None, p));
        assert!(rest.iter().all(|r| r.0 == Some(c(0x222222))));
        // On the row; on one of its buttons, which has its own; and out of it.
        for (hover, want) in [(&[0, 2][..], [0x333333, 0x333333, 0x222222]), (&[0, 1], [0x333333, 0x444444, 0x222222]), (&[1], [0x222222; 3])] {
            for (i, path) in [inside, beside, other].into_iter().enumerate() {
                let (now, hash) = at(Some(hover), path);
                assert_eq!(now, Some(c(want[i])), "{hover:?} {path:?}");
                assert_eq!(hash != rest[i].1, want[i] != 0x222222, "{hover:?} {path:?}");
            }
        }
    }

    #[test]
    fn an_ink_on_its_way_is_not_corrected() {
        crate::theme::scoped(Some((crate::theme::Theme::Light, crate::theme::ColorStyle::Aylur)));
        // Almost the pale ink of an accent.
        let pale = Color::hex(0xe8e8e8);
        let of = |raw| Inherit::default().child(&Style { color: Some(pale), raw_color: raw, ..Style::new() }).color;
        let (fixed, raw) = (of(false), of(true));
        crate::theme::scoped(None);
        assert_eq!(raw, pale);
        assert_ne!(fixed, pale, "the correction is for the rest");
    }
}
