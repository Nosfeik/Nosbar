//! Layout tests: sizes and positions of nested boxes, centerbox,
//! homogeneous, expand, hidden children, margins/padding, scroll, hit-test.

use super::element::*;
use super::layout::{hit_test, Ctx, LNode, Layouter, RectF};
use super::state::ViewState;

type E = Element<()>;

fn lay(el: &E, w: f32, h: f32) -> LNode {
    let mut cx = Ctx::default();
    let vs = ViewState::default();
    Layouter::new(&mut cx, &vs).layout(el, w, h)
}

/// Fixed-size leaf.
fn block(w: f32, h: f32) -> E {
    Element::new(Kind::Spacer).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
    })
}

fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::new(x, y, w, h)
}

/// What the pointer tells as it goes from one place to another: the ones that are around both are
/// told nothing.
#[test]
fn the_pointer_tells_what_it_leaves_and_what_it_gets_to() {
    use super::layout::pointed;
    let one = |i: usize| super::row(vec![]).on_hover(move |on| (i, on));
    let tree = super::column(vec![super::row(vec![one(1), one(2)]).on_hover(|on| (0, on)), one(3)]);
    assert_eq!(pointed(&tree, Some(&[0, 0]), Some(&[0, 1])), [(1, false), (2, true)]);
    assert_eq!(pointed(&tree, None, Some(&[0, 1])), [(0, true), (2, true)]);
    assert_eq!(pointed(&tree, Some(&[0, 1]), Some(&[1])), [(0, false), (2, false), (3, true)]);
    assert_eq!(pointed(&tree, Some(&[1]), None), [(3, false)]);
    // The one before was a place of another tree.
    assert_eq!(pointed(&tree, Some(&[0, 7, 2]), Some(&[0, 0])), [(1, true)]);
}

#[test]
fn row_packs_children_at_start() {
    let el = row(vec![block(10.0, 5.0), block(20.0, 8.0)]).spacing(4.0);
    let n = lay(&el, 100.0, 30.0);
    assert_eq!(n.rect, r(0.0, 0.0, 100.0, 30.0));
    // valign Fill (default) stretches on the cross axis, like GTK: a fixed
    // size is a request, not a cap.
    assert_eq!(n.children[0].rect, r(0.0, 0.0, 10.0, 30.0));
    assert_eq!(n.children[1].rect, r(14.0, 0.0, 20.0, 30.0));
    let el = row(vec![block(10.0, 5.0).valign(Align::Start), block(20.0, 8.0).valign(Align::End)]);
    let n = lay(&el, 100.0, 30.0);
    assert_eq!(n.children[0].rect, r(0.0, 0.0, 10.0, 5.0));
    assert_eq!(n.children[1].rect, r(10.0, 22.0, 20.0, 8.0));
}

#[test]
fn column_cross_fill_and_align() {
    let el = column(vec![
        row(vec![]).with(|s| s.height = Some(10.0)),
        block(20.0, 10.0).halign(Align::Center),
        block(20.0, 10.0).halign(Align::End),
    ]);
    let n = lay(&el, 100.0, 50.0);
    assert_eq!(n.children[0].rect, r(0.0, 0.0, 100.0, 10.0));
    assert_eq!(n.children[1].rect, r(40.0, 10.0, 20.0, 10.0));
    assert_eq!(n.children[2].rect, r(80.0, 20.0, 20.0, 10.0));
}

#[test]
fn nested_padding_margin_border() {
    let inner = block(10.0, 10.0).with(|s| s.margin = Edges::all(2.0));
    let el = row(vec![inner])
        .with(|s| {
            s.padding = Edges::trbl(1.0, 2.0, 3.0, 4.0);
            s.border_width = 1.0;
        })
        .halign(Align::Start)
        .valign(Align::Start);
    let n = lay(&el, 200.0, 200.0);
    // content 14x14 (block + margins) + padding (6 x 4) + border 2
    assert_eq!(n.rect, r(0.0, 0.0, 14.0 + 6.0 + 2.0, 14.0 + 4.0 + 2.0));
    assert_eq!(n.content, r(5.0, 2.0, 14.0, 14.0));
    assert_eq!(n.children[0].rect, r(7.0, 4.0, 10.0, 10.0));
}

