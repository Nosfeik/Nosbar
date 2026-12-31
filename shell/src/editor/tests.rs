//! Editor states rendered offline (target/editor-shots/*.png) and checks of
//! the result.

use std::path::PathBuf;

use tiny_skia::{Pixmap, Transform};

use super::annot::{Annot, Shape};
use super::app::{Editor, Msg, Next, Slot, WINDOW};
use super::canvas::{crop_drag, crop_fit};
use super::picker::{Area, Target};
use super::export::{self, Format};
use super::frame::{self, BgMode, GradKind, GRADIENTS, R};
use super::history::Turn;
use super::tools::{self, Tool};
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui::{App, KeyPress, Pointer, PointerPhase, Screen};

/// Canvas size used by the pointer tests.
const CW: f32 = 900.0;
const CH: f32 = 700.0;

fn ptr(phase: PointerPhase, x: f32, y: f32, button: u8) -> Msg {
    Msg::Canvas(Pointer { phase, x, y, w: CW, h: CH, button, mods: 0 })
}

/// Drag with the left button from a to b on the canvas.
fn drag(ed: &mut Editor, a: (f32, f32), b: (f32, f32)) {
    ed.update(ptr(PointerPhase::Down, a.0, a.1, 1));
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        ed.update(ptr(PointerPhase::Move, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, 0));
    }
    ed.update(ptr(PointerPhase::Up, b.0, b.1, 1));
}

/// One of each layer-2 annotation, in image coordinates (centered).
fn annotate(ed: &mut Editor) {
    let o = |t: Tool| ed.tools.get(t);
    let (w, h) = (ed.src.width() as f32, ed.src.height() as f32);
    let (x, y) = (|f: f32| (f - 0.5) * w, |f: f32| (f - 0.5) * h);
    let pen: Vec<_> = (0..40).map(|i| {
        let t = i as f32 / 39.0;
        (x(0.08 + 0.3 * t), y(0.8) + (t * 12.0).sin() * h * 0.03)
    }).collect();
    let mut text = o(Tool::Text);
    text.fill = tools::TEXT_BG[1];
    let list = vec![
        Annot { shape: Shape::Pen(pen), opts: o(Tool::Pen) },
        Annot { shape: Shape::Line((x(0.06), y(0.62)), (x(0.45), y(0.62))), opts: o(Tool::Line) },
        Annot { shape: Shape::Arrow((x(0.45), y(0.35)), (x(0.64), y(0.78))), opts: o(Tool::Arrow) },
        Annot { shape: Shape::Rect((x(0.64), y(0.76)), (x(0.94), y(0.91))), opts: o(Tool::Rect) },
        Annot { shape: Shape::Oval((x(0.05), y(0.14)), (x(0.4), y(0.3))), opts: { let mut v = o(Tool::Oval); v.fill = tools::SECONDARY[2]; v } },
        Annot { shape: Shape::Text { at: (x(0.72), y(0.5)), text: "Revisar este precio\nOJO!".into() }, opts: text },
    ];
    for a in list {
        ed.scene.annots.push(a);
    }
    ed.redraw();
}

pub fn shots() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/editor-shots")
}

/// A made-up screenshot: a window with a title bar, text lines and a button.
pub fn sample(w: u32, h: u32) -> Pixmap {
    let mut pm = Pixmap::new(w, h).unwrap();
    pm.fill(frame::sk_color([0xf6, 0xf5, 0xf4, 255]));
    let fill = |pm: &mut Pixmap, x: f32, y: f32, ww: f32, hh: f32, c: [u8; 4]| {
        let r = tiny_skia::Rect::from_xywh(x, y, ww, hh).unwrap();
        pm.fill_rect(r, &frame::paint(c), Transform::identity(), None);
    };
    let (wf, hf) = (w as f32, h as f32);
    fill(&mut pm, 0.0, 0.0, wf, hf * 0.09, [0x30, 0x30, 0x30, 255]);
    for (i, c) in [[0xed, 0x33, 0x3b, 255], [0xf6, 0xd3, 0x2d, 255], [0x33, 0xd1, 0x7a, 255]].iter().enumerate() {
        fill(&mut pm, wf * 0.02 + i as f32 * hf * 0.05, hf * 0.025, hf * 0.04, hf * 0.04, *c);
    }
    for i in 0..6 {
        let y = hf * (0.18 + i as f32 * 0.09);
        fill(&mut pm, wf * 0.06, y, wf * (0.5 + 0.06 * (i % 3) as f32), hf * 0.035, [0x9a, 0x99, 0x96, 255]);
    }
    fill(&mut pm, wf * 0.66, hf * 0.78, wf * 0.26, hf * 0.11, [0x35, 0x84, 0xe4, 255]);
    pm
}

pub fn editor(w: u32, h: u32) -> Editor {
    crate::settings::install(Settings::builtin());
    Editor::new(PathBuf::from("/home/u/Pictures/Screenshots/Screenshot_2026-12-14_10-00-00.png"), sample(w, h), &Settings::builtin())
}

pub fn render(ed: &Editor, name: &str) {
    render_at(ed, name, super::app::SIZE);
}

pub fn render_at(ed: &Editor, name: &str, (w, h): (u32, u32)) {
    let el = ed.view(super::app::WINDOW, Screen { width: w, height: h });
    crate::ui::render_to_png(&el, w, h, &shots().join(format!("{name}.png"))).unwrap();
}

/// What was drawn is lost: it can be let go of outside.
#[test]
fn the_answer_that_discards_can_be_slid_off() {
    let mut ed = editor(320, 200);
    ed.confirm = Some(Next::Quit);
    let (width, height) = super::app::SIZE;
    let el = ed.view(super::app::WINDOW, Screen { width, height });
    let acts = |key| crate::ui::acts_on(&el, key, 1);
    use crate::ui::Acts::{Press, Release};
    assert_eq!(["ed_c_discard", "ed_c_cancel", "ed_c_save"].map(acts), [Release, Press, Press]);
}

/// Flips the global theme, which races with other rendering tests: run it
/// alone (`scripts/dev/cargo-prueba test --release -- --ignored render_editor_pngs`).
#[test]
#[ignore]
fn render_editor_pngs() {
    // `GLASS=1`: in the theme of glass.
    crate::theme::scoped_palette(std::env::var_os("GLASS").map(|_| crate::theme::Palette::Glass));
    for theme in [Theme::Dark, Theme::Light] {
        crate::theme::set(theme);
        let th = theme.as_str();
        let mut ed = editor(1280, 800);
        render(&ed, &format!("{th}-default"));
        render_at(&ed, &format!("{th}-compact"), (840, 600));
        ed.update(Msg::Gradient(GRADIENTS[5].1.clone()));
        ed.update(Msg::Padding(15.0));
        ed.update(Msg::Radius(6.0));
        render(&ed, &format!("{th}-gradient"));
        ed.update(Msg::GradKind(GradKind::Conic));
        ed.update(Msg::Aspect(Some((1.0, 1.0))));
        ed.update(Msg::Watermark(false));
        render(&ed, &format!("{th}-conic-square"));
        ed.update(Msg::Mode(BgMode::None));
        render(&ed, &format!("{th}-none"));
        ed.update(Msg::Sidebar);
        ed.update(Msg::Mode(BgMode::Solid));
        ed.update(Msg::Solid(frame::SOLIDS[4]));
        ed.toast = Some(super::app::Toast { text: "Copiada".into(), error: false });
        render(&ed, &format!("{th}-no-sidebar"));
        ed.update(Msg::Sidebar);
        ed.confirm = Some(Next::Quit);
        render(&ed, &format!("{th}-confirm"));
        let mut ed = editor(1280, 800);
        annotate(&mut ed);
        ed.update(Msg::Tool(Tool::Text));
        render(&ed, &format!("{th}-annotated"));
        ed.update(Msg::Tool(Tool::Rect));
        ed.update(ptr(PointerPhase::Down, 200.0, 200.0, 1));
        ed.update(ptr(PointerPhase::Move, 420.0, 330.0, 0));
        render(&ed, &format!("{th}-drawing"));
        // Layer 3: highlighter, censor, numbers, selection, crop.
        let mut ed = editor(1280, 800);
        more_tools(&mut ed);
        ed.update(Msg::Tool(Tool::Select));
        drag(&mut ed, (330.0, 300.0), (330.0, 300.0));
        render(&ed, &format!("{th}-select"));
        ed.update(Msg::Crop);
        ed.update(Msg::CropAspect(16.0 / 9.0));
        render(&ed, &format!("{th}-crop"));
        ed.update(Msg::CropApply);
        render(&ed, &format!("{th}-cropped"));
        // Layer 4: more colors, gradient colors, rotation, shortcuts.
        let mut ed = editor(1280, 800);
        ed.update(Msg::Tool(Tool::Arrow));
        ed.update(Msg::PickOpen(Target::Tool(Slot::Color)));
        render(&ed, &format!("{th}-picker"));
        ed.update(Msg::PickClose);
        ed.update(Msg::Gradient(GRADIENTS[1].1.clone()));
        ed.update(Msg::PickOpen(Target::Stop(0)));
        render(&ed, &format!("{th}-gradient-picker"));
        ed.update(Msg::PickClose);
        annotate(&mut ed);
        ed.update(Msg::Turn(Turn::Right));
        render(&ed, &format!("{th}-rotated"));
        ed.update(Msg::Shortcuts);
        render(&ed, &format!("{th}-shortcuts"));
    }
    crate::theme::set(Theme::Dark);
}