#[test]
fn min_size_is_content_box_width_is_border_box() {
    let a = row::<()>(vec![]).with(|s| {
        s.min_width = Some(20.0);
        s.padding = Edges::all(5.0);
    });
    let b = row::<()>(vec![]).with(|s| {
        s.width = Some(20.0);
        s.padding = Edges::all(5.0);
    });
    let el = row(vec![a, b]);
    let n = lay(&el, 200.0, 40.0);
    assert_eq!(n.children[0].rect.w, 30.0);
    assert_eq!(n.children[1].rect.w, 20.0);
    assert_eq!(n.children[1].content.w, 10.0);
}

#[test]
fn expand_shares_free_space() {
    let el = row(vec![block(10.0, 10.0), row(vec![]).expand(true), row(vec![]).expand(true), block(10.0, 10.0)]);
    let n = lay(&el, 100.0, 10.0);
    assert_eq!(n.children[1].rect, r(10.0, 0.0, 40.0, 10.0));
    assert_eq!(n.children[2].rect, r(50.0, 0.0, 40.0, 10.0));
    assert_eq!(n.children[3].rect, r(90.0, 0.0, 10.0, 10.0));
}

#[test]
fn spacer_pushes_to_end() {
    let el = row(vec![block(10.0, 10.0), spacer(), block(10.0, 10.0)]);
    let n = lay(&el, 100.0, 10.0);
    assert_eq!(n.children[2].rect.x, 90.0);
}

#[test]
fn homogeneous_equal_slots() {
    let el = flex(
        Direction::Row,
        10.0,
        true,
        vec![row(vec![]), row(vec![]), block(5.0, 5.0).halign(Align::Center).valign(Align::Center)],
    );
    let n = lay(&el, 110.0, 20.0);
    assert_eq!(n.children[0].rect, r(0.0, 0.0, 30.0, 20.0));
    assert_eq!(n.children[1].rect, r(40.0, 0.0, 30.0, 20.0));
    // natural 5x5 centered in the third 30x20 slot
    // (92.5, 7.5) snapped to whole pixels
    assert_eq!(n.children[2].rect, r(93.0, 8.0, 5.0, 5.0));
}

#[test]
fn homogeneous_natural_size_is_widest_child() {
    let el = flex(Direction::Row, 0.0, true, vec![block(10.0, 4.0), block(30.0, 4.0)]).halign(Align::Start);
    let n = lay(&el, 200.0, 4.0);
    assert_eq!(n.rect.w, 60.0);
    assert_eq!(n.children[1].rect.x, 30.0);
}

#[test]
fn hidden_children_take_no_space() {
    let el = row(vec![block(10.0, 10.0), block(50.0, 10.0).visible(false), block(10.0, 10.0)]).spacing(5.0);
    let n = lay(&el, 100.0, 10.0);
    assert!(!n.children[1].visible);
    assert_eq!(n.children[2].rect.x, 15.0);
    let el = row(vec![block(10.0, 10.0), block(50.0, 10.0).visible(false)]).halign(Align::Start);
    assert_eq!(lay(&el, 100.0, 10.0).rect.w, 10.0);
}

#[test]
fn centerbox_keeps_center_centered() {
    let el = center_box(Direction::Row, Some(block(30.0, 10.0)), Some(block(20.0, 10.0)), Some(block(10.0, 10.0)));
    let n = lay(&el, 200.0, 10.0);
    assert_eq!(n.children[0].rect, r(0.0, 0.0, 30.0, 10.0));
    assert_eq!(n.children[1].rect, r(90.0, 0.0, 20.0, 10.0));
    assert_eq!(n.children[2].rect, r(190.0, 0.0, 10.0, 10.0));
}

#[test]
fn centerbox_vertical_and_overlap() {
    let el = center_box(Direction::Column, Some(block(10.0, 50.0)), Some(block(10.0, 20.0)), None);
    let n = lay(&el, 10.0, 100.0);
    // centered would start at 40 < 50: pushed after the start child
    assert_eq!(n.children[1].rect.y, 50.0);
    assert!(!n.children[2].visible);
}