#[test]
fn export_has_the_layout_size() {
    let mut ed = editor(400, 250);
    ed.update(Msg::Padding(20.0));
    let job = ed.export_job();
    let pm = export::render(&job).unwrap();
    assert_eq!((pm.width(), pm.height()), ed.result_size());
    // The frame color in the corner, the image in the middle.
    let c = pm.pixels()[(2 * pm.width() + 2) as usize];
    let [r, g, b] = crate::services::screenshot::edit::FRAME_BG;
    assert_eq!((c.red(), c.green(), c.blue()), (r, g, b));
    let png = export::encode(&pm, Format::Png, true).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    ed.update(Msg::Mode(BgMode::None));
    let pm = export::render(&ed.export_job()).unwrap();
    assert_eq!((pm.width(), pm.height()), (400, 250));
}

#[test]
fn frame_changes_mark_the_edit_dirty() {
    let mut ed = editor(300, 200);
    assert!(!ed.dirty);
    let gen = ed.gen;
    ed.update(Msg::Shadow(3.4));
    assert!(ed.dirty && ed.gen > gen);
    assert_eq!(ed.frame.shadow, 3.0);
    ed.update(Msg::Padding(12.0));
    assert_eq!(ed.frame.padding, 12.0);
    // Closing asks first.
    let fx = ed.update(Msg::Close);
    assert!(ed.confirm.is_some() && !fx.iter().any(|e| matches!(e, crate::ui::Effect::Quit)));
    ed.update(Msg::KeepEditing);
    assert!(ed.confirm.is_none());
}

/// Highlighter, censor, numbers and a rectangle drawn with the pointer.
fn more_tools(ed: &mut Editor) {
    ed.update(Msg::Tool(Tool::Highlighter));
    ed.update(ptr(PointerPhase::Down, 170.0, 225.0, 1));
    ed.update(Msg::Canvas(Pointer { phase: PointerPhase::Move, x: 470.0, y: 232.0, w: CW, h: CH, button: 0, mods: 1 }));
    ed.update(ptr(PointerPhase::Up, 470.0, 232.0, 1));
    ed.update(Msg::Tool(Tool::Censor));
    drag(ed, (160.0, 270.0), (520.0, 330.0));
    ed.update(Msg::Tool(Tool::Number));
    for (x, y) in [(150.0, 160.0), (560.0, 300.0), (640.0, 470.0)] {
        drag(ed, (x, y), (x, y));
    }
    ed.update(Msg::Tool(Tool::Rect));
    drag(ed, (575.0, 440.0), (760.0, 500.0));
}

#[test]
fn export_carries_the_annotations() {
    let mut ed = editor(1280, 800);
    annotate(&mut ed);
    let pm = export::render(&ed.export_job()).unwrap();
    std::fs::create_dir_all(shots()).unwrap();
    std::fs::write(shots().join("export-annotated.png"), export::encode(&pm, Format::Png, true).unwrap()).unwrap();
    let plain = export::render(&editor(1280, 800).export_job()).unwrap();
    assert_eq!((pm.width(), pm.height()), (plain.width(), plain.height()));
    assert_ne!(pm.data(), plain.data());
}

#[test]
fn shapes_are_drawn_undone_and_redone() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Rect));
    drag(&mut ed, (300.0, 250.0), (500.0, 400.0));
    assert_eq!(ed.scene.annots.len(), 1);
    assert!(matches!(ed.scene.annots[0].shape, Shape::Rect(..)));
    assert!(ed.dirty);
    // A click without a drag leaves nothing.
    ed.update(Msg::Tool(Tool::Arrow));
    drag(&mut ed, (300.0, 250.0), (300.5, 250.5));
    assert_eq!(ed.scene.annots.len(), 1);
    ed.update(Msg::Tool(Tool::Pen));
    drag(&mut ed, (100.0, 100.0), (400.0, 160.0));
    assert_eq!(ed.scene.annots.len(), 2);
    match &ed.scene.annots[1].shape {
        Shape::Pen(v) => assert!(v.len() > 4),
        s => panic!("{s:?}"),
    }
    ed.update(Msg::Undo);
    ed.update(Msg::Undo);
    assert!(ed.scene.annots.is_empty());
    assert!(!ed.hist.can_undo() && ed.hist.can_redo());
    assert!(!ed.dirty, "back to the picture as it was opened");
    ed.update(Msg::Redo);
    assert_eq!(ed.scene.annots.len(), 1);
    assert!(ed.dirty);
    // Something new drops the redo branch.
    ed.update(Msg::Tool(Tool::Oval));
    drag(&mut ed, (600.0, 300.0), (700.0, 380.0));
    assert!(!ed.hist.can_redo());
    assert_eq!(ed.scene.annots.len(), 2);
}

#[test]
fn shift_makes_squares_and_straight_lines() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Rect));
    ed.update(ptr(PointerPhase::Down, 300.0, 300.0, 1));
    ed.update(Msg::Canvas(Pointer { phase: PointerPhase::Move, x: 400.0, y: 340.0, w: CW, h: CH, button: 0, mods: 1 }));
    ed.update(ptr(PointerPhase::Up, 400.0, 340.0, 1));
    let Shape::Rect(a, b) = ed.scene.annots[0].shape else { panic!() };
    assert!(((b.0 - a.0).abs() - (b.1 - a.1).abs()).abs() < 0.01);
}

#[test]
fn text_is_typed_on_the_canvas() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Text));
    ed.update(ptr(PointerPhase::Down, 450.0, 350.0, 1));
    ed.update(ptr(PointerPhase::Up, 450.0, 350.0, 1));
    assert!(ed.text.is_some());
    for c in ["H", "o", "l", "a", "x"] {
        ed.on_key(super::app::WINDOW, KeyPress::Char(c.into()));
    }
    ed.on_key(super::app::WINDOW, KeyPress::Backspace);
    // Not in the scene until it's done.
    assert!(ed.scene.annots.is_empty());
    ed.on_key(super::app::WINDOW, KeyPress::Enter);
    assert!(ed.text.is_none());
    match &ed.scene.annots[..] {
        [Annot { shape: Shape::Text { text, .. }, .. }] => assert_eq!(text, "Hola"),
        s => panic!("{s:?}"),
    }
    // Clicking it again edits it; Escape leaves it as it was.
    let at = match &ed.scene.annots[0].shape {
        Shape::Text { at, .. } => *at,
        _ => unreachable!(),
    };
    let view = ed.view_at(CW, CH);
    let (fx, fy) = (at.0 + ed.geom.content.cx(), at.1 + ed.geom.content.cy());
    let (cx, cy) = view.to_canvas(fx, fy);
    ed.update(ptr(PointerPhase::Down, cx, cy - 4.0, 1));
    assert_eq!(ed.text.as_ref().map(|t| t.index), Some(Some(0)));
    ed.on_key(super::app::WINDOW, KeyPress::Char("!".into()));
    ed.on_key(super::app::WINDOW, KeyPress::Escape);
    match &ed.scene.annots[0].shape {
        Shape::Text { text, .. } => assert_eq!(text, "Hola"),
        _ => unreachable!(),
    }
    ed.update(Msg::Undo);
    assert!(ed.scene.annots.is_empty());
    // A new one is not lost with Escape.
    ed.update(ptr(PointerPhase::Down, 450.0, 350.0, 1));
    ed.update(ptr(PointerPhase::Up, 450.0, 350.0, 1));
    ed.on_key(super::app::WINDOW, KeyPress::Char("a".into()));
    ed.on_key(super::app::WINDOW, KeyPress::Escape);
    assert!(ed.text.is_none() && ed.scene.annots.len() == 1);
}