#[test]
fn centerbox_halfway_leaves_the_same_on_both_sides() {
    let el = |off: f32| center_box(Direction::Column, Some(block(10.0, 50.0)), Some(block(10.0, 20.0)), Some(block(10.0, 10.0))).halfway(off);
    let at = |off: f32| lay(&el(off), 10.0, 200.0).children[1].rect.y;
    // 120 left: 60 over it and 60 under it.
    assert_eq!((at(0.0), at(-15.0)), (110.0, 95.0));
    // Never over them, however far it still is.
    assert_eq!((at(-500.0), at(500.0)), (50.0, 170.0));
    assert_eq!(lay(&el(0.0), 10.0, 80.0).children[1].rect, r(0.0, 50.0, 10.0, 20.0));
}

#[test]
fn overlay_stacks_with_alignment() {
    let el = overlay(vec![block(100.0, 50.0), block(10.0, 10.0).halign(Align::End).valign(Align::End)]);
    let n = lay(&el, 100.0, 50.0);
    assert_eq!(n.children[1].rect, r(90.0, 40.0, 10.0, 10.0));
}

#[test]
fn root_alignment_and_max_size() {
    let el = row(vec![]).with(|s| {
        s.max_width = Some(50.0);
    });
    let n = lay(&el, 100.0, 20.0);
    assert_eq!(n.rect.w, 50.0);
    let el = block(10.0, 10.0).halign(Align::Center).valign(Align::End);
    assert_eq!(lay(&el, 100.0, 20.0).rect, r(45.0, 10.0, 10.0, 10.0));
}

#[test]
fn scroll_clips_and_offsets() {
    let content = column(vec![block(10.0, 40.0), block(10.0, 40.0), block(10.0, 40.0)]);
    let el = scroll("s", content).with(|s| s.height = Some(50.0)).valign(Align::Start);
    let mut cx = Ctx::default();
    let mut vs = ViewState::default();
    let n = Layouter::new(&mut cx, &vs).layout(&el, 100.0, 100.0);
    assert_eq!(n.rect.h, 50.0);
    assert_eq!(n.scroll_max, 70.0);
    assert_eq!(n.clip, Some(r(0.0, 0.0, 100.0, 50.0)));
    vs.scroll.insert("s".into(), 500.0);
    let n = Layouter::new(&mut cx, &vs).layout(&el, 100.0, 100.0);
    assert_eq!(n.children[0].children[2].rect.y, 80.0 - 70.0);
    // below the viewport nothing is hit
    assert_eq!(hit_test(&n, 5.0, 60.0), None);
    assert_eq!(hit_test(&n, 5.0, 20.0), Some(vec![0, 2]));
}

#[test]
fn hit_test_prefers_top_overlay_child() {
    let el = overlay(vec![block(100.0, 100.0), row(vec![block(10.0, 10.0)]).halign(Align::Start).valign(Align::Start)]);
    let n = lay(&el, 100.0, 100.0);
    assert_eq!(hit_test(&n, 5.0, 5.0), Some(vec![1, 0]));
    assert_eq!(hit_test(&n, 50.0, 50.0), Some(vec![0]));
    assert_eq!(hit_test(&n, 150.0, 50.0), None);
}

/// The edge of a button that a margin takes out of its row, and of the box of
/// the row: it is seen, so it can be pressed. A text out of its place takes
/// nothing from what is beside it.
#[test]
fn what_goes_out_of_its_box_takes_the_pointer() {
    let out = |e: E| e.halign(Align::Start).valign(Align::Start).with(|s| s.margin.left = -6.0);
    let page = |e: E| {
        let boxed = row(vec![row(vec![out(e)])]).halign(Align::Start).valign(Align::Start).with(|s| s.margin.left = 20.0);
        lay(&overlay(vec![block(100.0, 100.0), boxed]), 100.0, 100.0)
    };
    let button = page(row(vec![block(10.0, 10.0)]).on_click(()));
    assert_eq!(button.children[1].children[0].children[0].rect.x, 14.0);
    for (x, hit) in [(13.0, vec![0]), (15.0, vec![1, 0, 0, 0]), (22.0, vec![1, 0, 0, 0])] {
        assert_eq!(hit_test(&button, x, 5.0), Some(hit), "{x}");
    }
    let still = page(row(vec![block(10.0, 10.0)]));
    assert_eq!(hit_test(&still, 15.0, 5.0), Some(vec![0]));
    assert_eq!(hit_test(&still, 22.0, 5.0), Some(vec![1, 0, 0, 0]));
}