#[test]
fn the_wheel_changes_the_tool_size() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Pen));
    let before = ed.tools.get(Tool::Pen).size;
    ed.update(Msg::Canvas(Pointer { phase: PointerPhase::Scroll(crate::ui::ScrollDir::Up), x: 100.0, y: 100.0, w: CW, h: CH, button: 0, mods: 0 }));
    assert_eq!(ed.tools.get(Tool::Pen).size, before + 2.0);
    ed.update(Msg::Size(100.0));
    assert_eq!(ed.tools.get(Tool::Pen).size, Tool::Pen.sizes().unwrap().1);
}

#[test]
fn layer3_tools_make_their_shapes() {
    let mut ed = editor(1280, 800);
    more_tools(&mut ed);
    let kinds: Vec<Tool> = ed.scene.annots.iter().map(|a| a.tool()).collect();
    assert_eq!(kinds, vec![Tool::Highlighter, Tool::Censor, Tool::Number, Tool::Number, Tool::Number, Tool::Rect]);
    // Shift: a straight horizontal highlight.
    match &ed.scene.annots[0].shape {
        Shape::Highlight(v) => {
            assert_eq!(v.len(), 2);
            assert_eq!(v[0].1, v[1].1);
        }
        s => panic!("{s:?}"),
    }
    // The censor pixelates what is under it.
    let pm = export::render(&ed.export_job()).unwrap();
    std::fs::create_dir_all(shots()).unwrap();
    std::fs::write(shots().join("export-tools.png"), export::encode(&pm, Format::Png, true).unwrap()).unwrap();
    let Shape::Censor(a, b) = ed.scene.annots[1].shape else { panic!() };
    let (cx, cy) = (ed.geom.content.cx(), ed.geom.content.cy());
    let px = |x: f32, y: f32| pm.pixel((x + cx) as u32, (y + cy) as u32).unwrap();
    let block = ed.tools.get(Tool::Censor).size * ed.unit();
    let (x0, y0) = (a.0.min(b.0) + 1.0, a.1.min(b.1) + 1.0);
    assert_eq!(px(x0, y0), px(x0 + block * 0.8, y0 + block * 0.8));
}

#[test]
fn select_moves_resizes_recolors_and_deletes() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Rect));
    drag(&mut ed, (300.0, 250.0), (500.0, 400.0));
    let before = ed.scene.annots[0].clone();
    let unit = ed.unit();
    ed.update(Msg::Tool(Tool::Select));
    drag(&mut ed, (400.0, 320.0), (450.0, 340.0));
    assert_eq!(ed.selected, Some(0));
    let (b0, b1) = (before.bounds(unit), ed.scene.annots[0].bounds(unit));
    assert!(b1.x > b0.x + 10.0 && b1.y > b0.y + 5.0 && (b1.w - b0.w).abs() < 0.01);
    // One undo step for the whole move.
    ed.update(Msg::Undo);
    assert_eq!(ed.scene.annots[0], before);
    ed.update(Msg::Redo);
    let moved = ed.scene.annots[0].clone();
    // Click to select, then the options bar changes it (one step).
    drag(&mut ed, (450.0, 340.0), (450.0, 340.0));
    assert_eq!(ed.selected, Some(0));
    assert_eq!(ed.option_target().0, Tool::Rect);
    ed.update(Msg::Color(Slot::Color, tools::BLUE));
    ed.update(Msg::Size(15.0));
    assert_eq!(ed.scene.annots[0].opts.color, tools::BLUE);
    assert_eq!(ed.scene.annots[0].opts.size, 15.0);
    ed.update(Msg::Undo);
    assert_eq!(ed.scene.annots[0], moved);
    // Resize from the bottom-right handle.
    drag(&mut ed, (450.0, 340.0), (450.0, 340.0));
    let view = ed.view_at(CW, CH);
    let se = ed.scene.annots[0].handles().into_iter().find(|(h, _)| *h == super::annot::Handle::SE).unwrap().1;
    let (hx, hy) = view.to_canvas(se.0 + ed.geom.content.cx(), se.1 + ed.geom.content.cy());
    drag(&mut ed, (hx, hy), (hx + 60.0, hy + 40.0));
    let b2 = ed.scene.annots[0].bounds(unit);
    assert!(b2.w > b1.w + 50.0 && b2.h > b1.h + 30.0);
    // Clicking nothing drops the selection; Delete needs one.
    drag(&mut ed, (20.0, 20.0), (20.0, 20.0));
    assert_eq!(ed.selected, None);
    drag(&mut ed, (450.0, 340.0), (450.0, 340.0));
    ed.update(Msg::Delete);
    assert!(ed.scene.annots.is_empty());
    ed.update(Msg::Undo);
    assert_eq!(ed.scene.annots.len(), 1);
}

#[test]
fn crop_rectangle_math() {
    let r = R::new(0.1, 0.1, 0.8, 0.8);
    let m = crop_drag(r, None, 0.5, -0.5, 0.0, 1000.0, 500.0);
    assert!((m.x - 0.2).abs() < 1e-5 && m.y.abs() < 1e-5 && m.w == r.w);
    let se = crop_drag(r, Some(2), -0.2, -0.1, 0.0, 1000.0, 500.0);
    assert!((se.w - 0.6).abs() < 1e-5 && (se.h - 0.7).abs() < 1e-5 && se.x == 0.1);
    // A side never crosses the other one.
    let small = crop_drag(r, Some(0), 2.0, 2.0, 0.0, 1000.0, 500.0);
    assert!(small.w > 0.0 && small.h > 0.0 && small.x + small.w <= 0.9 + 1e-5);
    // Square in pixels on a 2:1 frame.
    let sq = crop_drag(r, Some(2), 0.0, 0.0, 1.0, 1000.0, 500.0);
    assert!((sq.w * 1000.0 - sq.h * 500.0).abs() < 0.5);
    assert!(sq.x + sq.w <= 1.0 + 1e-5 && sq.y + sq.h <= 1.0 + 1e-5);
    let edge = crop_drag(r, Some(5), 0.3, 0.0, 16.0 / 9.0, 1000.0, 500.0);
    assert!(((edge.w * 1000.0) / (edge.h * 500.0) - 16.0 / 9.0).abs() < 1e-3);
    assert!(edge.y >= 0.0 && edge.y + edge.h <= 1.0 + 1e-5 && edge.x + edge.w <= 1.0 + 1e-5);
    let fit = crop_fit(r, 16.0 / 9.0, 1000.0, 500.0);
    assert!(((fit.w * 1000.0) / (fit.h * 500.0) - 16.0 / 9.0).abs() < 1e-3);
    assert!(fit.w <= r.w + 1e-5 && fit.h <= r.h + 1e-5);
}

#[test]
fn crop_mode_applies_cancels_and_undoes() {
    let mut ed = editor(1000, 600);
    let full = ed.result_size();
    ed.update(Msg::Crop);
    assert!(ed.crop.is_some());
    // Drag the bottom-right corner in.
    let view = ed.view_at(CW, CH);
    let r = ed.crop.as_ref().unwrap().rect;
    let (x1, y1) = view.to_canvas((r.x + r.w) * ed.geom.w, (r.y + r.h) * ed.geom.h);
    drag(&mut ed, (x1, y1), (x1 - 100.0, y1 - 50.0));
    let r2 = ed.crop.as_ref().unwrap().rect;
    assert!(r2.w < r.w && r2.h < r.h && (r2.x - r.x).abs() < 1e-5);
    ed.on_key(WINDOW, KeyPress::Enter);
    assert!(ed.crop.is_none());
    let (w, h) = ed.result_size();
    assert!(w < full.0 && h < full.1);
    let pm = export::render(&ed.export_job()).unwrap();
    assert_eq!((pm.width(), pm.height()), (w, h));
    ed.update(Msg::Undo);
    assert_eq!(ed.result_size(), full);
    ed.update(Msg::Redo);
    assert_eq!(ed.result_size(), (w, h));
    // Escape leaves it as it was.
    ed.update(Msg::Crop);
    ed.update(Msg::CropAspect(1.0));
    ed.on_key(WINDOW, KeyPress::Escape);
    assert!(ed.crop.is_none());
    assert_eq!(ed.result_size(), (w, h));
    ed.update(Msg::CropReset);
    assert_eq!(ed.result_size(), full);
}