#[test]
fn a_clipped_box_cuts_what_is_in_it_and_an_untouched_one_lets_the_pointer_through() {
    let part = |w: f32, h: f32, c: Color| {
        row(vec![]).halign(Align::Start).valign(Align::Start).with(|s| {
            (s.width, s.height, s.background) = (Some(w), Some(h), Some(c));
        })
    };
    // 40x20 at (10, 10), over a white page, with something of 100x100 in it.
    let inside = part(100.0, 100.0, Color::rgb(255, 0, 0)).with(|s| {
        s.margin = Edges { top: -30.0, left: -30.0, right: -30.0, bottom: -50.0 };
    });
    let over = overlay(vec![inside]).clipped().untouched().halign(Align::Start).valign(Align::Start).with(|s| {
        (s.width, s.height) = (Some(40.0), Some(20.0));
        (s.margin.left, s.margin.top) = (10.0, 10.0);
    });
    let page: E = overlay(vec![part(100.0, 60.0, Color::rgb(255, 255, 255)), over]);
    assert_eq!(hit_test(&lay(&page, 100.0, 60.0), 20.0, 20.0), Some(vec![0]));
    let p = super::render_pixmap(&page, 100, 60, None).unwrap();
    let green = |x: u32, y: u32| p.data()[((y * 100 + x) * 4 + 1) as usize];
    for (x, y, shown) in [(10, 10, true), (49, 29, true), (9, 20, false), (50, 20, false), (20, 9, false), (20, 30, false)] {
        assert_eq!(green(x, y) == 0, shown, "{x},{y}");
    }
}

#[test]
fn text_has_size_and_ellipsizes() {
    let t: E = text("Hello world");
    let mut cx = Ctx::default();
    let vs = ViewState::default();
    let inh = super::style::Inherit::default();
    let (w, h) = Layouter::new(&mut cx, &vs).measure(&t, &inh, f32::INFINITY, f32::INFINITY);
    assert!(w > 40.0 && w < 120.0, "w = {w}");
    assert_eq!(
        h,
        cx.text.line_height(&super::text::TextSpec {
            text: "",
            font: Font::Sans,
            size: 14.0,
            weight: FontWeight::Normal,
            wrap: false,
            ellipsize: Ellipsize::None
        })
    );
    let el: E = row(vec![text_with("A very long piece of text that will not fit", Ellipsize::End, false, None)]);
    let n = Layouter::new(&mut cx, &vs).layout(&el, 80.0, 20.0);
    assert!(n.children[0].rect.w <= 80.0, "ellipsized to {}", n.children[0].rect.w);
    let rot: E = rotated_text("Hello world", 90.0);
    let (rw, rh) = Layouter::new(&mut cx, &vs).measure(&rot, &inh, f32::INFINITY, f32::INFINITY);
    assert_eq!((rw, rh), (h, w));
}

#[test]
fn shrinks_ellipsizable_child_in_row() {
    let el = row(vec![block(50.0, 10.0), text_with("Some long title text here", Ellipsize::End, false, None)]);
    let n = lay(&el, 100.0, 20.0);
    let t = &n.children[1].rect;
    assert!(t.x >= 50.0 && t.right() <= 100.5, "{t:?}");
}

#[test]
fn hover_style_changes_layout_only_when_hovered() {
    let el = row(vec![block(10.0, 10.0)
        .hover(Style { padding: Edges::all(5.0), ..Style::new() })
        .halign(Align::Start)
        .valign(Align::Start)]);
    let mut cx = Ctx::default();
    let mut vs = ViewState::default();
    let n = Layouter::new(&mut cx, &vs).layout(&el, 100.0, 100.0);
    assert_eq!(n.children[0].content, r(0.0, 0.0, 10.0, 10.0));
    vs.hover = Some(vec![0]);
    let n = Layouter::new(&mut cx, &vs).layout(&el, 100.0, 100.0);
    // fixed width is border-box: padding eats into it
    assert_eq!(n.children[0].content, r(5.0, 5.0, 0.0, 0.0));
}

#[test]
fn css_sizes_round_before_measure_and_arrange() {
    let el: E = row(vec![])
        .with(|s| {
            s.min_width = Some(5.6);
            s.min_height = Some(0.2);
            s.padding = Edges::trbl(0.2, 5.6, 2.9, 1.0);
            s.margin = Edges::trbl(0.4, 2.8, 3.9, 4.2);
        })
        .halign(Align::Start)
        .valign(Align::Start);
    let n = lay(&el, 100.0, 100.0);
    assert_eq!(n.rect, r(4.0, 1.0, 11.0, 4.0));
    assert_eq!(n.content, r(5.0, 2.0, 5.0, 1.0));
    let rounded = el.with(|s| {
        s.min_width = Some(5.0);
        s.min_height = Some(1.0);
        s.padding = Edges::trbl(1.0, 5.0, 2.0, 1.0);
        s.margin = Edges::trbl(1.0, 2.0, 3.0, 4.0);
    });
    assert_eq!(n, lay(&rounded, 100.0, 100.0));
}

#[test]
fn per_side_borders_affect_layout_style_and_paint() {
    let el: E = row(vec![])
        .with(|s| {
            s.min_width = Some(20.0);
            s.min_height = Some(10.0);
            s.border_width = 8.0; // overridden by explicit sides, including zeros
            s.border_sides = Some(Edges::trbl(0.0, 0.0, 2.0, 0.0));
            s.border_color = Some(Color::hex(0xffffff));
        })
        .halign(Align::Start)
        .valign(Align::Start);
    let n = lay(&el, 40.0, 30.0);
    assert_eq!(n.rect, r(0.0, 0.0, 20.0, 12.0));
    assert_eq!(n.content, r(0.0, 0.0, 20.0, 10.0));
    let pm = super::render_pixmap(&el, 40, 30, None).unwrap();
    assert_eq!(pm.pixel(10, 0).unwrap().alpha(), 0);
    assert_eq!(pm.pixel(10, 10).unwrap().alpha(), 255);
    let merged = super::style::merge(&el.style, &Style { border_sides: Some(Edges::ZERO), ..Style::new() });
    assert_eq!(merged.borders(), Edges::ZERO);
}

#[test]
fn slider_and_progress_highlights_include_minimum_in_both_directions() {
    for dir in [Direction::Row, Direction::Column] {
        for value in [0.0, 0.4, 1.0] {
            let track = Color::hex(0x222222);
            let fill = Color::hex(0xff0000);
            for el in [progress::<()>(value, dir, track, fill, 10.0), slider(value, dir, track, fill, 10.0, |_| ())] {
                let (w, h) = if dir == Direction::Row { (100, 10) } else { (10, 100) };
                let pm = super::render_pixmap(&el, w, h, None).unwrap();
                let count = (0..100)
                    .filter(|&p| {
                        let px = if dir == Direction::Row { pm.pixel(p, 5) } else { pm.pixel(5, 99 - p) }.unwrap();
                        px.red() > 200
                    })
                    .count();
                let expected = (10.0 + 90.0 * value) as usize;
                assert_eq!(count, expected, "{dir:?}, value {value}");
            }
        }
    }
}

#[test]
fn meter_fills_the_rounded_box_from_the_left() {
    let pill = |v: f32| {
        row::<()>(vec![])
            .with(|s| {
                s.width = Some(100.0);
                s.height = Some(20.0);
                s.radius = Radius::all(10.0);
                s.background = Some(Color::hex(0x202020));
                s.meter = Some((v, Color::hex(0xff0000)));
            })
            .halign(Align::Start)
            .valign(Align::Start)
    };
    let render = |v: f32| super::render_pixmap(&pill(v), 100, 20, None).unwrap();
    let red = |pm: &tiny_skia::Pixmap, x: u32, y: u32| pm.pixel(x, y).unwrap().red() > 200;
    for (v, width) in [(0.0, 0), (0.08, 8), (0.4, 40), (1.0, 100)] {
        let pm = render(v);
        // Middle row: the pixels whose center is under the level.
        assert_eq!((0..100).filter(|&x| red(&pm, x, 10)).count(), width, "{v}");
        // The corners stay outside the rounded box.
        assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0, "{v}");
        assert_eq!(pm.pixel(99, 19).unwrap().alpha(), 0, "{v}");
    }
    // Under the radius the level follows the curve.
    let pm = render(0.08);
    assert!(red(&pm, 4, 10));
    assert!(!red(&pm, 4, 1));
}