#[test]
fn rotation_turns_the_picture_and_the_drawings() {
    let mut ed = editor(400, 200);
    ed.update(Msg::Tool(Tool::Rect));
    drag(&mut ed, (300.0, 250.0), (500.0, 400.0));
    let before = ed.scene.annots[0].clone();
    let size = ed.result_size();
    ed.update(Msg::Turn(Turn::Right));
    assert_eq!((ed.src.width(), ed.src.height()), (200, 400));
    assert_ne!(ed.result_size(), size);
    let Shape::Rect(a, _) = ed.scene.annots[0].shape else { panic!() };
    let Shape::Rect(a0, _) = before.shape else { panic!() };
    assert_eq!(a, (-a0.1, a0.0));
    ed.update(Msg::Turn(Turn::Left));
    assert_eq!(ed.scene.annots[0], before);
    assert_eq!((ed.src.width(), ed.src.height()), (400, 200));
    // Undo turns it back too.
    ed.update(Msg::Undo);
    assert_eq!((ed.src.width(), ed.src.height()), (200, 400));
    ed.update(Msg::Undo);
    assert_eq!((ed.src.width(), ed.src.height()), (400, 200));
    assert_eq!(ed.result_size(), size);
}

#[test]
fn more_colors_reach_tools_background_and_gradient() {
    let mut ed = editor(400, 250);
    ed.update(Msg::Tool(Tool::Pen));
    ed.update(Msg::PickOpen(Target::Tool(Slot::Color)));
    ed.update(Msg::PickHex("#123456".into()));
    assert_eq!(ed.tools.get(Tool::Pen).color, [0x12, 0x34, 0x56, 255]);
    // Dragging on the square.
    ed.update(Msg::PickArea(Area::Square, Pointer { phase: PointerPhase::Down, x: 0.0, y: 0.0, w: 100.0, h: 100.0, button: 1, mods: 0 }));
    assert_eq!(ed.tools.get(Tool::Pen).color, [255, 255, 255, 255]);
    ed.update(Msg::PickArea(Area::Square, Pointer { phase: PointerPhase::Move, x: 50.0, y: 100.0, w: 100.0, h: 100.0, button: 0, mods: 0 }));
    assert_eq!(ed.tools.get(Tool::Pen).color, [0, 0, 0, 255]);
    ed.update(Msg::PickArea(Area::Square, Pointer { phase: PointerPhase::Up, x: 50.0, y: 100.0, w: 100.0, h: 100.0, button: 1, mods: 0 }));
    // Moving without the button changes nothing.
    ed.update(Msg::PickArea(Area::Square, Pointer { phase: PointerPhase::Move, x: 0.0, y: 0.0, w: 100.0, h: 100.0, button: 0, mods: 0 }));
    assert_eq!(ed.tools.get(Tool::Pen).color, [0, 0, 0, 255]);
    ed.update(Msg::PickOpen(Target::Solid));
    ed.update(Msg::PickHex("#ff8800".into()));
    assert_eq!(ed.frame.solid, [255, 0x88, 0, 255]);
    assert_eq!(ed.frame.mode, BgMode::Solid);
    ed.update(Msg::PickOpen(Target::Stop(1)));
    ed.update(Msg::PickHex("#00ff00".into()));
    assert_eq!(ed.frame.gradient.stops[1].1, [0, 255, 0, 255]);
    assert_eq!(ed.frame.mode, BgMode::Gradient);
    // Same button again: closed.
    ed.update(Msg::PickOpen(Target::Stop(1)));
    assert!(ed.picker.is_none());
}

#[test]
fn clear_removes_every_drawing_in_one_step() {
    let mut ed = editor(1280, 800);
    annotate(&mut ed);
    let n = ed.scene.annots.len();
    ed.update(Msg::Clear);
    assert!(ed.scene.annots.is_empty());
    ed.update(Msg::Undo);
    assert_eq!(ed.scene.annots.len(), n);
}