#[test]
fn image_and_icon_clip_at_element_corners_inside_scroll() {
    let path = std::env::temp_dir().join(format!("nosbar-clip-{}.png", std::process::id()));
    let mut image = tiny_skia::Pixmap::new(20, 20).unwrap();
    image.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    image.save_png(&path).unwrap();
    for leaf in [super::image::<()>(&path, true), icon(path.to_str().unwrap(), 20.0)] {
        let leaf = leaf.with(|s| {
            s.width = Some(20.0);
            s.height = Some(20.0);
            s.radius = Radius::all(8.0);
        });
        let el = scroll("clip", column(vec![block(20.0, 5.0), leaf])).with(|s| {
            s.padding = Edges::trbl(3.0, 0.0, 0.0, 7.0);
        });
        let pm = super::render_pixmap(&el, 27, 28, None).unwrap();
        assert_eq!(pm.pixel(7, 8).unwrap().alpha(), 0);
        assert_eq!(pm.pixel(17, 18).unwrap().red(), 255);
        assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn overhanging_text_keeps_its_logical_origin_inside_opacity_layers() {
    let build = |opacity| text::<()>("\u{f327}").with(|s| {
        s.font_size = Some(48.0);
        s.opacity = opacity;
    });
    let normal = build(1.0);
    let n = lay(&normal, 100.0, 100.0);
    let bounds = super::paint::paint_bounds(&normal, &n).unwrap();
    let full = super::render_pixmap(&normal, 100, 100, None).unwrap();
    let faded = super::render_pixmap(&build(0.5), 100, 100, None).unwrap();
    let mut overflow = false;
    for y in 0..100 {
        for x in 0..100 {
            let a = full.pixel(x, y).unwrap().alpha();
            let b = faded.pixel(x, y).unwrap().alpha();
            assert!((b as f32 - a as f32 * 0.5).abs() <= 1.0);
            if a > 0 {
                assert!(bounds.contains(x as f32, y as f32));
                overflow |= x as f32 >= n.rect.right();
            }
        }
    }
    assert!(overflow, "the regression glyph must overhang its advance box");
}

#[test]
fn bottom_border_preserves_unbordered_rounded_corners() {
    let el: E = block(40.0, 30.0).with(|s| {
        s.radius = Radius::all(10.0);
        s.border_sides = Some(Edges::trbl(0.0, 0.0, 2.0, 0.0));
        s.border_color = Some(Color::hex(0xffffff));
    });
    let pm = super::render_pixmap(&el, 40, 30, None).unwrap();
    for x in 0..40 {
        for y in 0..10 {
            assert_eq!(pm.pixel(x, y).unwrap().alpha(), 0, "unexpected top/side border at {x},{y}");
        }
    }
    assert_eq!(pm.pixel(20, 29).unwrap().alpha(), 255);
}

#[test]
fn hidpi_render_size_position_hit_testing_and_shape() {
    let scale = super::scale::Scale::new(1.6);
    let make = || row::<()>(vec![block(20.0, 10.0)
        .halign(Align::Start).valign(Align::Start)
        .with(|s| { s.background = Some(Color::rgb(255, 0, 0)); s.margin = Edges::trbl(7.0, 0.0, 0.0, 11.0); })]);
    let path = std::env::temp_dir().join(format!("nosbar-hidpi-{}.png", std::process::id()));
    super::render_to_png_scaled(make(), 100, 50, scale, None, &path).unwrap();
    let image = image::open(&path).unwrap().to_rgba8();
    std::fs::remove_file(path).unwrap();
    assert_eq!(image.dimensions(), (160, 80));
    // (11, 7) logical => (18, 11) device, with a 32x16 device box.
    assert_eq!(image.get_pixel(18, 11).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(49, 26).0, [255, 0, 0, 255]);
    for (x, y) in [(17, 11), (18, 10), (50, 11), (18, 27)] {
        assert_eq!(image.get_pixel(x, y).0, [0, 0, 0, 0]);
    }
    let mut el = make();
    scale.element(&mut el);
    let mut cx = Ctx { scale, ..Ctx::default() };
    let n = Layouter::new(&mut cx, &ViewState::default()).layout(&el, 160.0, 80.0);
    assert_eq!(n.children[0].rect, r(18.0, 11.0, 32.0, 16.0));
    assert_eq!(hit_test(&n, 18.0, 11.0), Some(vec![0]));
    assert_eq!(hit_test(&n, 50.0, 11.0), Some(vec![]));
    let mut rects = Vec::new();
    super::layout::content_rects(&el, &n, &mut rects);
    assert_eq!(rects, vec![r(18.0, 11.0, 32.0, 16.0)]);
    // The pointer goes through all of it.
    rects.clear();
    super::layout::content_rects(&el.untouched(), &n, &mut rects);
    assert!(rects.is_empty());
}

#[test]
fn scale_one_preserves_fractional_styles_and_render() {
    let make = || text::<()>("Scale 1.0").with(|s| {
        s.font_size = Some(18.2);
        s.padding = Edges::all(3.7);
        s.margin = Edges::all(0.5);
        s.radius = Radius::all(4.5);
        s.border_width = 0.5;
        s.background = Some(Color::rgb(20, 30, 40));
    });
    let original = make();
    let mut converted = make();
    super::scale::Scale::default().element(&mut converted);
    assert_eq!(original.style, converted.style);
    let before = super::render_pixmap(&original, 140, 60, None).unwrap();
    let after = super::render_pixmap(&converted, 140, 60, None).unwrap();
    assert_eq!(before.data(), after.data());
}

#[test]
fn a_scroll_bar_shows_the_share_in_view_where_the_offset_is() {
    let (track, thumb) = (Color::rgb(255, 0, 0), Color::rgb(0, 0, 255));
    let list = |h: f32| {
        scroll_bar("k", column(vec![block(80.0, h)]), track, thumb)
            .with(|s| {
                s.max_height = Some(100.0);
                s.width = Some(89.0);
                s.padding.right = 9.0;
            })
            .halign(Align::Start)
            .valign(Align::Start)
    };
    let paint = |el: &E, off: f32| {
        let mut cx = Ctx::default();
        let mut vs = ViewState::default();
        vs.scroll.insert("k".into(), off);
        let node = Layouter::new(&mut cx, &vs).layout(el, 120.0, 120.0);
        let mut pm = tiny_skia::Pixmap::new(120, 120).unwrap();
        super::paint::Painter::new(&mut cx, &vs).paint_root(el, &node, &mut pm);
        (node, pm)
    };
    let rgb = |pm: &tiny_skia::Pixmap, x: u32, y: u32| {
        let p = pm.pixel(x, y).unwrap();
        (p.red(), p.green(), p.blue(), p.alpha())
    };
    // 400 px of content in a 100 px viewport: a 25 px thumb at the right
    // edge of the padding, at the top and then at the bottom.
    let (node, pm) = paint(&list(400.0), 0.0);
    assert_eq!((node.scroll_max, node.scroll_off), (300.0, 0.0));
    assert_eq!(rgb(&pm, 87, 10), (0, 0, 255, 255));
    assert_eq!(rgb(&pm, 87, 50), (255, 0, 0, 255));
    assert_eq!(rgb(&pm, 84, 10).3, 0, "nothing between the content and the bar");
    let (node, pm) = paint(&list(400.0), 300.0);
    assert_eq!(node.scroll_off, 300.0);
    assert_eq!(rgb(&pm, 87, 90), (0, 0, 255, 255));
    assert_eq!(rgb(&pm, 87, 10), (255, 0, 0, 255));
    // Everything fits: no bar.
    let (_, pm) = paint(&list(60.0), 0.0);
    assert_eq!(rgb(&pm, 87, 10).3, 0);
}

#[test]
fn a_new_title_keeps_the_window() {
    use super::{WindowKind, WindowSpec};
    let win = |name: &str, title: &str, w: u32| WindowSpec {
        name: name.into(),
        kind: WindowKind::Normal { size: (w, 780), class: "nosbar-editor", title: title.into() },
    };
    let was = win("editor", "Editor", 1200);
    assert_eq!(was.retitled(&win("editor", "a.png", 1200)), Some("a.png"));
    assert_eq!(was.retitled(&was), None);
    assert_eq!(was.retitled(&win("other", "a.png", 1200)), None);
    assert_eq!(was.retitled(&win("editor", "a.png", 1300)), None);
}

/// The edge of the screen and its corners are the pieces next to them on a
/// bar that takes room there, and nowhere else.
#[test]
fn the_edge_of_the_screen_reaches_what_is_next_to_it() {
    use super::{reached, Edge, Rect, WindowKind};
    let dock = |edge, zone| WindowKind::Dock { edge, thickness: 56, zone, start: 0 };
    let top = |at| reached(&dock(Edge::Top, 44), (2560.0, 56.0), at, 12.0);
    // The corner is the launcher, the top row a workspace, the far corner the power button.
    assert_eq!([top((0.0, 0.0)), top((300.0, 2.0)), top((2559.0, 0.0))], [(12.0, 12.0), (300.0, 12.0), (2548.0, 12.0)]);
    // Further in, the pointer is where it is.
    assert_eq!([top((300.0, 12.0)), top((300.0, 30.0)), top((12.0, 55.0))], [(300.0, 12.0), (300.0, 30.0), (12.0, 55.0)]);
    let side = |edge, at| reached(&dock(edge, 44), (48.0, 1600.0), at, 12.0);
    assert_eq!([side(Edge::Left, (0.0, 0.0)), side(Edge::Left, (1.0, 800.0)), side(Edge::Left, (40.0, 1599.0))], [(12.0, 12.0), (12.0, 800.0), (40.0, 1588.0)]);
    assert_eq!([side(Edge::Right, (47.0, 0.0)), side(Edge::Right, (20.0, 800.0))], [(36.0, 12.0), (20.0, 800.0)]);
    let bottom = reached(&dock(Edge::Bottom, 44), (2560.0, 56.0), (5.0, 55.0), 12.0);
    assert_eq!(bottom, (12.0, 44.0));
    // Out of the window while something is dragged: untouched.
    assert_eq!([top((-40.0, 5.0)), top((300.0, 90.0)), top((2600.0, 5.0))], [(-40.0, 5.0), (300.0, 90.0), (2600.0, 5.0)]);
    // A bar that floats over the windows, a menu and a window: untouched.
    assert_eq!(reached(&dock(Edge::Top, 0), (2560.0, 56.0), (0.0, 0.0), 12.0), (0.0, 0.0));
    let menu = WindowKind::Overlay { rect: Some(Rect { x: 0, y: 0, w: 300, h: 200 }), close_on_outside: true, click_through: false };
    assert_eq!(reached(&menu, (300.0, 200.0), (0.0, 0.0), 12.0), (0.0, 0.0));
    assert_eq!(reached(&WindowKind::Dialog { rect: None }, (2560.0, 1600.0), (0.0, 0.0), 12.0), (0.0, 0.0));
    // One too small for it keeps its pointer.
    assert_eq!(reached(&dock(Edge::Top, 20), (20.0, 20.0), (3.0, 3.0), 12.0), (3.0, 12.0));
}

/// What is drawn is the color asked for, also the white on the accent,
/// which is not the background here.
#[test]
fn light_midnight_draws_its_own_text() {
    use crate::{theme, views::notch::kit};
    theme::scoped(Some((theme::Theme::Light, theme::ColorStyle::Nosbar)));
    for p in theme::Palette::ALL {
        theme::scoped_palette(Some(*p));
        let drawn = |c: Color| {
            let inherit = super::style::Inherit::default();
            inherit.child(&Style { color: Some(c), ..Style::new() }).color
        };
        // (On glass it is told from the ink of the pane by a hair: `theme::on_notch_accent`.)
        let white = if *p == theme::Palette::Glass { 0xfffffe } else { 0xffffff };
        assert_eq!(drawn(kit::on_accent()), Color::hex(white), "{p:?}");
        if *p == theme::Palette::Midnight {
            for c in [kit::text(), kit::text2(), kit::text3(), kit::accent(), kit::red()] {
                assert_eq!(drawn(c), c);
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}