#[test]
fn a_flip_twice_changes_nothing() {
    let mut ed = editor(400, 200);
    ed.update(Msg::Tool(Tool::Arrow));
    drag(&mut ed, (300.0, 250.0), (500.0, 400.0));
    let before = ed.scene.annots[0].clone();
    let first = ed.src.clone();
    ed.update(Msg::Turn(Turn::FlipH));
    assert_ne!(ed.src.data(), first.data());
    let Shape::Arrow(a, _) = ed.scene.annots[0].shape else { panic!() };
    let Shape::Arrow(a0, _) = before.shape else { panic!() };
    assert_eq!(a, (-a0.0, a0.1));
    ed.update(Msg::Turn(Turn::FlipH));
    assert_eq!(ed.src.data(), first.data());
    assert_eq!(ed.scene.annots[0], before);
}

#[test]
fn the_crop_goes_around_with_the_picture() {
    let mut ed = editor(1000, 600);
    ed.update(Msg::Mode(BgMode::None));
    ed.scene.crop = Some(R::new(0.0, 0.0, 0.25, 0.5));
    assert_eq!(ed.result_size(), (250, 300));
    let corner = export::render(&ed.export_job()).unwrap();
    ed.update(Msg::Turn(Turn::Right));
    assert_eq!(ed.result_size(), (300, 250));
    // Its top left corner is now the top right one.
    let turned = export::render(&ed.export_job()).unwrap();
    assert_eq!(corner.pixel(3, 3), turned.pixel(299 - 3, 3));
    ed.update(Msg::Undo);
    assert_eq!(ed.result_size(), (250, 300));
}

#[test]
fn the_caret_moves_through_the_text() {
    let mut ed = editor(1280, 800);
    ed.update(Msg::Tool(Tool::Text));
    drag(&mut ed, (450.0, 350.0), (450.0, 350.0));
    let mut key = |k| {
        ed.on_key(WINDOW, k);
    };
    for c in ["á", "ñ", "o"] {
        key(KeyPress::Char(c.into()));
    }
    key(KeyPress::Left);
    key(KeyPress::Backspace);
    key(KeyPress::Char("¡".into()));
    let te = ed.text.as_ref().unwrap();
    assert_eq!((te.text.as_str(), te.caret), ("á¡o", 4));
}

#[test]
fn an_empty_window_only_opens_and_pastes() {
    crate::settings::install(Settings::builtin());
    let mut ed = Editor::nothing(&Settings::builtin());
    ed.update(Msg::Tool(Tool::Arrow));
    drag(&mut ed, (300.0, 250.0), (500.0, 400.0));
    assert!(ed.scene.annots.is_empty() && !ed.dirty);
    assert!(!ed.update(Msg::Copy).iter().any(|e| matches!(e, crate::ui::Effect::Copy(_))) && !ed.busy);
    let fx = ed.update(Msg::Close);
    assert!(ed.confirm.is_none() && fx.iter().any(|e| matches!(e, crate::ui::Effect::Quit)));
    // A picture dropped on it is edited.
    let img = std::sync::Arc::new(sample(300, 200));
    ed.confirm = Some(Next::Show(super::app::Picture { path: "/tmp/a.png".into(), img }));
    ed.update(Msg::Discard);
    assert!(!ed.empty && ed.result_size().0 >= 300);
}

/// Settings → Animations reaches the editors, which are processes of their own.
#[test]
fn the_animation_settings_reach_the_editors() {
    use crate::settings::Val;
    use crate::ui::transition::{motion, Motion};
    let asked = |set: &[(&str, Val)]| {
        let mut s = Settings::builtin();
        for (key, v) in set {
            s.set(key, v.clone()).unwrap();
        }
        super::set_motion(&s);
        motion()
    };
    assert_eq!(asked(&[]), Motion::Full);
    assert_eq!(asked(&[("animations.reduced", Val::Bool(true))]), Motion::Reduced);
    assert_eq!(asked(&[("animations.enabled", Val::Bool(false))]), Motion::Off);
    assert_eq!(asked(&[]), Motion::Full);
}
