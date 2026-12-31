use super::super::element::{Color, Edges, Element, Fill, Radius, Shadow, Style};
use super::super::shape::{Drawn, Look, Outline, Px, Through, Under};
use super::super::{self as ui, Side};
use super::*;

const W: usize = 640;
const H: usize = 400;

/// Something like a photograph: big soft shapes, small hard ones, and noise.
fn picture(seed: u32) -> Vec<u32> {
    let mut n = seed | 1;
    let mut dice = move || {
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        n
    };
    let spots: Vec<[f32; 6]> = (0..24).map(|_| std::array::from_fn(|i| (dice() % 1000) as f32 / 1000.0 * [W as f32, H as f32, 70.0, 255.0, 255.0, 255.0][i])).collect();
    let grain: Vec<u32> = (0..W * H).map(|_| dice() % 9).collect();
    (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as f32, (i / W) as f32);
            let mut c = [30.0 + y * 0.3, 60.0 + x * 0.2, 90.0];
            for s in &spots {
                if (x - s[0]).hypot(y - s[1]) < s[2] {
                    c = [s[3], s[4], s[5]];
                }
            }
            let c = c.map(|v| (v + grain[i] as f32).clamp(0.0, 255.0) as u8);
            u32::from_le_bytes([c[0], c[1], c[2], 255])
        })
        .collect()
}
fn recipe(light: bool) -> Recipe {
    Recipe { light, ..Recipe::default() }
}
fn over_a(seed: u32, light: bool) -> Behind {
    Behind::of(&picture(seed), (W, H), (0, 0), 1.25, &recipe(light), None)
}

const BLACK: Color = Color::rgb(0, 0, 0);
fn pane(outline: Outline) -> Drawn {
    let shadow = Some(Shadow { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, color: Color::rgba(0, 0, 0, 80), inset: false });
    let look = Look { fill: BLACK, border: (0.0, BLACK), ring: (0.0, BLACK), shadow, rim: 13.75 };
    Drawn { outline, look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Through { behind: 7, ..Default::default() } }
}
fn hung(edge: Side, x0: f32, y0: f32, x1: f32, y1: f32) -> Outline {
    Outline { x0, y0, x1, y1, r: 24.0, joint: 20.0, edge, shelf: [0.0; 2] }
}
const ALL: Px = Px { x0: 0, y0: 0, x1: W as i32, y1: H as i32 };

fn draw(d: &Drawn, on: &Under, clip: Px, out: &mut [u32]) {
    d.paint_over(clip, on, |y, x, row| out[y as usize * W + x as usize..][..row.len()].copy_from_slice(row));
}
fn whole(d: &Drawn, on: &Under) -> Vec<u32> {
    let mut out = vec![0; W * H];
    draw(d, on, ALL, &mut out);
    out
}
fn on(b: &Behind) -> Under<'_> {
    Under { now: Some(b), scale: 1.25, rgba: true, ..Under::default() }
}

/// How much of the contrast of what is behind there is in the body.
fn let_through(px: &[u32], b: &Behind) -> f32 {
    let spread = |px: &[u32]| {
        let y: Vec<f32> = px.iter().map(|p| { let [r, g, b, _] = p.to_le_bytes().map(f32::from); 0.2126 * r + 0.7152 * g + 0.0722 * b }).collect();
        let mean = y.iter().sum::<f32>() / y.len() as f32;
        (y.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / y.len() as f32).sqrt()
    };
    spread(&b.deep) / spread(px)
}
/// The glass is clear: the light and the shapes of what is behind come through it, and through
/// a lens the lines of a page too. What it was before (a ceiling over all of it, and a frost
/// of 12) is still there for who asks for it.
#[test]
fn clear_glass_lets_through_what_is_behind() {
    let page: Vec<u32> = (0..W * H).map(|i| if i / W % 24 < 9 && i % W / 7 % 5 > 0 { 0xff30_2020 } else { 0xfff8_f8f8 }).collect();
    let night: Vec<u32> = page.iter().map(|p| if *p == 0xff30_2020 { 0xffd0_e0c0 } else { 0xff18_1410 }).collect();
    let frosted = |light| Recipe { depth: 0.6, frost: 12.0, ..recipe(light) };
    for light in [false, true] {
        for (what, px, least) in [("a picture", picture(7), 0.5), ("another", picture(91), 0.5), ("a page", page.clone(), 0.0), ("a terminal", night.clone(), 0.0)] {
            let of = |r: &Recipe| let_through(&px, &Behind::of(&px, (W, H), (0, 0), 1.25, r, None));
            let (lens, clear, before) = (of(&Recipe { depth: 1.0, frost: 0.0, ..recipe(light) }), of(&recipe(light)), of(&frosted(light)));
            assert!(lens >= 0.75, "{what}, light {light}: a lens {lens:.2}");
            assert!(clear >= least && clear < lens, "{what}, light {light}: {clear:.2}");
            // (Lines as thin as those are gone in both.)
            assert!(least == 0.0 || before < clear * 0.75, "{what}, light {light}: {clear:.2}, the frosted one {before:.2}");
        }
    }
}

/// There is no ceiling: what is bright stays bright and what is dark dark, a third of the way
/// to a gray and no more, and its color is stronger.
#[test]
fn what_is_bright_stays_bright() {
    for light in [false, true] {
        let of = |c: u32| {
            let b = Behind::of(&vec![c; W * H], (W, H), (0, 0), 1.25, &recipe(light), None);
            b.deep[200 * W + 300].to_le_bytes().map(i32::from)
        };
        let (white, black, blue) = (of(0xffff_ffff), of(0xff00_0000), of(0xffc0_7850));
        let y = |c: [i32; 4]| 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
        // (The dark one is deeper: over a light gray it has to be the darker of the two.)
        let (keeps, bright, hue) = if light { (171, 195.0, 112) } else { (150, 170.0, 105) };
        assert!((white[0] - black[0] - keeps).abs() <= 6, "light {light}: {white:?} {black:?}");
        assert!(y(white) > bright && y(black) < 90.0, "light {light}: {white:?} {black:?}");
        assert!(blue[2] - blue[0] >= hue, "light {light}: {blue:?}");
    }
}

/// The shell's own is clearer than the pane its smoke and its milk were measured on, and as
/// good for its ink: over white the dark one is still of a light ink, and over black the light
/// one is no gray in the middle. What is behind is seen more than through that one.
#[test]
fn the_shells_own_keeps_its_ink() {
    let own = crate::theme::skin::Surface::GLASS;
    let of = |v: u8, light, depth: f32| {
        let r = Recipe { depth, frost: own.blur, smoke: own.smoke, ..recipe(light) };
        Behind::of(&[u32::from_le_bytes([v, v, v, 255]); 64 * 64], (64, 64), (0, 0), 1.25, &r, None).deep[32 * 64 + 32] & 255
    };
    let (white, black) = (of(255, false, own.opacity), of(0, true, own.opacity));
    assert!(white <= 118, "white ink is under 4.5 on {white}");
    let ink = Color::hex(crate::theme::Palette::Glass.tones().text2.1);
    let ink = luminance(u32::from_le_bytes([ink.r, ink.g, ink.b, 255]));
    assert!(contrast(luminance(black * 0x01_0101), ink) >= 5.5, "{black}");
    for (light, a, b) in [(false, 40, 235), (true, 10, 235)] {
        let far = |depth| of(b, light, depth) - of(a, light, depth);
        assert!(far(own.opacity) > far(0.87), "{light}");
    }
}

/// Over a light wallpaper the ground is of all the pane: what is behind keeps its shape, with
/// no darker ring in it where it meets what is lighter.
#[test]
fn a_ground_draws_no_ring() {
    use super::ground::{Ground, Region, Under};
    const W: usize = 1280;
    let px: Vec<u32> = (0..W * 320).map(|i| if i % W < W / 2 { 0xffeb_ebeb } else { 0xff9e_9e9e }).collect();
    let own = crate::theme::skin::Surface::GLASS;
    let b = Behind::of(&px, (W, 320), (0, 0), 1.25, &Recipe { depth: own.opacity, frost: own.blur, smoke: own.smoke, ..recipe(false) }, None);
    let at = [0.0, 0.0, W as f32, 320.0];
    let pane = Region { key: 1, path: Vec::new(), rect: RectF::new(0.0, 0.0, at[2], at[3]), r: 20.0, out: at, apart: false, hangs: None };
    let under = Under(std::sync::Arc::new(Ground::of(&b, at, &pane, 1.25, true).expect("it is too light for its ink")), 256);
    let mut row = b.deep[160 * W..161 * W].to_vec();
    under.body(0, 160, &mut row);
    // (Of eight px each, for its grain.)
    let light = |x: usize| row[x..x + 8].iter().map(|p| (p >> 8 & 255) as f32).sum::<f32>() / 8.0;
    let dark: Vec<f32> = (W / 2 + 24..W - 60).step_by(8).map(light).collect();
    let (least, most) = dark.iter().fold((255.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(most - least <= 3.0, "{least} {most}");
    assert!(light(300) <= 94.0 && light(300) - most >= 18.0, "{} {most}", light(300));
}

/// What a pane painted apart goes for its ink is in all of it: over one color it is of one tone
/// from its hair of light on, in its rim too, and nobody lays it again on what is written there.
#[test]
fn a_pane_painted_apart_is_one_tone() {
    use super::ground::{Ground, Region, Under};
    let own = crate::theme::skin::Surface::GLASS;
    for v in [0xffff_ffffu32, 0xffe8_e8e8, 0xffd8_d8d8] {
        let b = Behind::of(&[v; W * H], (W, H), (0, 0), 1.25, &Recipe { depth: own.opacity, frost: own.blur, smoke: own.smoke, ..recipe(false) }, None);
        let d = pane(Outline { joint: 0.0, ..hung(Side::Top, 120.0, 80.0, 520.0, 320.0) });
        let at = [120.0, 80.0, 520.0, 320.0];
        let place = Region { key: 1, path: Vec::new(), rect: RectF::new(120.0, 80.0, 400.0, 240.0), r: 24.0, out: at, apart: true, hangs: None };
        let ground = Ground::of(&b, at, &place, 1.25, true).expect("it is too light for its ink");
        let under = ground.on(&b, 256, [b.at.0, b.at.1, b.at.0 + b.w as i32, b.at.1 + b.h as i32]).expect("a picture");
        assert!(under.id != b.id && (under.w, under.h, under.at) == (b.w, b.h, b.at));
        let px = whole(&d, &on(&under));
        // (Of four rows, for its grain; what is at its left is the hair of light and its curve.)
        let light = |x: usize| (198..202).map(|y| (px[y * W + x] >> 8 & 255) as f32).sum::<f32>() / 4.0;
        let all: Vec<f32> = (124..516).map(light).collect();
        let (least, most) = all.iter().fold((255.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(most - least <= 3.0 && most <= super::ground::ENDS.0 + 3.0, "{v:x}: from {least} to {most}");
        // The body is what `body` says of it, for the shades of what is written there.
        let mut row = b.deep[200 * W..201 * W].to_vec();
        Under(std::sync::Arc::new(ground), 256).body(0, 200, &mut row);
        assert!(row[200..400] == under.deep[200 * W + 200..200 * W + 400]);
    }
}

/// All that hangs in a bar goes as far for its ink, as long as it is: an island that gets shorter
/// is painted again at its ends and nowhere else.
#[test]
fn an_island_of_a_bar_keeps_its_ground() {
    use super::ground::{Ground, Region, Under};
    let px: Vec<u32> = (0..W * H).map(|i| if i % W < W / 3 { 0xffff_ffff } else { 0xffb0_b0b0 }).collect();
    let own = crate::theme::skin::Surface::GLASS;
    let b = Behind::of(&px, (W, H), (0, 0), 1.25, &Recipe { depth: own.opacity, frost: own.blur, smoke: own.smoke, ..recipe(false) }, None);
    let row = |x0: f32, x1: f32| {
        let at = [x0, -4096.0, x1, 55.0];
        let pane = Region { key: 1, path: Vec::new(), rect: RectF::new(x0, 0.0, x1 - x0, 55.0), r: 20.0, out: at, apart: false, hangs: Some(Side::Top) };
        let mut row = b.deep[20 * W..21 * W].to_vec();
        Under(std::sync::Arc::new(Ground::of(&b, at, &pane, 1.25, true).expect("one")), 256).body(0, 20, &mut row);
        row
    };
    let (long, short) = (row(100.0, 600.0), row(400.0, 560.0));
    assert!(long[430..530] == short[430..530] && long[430..530] != b.deep[20 * W + 430..20 * W + 530]);
}

/// Milky, light glass over what is dark is light enough for a dark ink, the second one too; what
/// is light behind it is as with none, and what is lighter behind it is lighter in it.
#[test]
fn a_milky_light_is_never_a_gray_in_the_middle() {
    let of = |v: u8, smoke| {
        let b = Behind::of(&[u32::from_le_bytes([v, v, v, 255]); 64 * 64], (64, 64), (0, 0), 1.25, &Recipe { smoke, ..recipe(true) }, None);
        b.deep[32 * 64 + 32] & 255
    };
    let seen: Vec<u32> = (0..=255).step_by(15).map(|v| of(v, 1.0)).collect();
    // (There is a grain in it.)
    assert!(seen.windows(2).all(|v| v[1] + 1 >= v[0]), "{seen:?}");
    let ink = Color::hex(crate::theme::Palette::Glass.tones().text2.1);
    let ink = luminance(u32::from_le_bytes([ink.r, ink.g, ink.b, 255]));
    assert!(contrast(luminance(seen[0] * 0x01_0101), ink) >= 5.5 && seen[0] < 206, "{seen:?}");
    for v in [225, 240, 255] {
        assert!(of(v, 1.0).abs_diff(of(v, 0.0)) <= 3, "{v}");
    }
    assert!(of(0, 0.0) < 90);
    // The dark one has none of it.
    let dark = |smoke: f32| Recipe { smoke, ..recipe(false) };
    let of = |r: &Recipe| Behind::of(&[0xff00_0000; 64 * 64], (64, 64), (0, 0), 1.25, r, None).deep[0] & 255;
    assert!(of(&dark(1.0)) <= of(&dark(0.0)));
}

/// The band: from inside, by the square of what is left of it, and the outer half is a
/// mirror. The body starts where it ends, without a step.
#[test]
fn a_rim_pulls_from_inside() {
    // A line 40 px inside of the lower edge, and nothing else.
    let line = |at: usize| -> Vec<u32> { (0..W * H).map(|i| if (at..at + 4).contains(&(i / W)) { 0xffff_ffff } else { 0xff10_1010 }).collect() };
    let d = pane(Outline { r: 24.0, joint: 0.0, ..hung(Side::Top, 100.0, 60.0, 500.0, 340.0) });
    let d = Drawn { look: Look { rim: 24.0, ..d.look }, ..d };
    let row = |px: &[u32], y: usize| luminance(px[y * W + 300]);
    let shown = |at: usize| {
        let b = Behind::of(&line(at), (W, H), (0, 0), 1.0, &Recipe { frost: 0.0, ..recipe(false) }, None);
        whole(&d, &Under { scale: 1.0, ..on(&b) })
    };
    // What is outside of it is not seen in it, nor is what is in the strip beside the outline.
    for at in [344, 330] {
        let px = shown(at);
        assert!((300..338).all(|y| row(&px, y) < 0.10), "{at}");
    }
    // What is 21 px inside (t = 12: 12 + 24 / 4 = 18, t = 6: 6 + 13.5) is there twice.
    let px = shown(340 - 20);
    let lit: Vec<usize> = (300..338).filter(|y| row(&px, *y) > 0.14).collect();
    assert!(lit.contains(&(340 - 16)) && lit.iter().any(|y| *y >= 340 - 8), "{lit:?}");
}

/// What is written on a pane, and the pieces of glass that are on it, are painted for what is
/// behind them: with another picture there, painting again only where it changed leaves what
/// painting all of it does. And nothing else is painted.
#[test]
fn what_is_on_a_pane_follows_what_is_behind_it() {
    use super::super::damage::Damage;
    use super::super::layout::{Ctx, Layouter};
    use super::super::paint::{looks_behind, Painter};
    use super::super::state::ViewState;
    use crate::theme::{self, ColorStyle, Palette, Theme};
    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
    theme::scoped_palette(Some(Palette::Glass));
    let piece = |name: &str| -> Element<()> {
        ui::row(vec![ui::text(name)]).with(|s| {
            s.fill(Fill::drop(Color::TRANSPARENT, 0.0));
            (s.radius, s.padding, s.width, s.height) = (Radius::all(16.0), Edges::all(12.0), Some(200.0), Some(48.0));
        })
    };
    let picture = ui::row(vec![]).with(|s| (s.width, s.height, s.background) = (Some(60.0), Some(60.0), Some(Color::rgb(255, 0, 0))));
    let tree: Element<()> = ui::column(vec![piece("Caffeine"), ui::text("First song"), picture, piece("Game"), ui::text("Do not disturb")]).spacing(24.0);
    let wall = |split: usize| {
        let px: Vec<u32> = (0..W * H).map(|i| if i / W >= split { 0xfff4_f4f4 } else { 0xff24_1c18 }).collect();
        std::sync::Arc::new(Behind::of(&px, (W, H), (0, 0), 1.0, &recipe(false), None))
    };
    let (was, is) = (wall(H), wall(190));
    let mut cx = Ctx::default();
    let over = |b: &std::sync::Arc<Behind>| Some(super::On { behind: b.clone(), at: (0, 0), scale: 1.0, clear: false, ground: None });
    let (vs, fresh) = (ViewState::default(), ViewState::default());
    let all = ui::layout::RectF::new(0.0, 0.0, W as f32, H as f32);
    let n = Layouter::new(&mut cx, &vs).layout(&tree, W as f32, H as f32);
    let paint = |cx: &mut Ctx, vs: &ViewState, pm: &mut tiny_skia::Pixmap, rects: &[ui::layout::RectF]| {
        for r in rects {
            let mut mask = tiny_skia::Mask::new(W as u32, H as u32).unwrap();
            for y in r.y as usize..r.bottom() as usize {
                pm.data_mut()[(y * W + r.x as usize) * 4..(y * W + r.right() as usize) * 4].fill(0);
                mask.data_mut()[y * W + r.x as usize..y * W + r.right() as usize].fill(255);
            }
            Painter::new(cx, vs).paint_damage(&tree, &n, pm, (0.0, 0.0), &mask, *r);
        }
    };
    let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
    cx.on = over(&was);
    paint(&mut cx, &vs, &mut pm, &[all]);
    let before = pm.clone();
    cx.on = over(&is);
    let news: Vec<_> = was.cells().changes(is.cells(), [0, 0, W as i32, H as i32]).into_iter().map(|[a, b, c, d]| ui::layout::RectF::new(a as f32, b as f32, (c - a) as f32, (d - b) as f32)).collect();
    let mut looks = Vec::new();
    looks_behind(&tree, &n, &mut looks);
    assert_eq!(looks.len(), 6, "the picture does not look behind");
    looks.retain(|r| news.iter().any(|n| r.intersect(n).is_some()));
    let mut damage = Damage::default();
    damage.only(&looks, all);
    assert!(damage.rects.iter().all(|r| r.y > 100.0), "the first ones are as they were: {:?}", damage.rects);
    paint(&mut cx, &vs, &mut pm, &damage.rects);
    // Their ink is on its way to the other one, and gets there.
    assert!(vs.inks.borrow().fades());
    std::thread::sleep(super::ink::FADE);
    damage.only(&vs.inks.borrow_mut().fading(std::time::Instant::now()), all);
    paint(&mut cx, &vs, &mut pm, &damage.rects);
    assert!(!vs.inks.borrow().fades());
    let mut made = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
    paint(&mut cx, &fresh, &mut made, &[all]);
    let other = (0..W * H).filter(|i| pm.pixels()[*i] != made.pixels()[*i]).count();
    assert_eq!(other, 0, "px that are not the ones of the new picture");
    assert!(before != pm);
    theme::scoped_palette(None);
    theme::scoped(None);
}

/// A list that opens over a light in the middle, a bit darker at its top than at its end: all of
/// its rows are of one ink in every frame, each painted by itself (as it comes) or all at once,
/// also when a better picture of what is behind comes while it is open; and all of them read.
#[test]
fn a_list_has_one_ink_from_its_first_frame() {
    use super::super::layout::{Ctx, Layouter};
    use super::super::paint::{without_ink, Painter};
    use super::super::state::ViewState;
    use crate::theme::{self, ColorStyle, Palette, Theme};
    theme::scoped_palette(Some(Palette::Glass));
    const ROWS: usize = 7;
    for (light, t) in [(false, Theme::Dark), (true, Theme::Light)] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        let ink = theme::palette().tones().text;
        let ink = Color::hex(if light { ink.1 } else { ink.0 });
        let one = |i: usize| -> Element<()> {
            ui::row(vec![ui::text(["Web Browser", "Music", "Calendar", "Messages", "Calculator", "kitty", "Files"][i])]).with(|s| {
                (s.height, s.padding, s.color) = (Some(44.0), Edges::vh(0.0, 14.0), Some(ink));
                if i == 0 {
                    s.fill(Fill::drop(theme::notch_chosen(), 1.0));
                    s.radius = Radius::all(16.0);
                }
            })
        };
        let list = ui::column((0..ROWS).map(one).collect()).with(|s| {
            (s.width, s.padding, s.radius, s.rim) = (Some(420.0), Edges::all(20.0), Radius::all(28.0), 20.0);
            s.fill(Fill::glass(BLACK));
        });
        let tree: Element<()> = ui::overlay(vec![list.halign(ui::Align::Center).valign(ui::Align::Center)]);
        // The body goes from one side of the middle to the other.
        let paper = |from: f32, to: f32| {
            let px: Vec<u32> = (0..W * H).map(|i| { let v = (from + (to - from) * (i / W) as f32 / H as f32) as u32; 0xff00_0000 | v << 16 | v << 8 | v }).collect();
            std::sync::Arc::new(Behind::of(&px, (W, H), (0, 0), 1.0, &recipe(light), None))
        };
        let (first, then, other) = if light { (paper(20.0, 90.0), paper(24.0, 80.0), paper(0.0, 12.0)) } else { (paper(110.0, 200.0), paper(120.0, 190.0), paper(245.0, 240.0)) };
        let mut cx = Ctx::default();
        let vs = ViewState::default();
        let n = Layouter::new(&mut cx, &vs).layout(&tree, W as f32, H as f32);
        let mut sides = Vec::new();
        // One moment for each frame, 20 ms after the last one: all of its rows are of that one.
        let start = std::time::Instant::now();
        for frame in 0..24u32 {
            crate::ui::transition::set_now(Some(start + std::time::Duration::from_millis(20) * frame));
            let b = if frame < 4 { &first } else if frame < 12 { &then } else { &other };
            cx.on = Some(super::On { behind: b.clone(), at: (0, 0), scale: 1.0, clear: false, ground: None });
            let shot = |cx: &mut Ctx, apart: bool, bare: bool| {
                let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
                let mut root = || Painter::new(cx, &vs).paint_root(&tree, &n, &mut pm);
                if apart || bare { without_ink(root) } else { root() }
                for i in (0..ROWS).filter(|_| apart) {
                    // Over the body of the pane and its ground, as a row that comes on its own.
                    let (el, node) = (ui::child_at(ui::child_at(&tree, 0).unwrap(), i).unwrap(), &n.children[0].children[i]);
                    let mut row = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
                    let inh = cx.inherit();
                    let mut one = || Painter::new(cx, &vs).paint_layer(el, node, &inh, &[0, i as u32], &mut row, 0.0, 0.0);
                    if bare { without_ink(one) } else { one() }
                    pm.draw_pixmap(0, 0, row.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                }
                pm
            };
            // (As a picture of a transition it has the ink that is seen until that is over.)
            for apart in if frame < 12 { &[false, true][..] } else { &[false][..] } {
                let (with, bare) = (shot(&mut cx, *apart, false), shot(&mut cx, *apart, true));
                let y = |p: tiny_skia::PremultipliedColorU8| 0.2126 * f32::from(p.red()) + 0.7152 * f32::from(p.green()) + 0.0722 * f32::from(p.blue());
                let inks: Vec<(f32, f32)> = n.children[0].children.iter().map(|row| {
                    let r = row.rect;
                    let all = (r.y as usize..r.bottom() as usize).flat_map(|v| (r.x as usize..r.right() as usize).map(move |u| v * W + u));
                    all.map(|i| (y(with.pixels()[i]), y(bare.pixels()[i]))).max_by(|a, b| (a.0 - a.1).abs().total_cmp(&(b.0 - b.1).abs())).unwrap()
                }).collect();
                let (low, high) = inks.iter().fold((f32::MAX, f32::MIN), |(a, b), i| (a.min(i.0), b.max(i.0)));
                assert!(high - low <= 12.0, "{t:?}, frame {frame}, apart {apart}: rows of two inks {inks:?}");
                if frame < 12 || frame == 23 {
                    let lum = |v: f32| luminance(0xff00_0000 | (v as u32) << 16 | (v as u32) << 8 | v as u32);
                    for (i, (ink, under)) in inks.iter().enumerate() {
                        let reads = contrast(lum(*ink), lum(*under));
                        assert!(reads >= 4.4, "{t:?}, frame {frame}: row {i} {reads:.2}");
                    }
                    sides.push(high > 127.0);
                }
            }
        }
        crate::ui::transition::set_now(None);
        // It is the same one while what is behind is about the same, and the other one when it is not.
        assert!(sides[..24].iter().all(|s| *s == sides[0]) && sides[24..].iter().all(|s| *s != sides[0]), "{t:?} {sides:?}");
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// A word on the accent is the same in a picture of its own, as it goes from a view to the next,
/// as with all the rest: it was painted as one on the pane, with the glow it would need there.
#[test]
fn a_word_on_the_accent_has_no_glow_on_its_way() {
    use super::super::layout::{Ctx, Layouter};
    use super::super::paint::Painter;
    use super::super::state::ViewState;
    use super::super::transition::Snapshot;
    use crate::theme::{self, ColorStyle, Palette, Theme};
    theme::scoped_palette(Some(Palette::Glass));
    for (light, t) in [(false, Theme::Dark), (true, Theme::Light)] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        let row: Element<()> = ui::row(vec![ui::text("Laboratorio").transition("word")]).with(|s| {
            (s.width, s.height, s.padding, s.radius) = (Some(300.0), Some(44.0), Edges::vh(0.0, 14.0), Radius::all(16.0));
            (s.color, s.raw_color) = (Some(theme::on_notch_accent()), true);
            s.fill(Fill::film(theme::notch_gel(), 1.0));
        });
        let tree: Element<()> = ui::overlay(vec![row.halign(ui::Align::Center).valign(ui::Align::Center)]);
        let paper = vec![if light { 0xfff0_f0f0 } else { 0xff10_1214 }; W * H];
        let b = std::sync::Arc::new(Behind::of(&paper, (W, H), (0, 0), 1.0, &recipe(light), None));
        let (mut cx, vs) = (Ctx::default(), ViewState::default());
        cx.on = Some(super::On { behind: b, at: (0, 0), scale: 1.0, clear: false, ground: None });
        let n = Layouter::new(&mut cx, &vs).layout(&tree, W as f32, H as f32);
        let mut whole = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
        Painter::new(&mut cx, &vs).paint_root(&tree, &n, &mut whole);
        let all = ui::Rect { x: 0, y: 0, w: W as u32, h: H as u32 };
        let parts = Snapshot::paint(&mut cx, &vs, &tree, &n, (0.0, 0.0), all, None);
        let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
        for l in parts.root.iter().chain(parts.parts.iter().filter_map(|p| p.layer.as_ref())) {
            pm.draw_pixmap(l.x, l.y, l.pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        assert_eq!(parts.parts.len(), 1);
        let far = whole.data().iter().zip(pm.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(far <= 3, "{t:?}: {far} levels from the one painted with the rest");
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// Ink on glass, over that: how much it has over the worst of what is right beside it.
fn reads(ink: Color, least: f32, ground: &[u32], w: usize) -> f32 {
    use super::super::text::{TextEngine, TextSpec};
    use super::super::element::{Ellipsize, Font, FontWeight};
    let h = ground.len() / w;
    let mut px: Vec<[u8; 4]> = ground.iter().map(|p| p.to_le_bytes()).collect();
    let spec = TextSpec { text: "Internal microphone", font: Font::Sans, size: 17.5, weight: FontWeight::Normal, wrap: false, ellipsize: Ellipsize::None };
    let mut text = TextEngine::default();
    let halo = text.halo(&spec, None, ink).unwrap();
    halo.lay(&mut halo::Sheet { px: &mut px, stride: w, clip: [0, 0, w as i32, h as i32], under: None, clear: false, ground: None }, (40, 30), &halo::Shade::of(ink, least, halo::Comes::Whole));
    let own = text.pixmap(&spec, None, ink, 0.0).unwrap();
    let (tw, th) = (own.pixmap.width() as i32, own.pixmap.height() as i32);
    let alpha = |x: i32, y: i32| if (0..tw).contains(&x) && (0..th).contains(&y) { own.pixmap.data()[((y * tw + x) * 4 + 3) as usize] } else { 0 };
    let mut worst = f32::MAX;
    for y in -1..=th {
        for x in -1..=tw {
            // Beside a letter, and with nothing of it.
            if alpha(x, y) == 0 && (-1..=1).any(|j| (-1..=1).any(|i| alpha(x + i, y + j) > 200)) {
                let p = u32::from_le_bytes(px[(30 + own.y + y) as usize * w + (40 + own.x + x) as usize]);
                worst = worst.min(contrast(luminance(p), crate::theme::luminance(ink) as f32));
            }
        }
    }
    worst
}
/// A text has what it takes over anything, light or dark, and where it had it nothing
/// changes under it.
#[test]
fn a_shade_makes_it_read() {
    let w = 320;
    let flat = |c: u32| vec![c; w * 90];
    let grounds: Vec<Vec<u32>> = [0xffff_ffff, 0xff00_0000, 0xffcc_ccca, 0xff80_8080, 0xff30_c0f0, 0xffb0_60e0, 0xff40_a040].map(flat).into_iter().chain((1..6).map(|s| picture(s * 131)[..].chunks(W).take(90).flat_map(|r| r[..w].to_vec()).collect())).collect();
    for (ink, least) in [(0xf1f4fa, halo::TEXT), (0xd3d9e5, halo::TEXT), (0xa8b0c2, halo::TEXT), (0x17191d, halo::TEXT), (0x333b4d, halo::TEXT), (0x475067, halo::TEXT), (0x60a5fa, halo::GLYPH), (0x2f6fe0, halo::GLYPH)] {
        for (i, g) in grounds.iter().enumerate() {
            let r = reads(Color::hex(ink), least, g, w);
            let must = if least == halo::TEXT { 4.5 } else { 3.0 };
            // (The one pixel that is the farthest from any other of a letter: at the end of a stroke.)
            assert!(r >= must * 0.9, "{ink:06x} over {i}: {r:.2}");
        }
    }
    // White on black asks for nothing, and black on white.
    for (ink, on) in [(0xffffff, 0xff20_1810u32), (0x000000, 0xffe0_f0f0)] {
        let mut px = vec![on.to_le_bytes(); w * 90];
        halo::pool(&mut halo::Sheet { px: &mut px, stride: w, clip: [0, 0, w as i32, 90], under: None, clear: false, ground: None }, [0, 0, w as i32, 90], 6.0, &halo::Shade::of(Color::hex(ink), halo::TEXT, halo::Comes::Whole));
        assert!(px.iter().all(|p| *p == on.to_le_bytes()));
    }
}
/// The shades of a row are all under its letters: the one of a name does not darken the
/// glyph that is beside it. And on ink there is none.
#[test]
fn a_shade_is_not_over_what_is_beside_it() {
    use crate::theme::{self, ColorStyle, Palette, Theme};
    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
    let of = |names: &[&str], glass: bool| {
        theme::scoped_palette(Some(if glass { Palette::Glass } else { Palette::Nosbar }));
        // As light as it can be with the ink of the dark.
        let wall = Behind::flat(0xff90_9090, (400, 100), (0, 0), &recipe(false), None);
        ui::over_glass(glass.then(|| (std::sync::Arc::new(wall), 1.0)));
        let e: Element<()> = ui::row(names.iter().map(|n| ui::text(*n)).collect()).with(|s| {
            s.fill(Fill::glass(Color::hex(0xd0d0d0)));
            (s.color, s.raw_color, s.font_size, s.padding) = (Some(Color::hex(0xffffff)), true, Some(24.0), Edges::all(30.0));
        });
        let pm = ui::render_pixmap(&ui::row(vec![e.expand(false)]), 400, 100, None).unwrap();
        ui::over_glass(None);
        theme::scoped_palette(None);
        pm
    };
    // Of the first letters: the ink, and what is right beside it.
    let count = |pm: &tiny_skia::Pixmap, is: &dyn Fn(u8) -> bool| (30..70).flat_map(|y| (30..52).map(move |x| (x, y))).filter(|(x, y)| is(pm.pixel(*x, *y).unwrap().green())).count();
    let (alone, two) = (of(&["HI"], true), of(&["HI", "HI", "HI"], true));
    let (a, b) = (count(&alone, &|v| v > 250), count(&two, &|v| v > 250));
    assert!(a > 40 && a == b, "ink: {a} alone, {b} beside others");
    assert!(count(&alone, &|v| v < 125) > 100, "there is a shade");
    let ink = of(&["HI"], false);
    assert_eq!(count(&ink, &|v| v < 0xcf), 0, "ink has none");
    theme::scoped(None);
}

/// On a layer that has nothing yet it is the shade that is asked for by what will be seen
/// through it.
#[test]
fn on_a_layer_the_shade_is_the_same() {
    let b = over_a(17, false);
    let (w, h) = (300usize, 80usize);
    let shade = halo::Shade::of(Color::hex(0xf1f4fa), halo::TEXT, halo::Comes::Whole);
    let lay = |px: &mut [[u8; 4]]| halo::pool(&mut halo::Sheet { px, stride: w, clip: [0, 0, w as i32, h as i32], under: Some((&b, (60, 90))), clear: false, ground: None }, [0, 0, w as i32, h as i32], 8.0, &shade);
    let deep = |i: usize| b.deep[(90 + i / w) * W + 60 + i % w];
    let mut whole: Vec<[u8; 4]> = (0..w * h).map(|i| deep(i).to_le_bytes()).collect();
    let mut layer = vec![[0u8; 4]; w * h];
    lay(&mut whole);
    lay(&mut layer);
    assert!(layer.iter().any(|p| p[3] > 40), "it has some");
    for i in 0..w * h {
        let p = over(deep(i), u32::from_le_bytes(layer[i])).to_le_bytes();
        assert!((0..3).all(|c| p[c].abs_diff(whole[i][c]) <= 2), "{i}: {p:?} {:?}", whole[i]);
    }
}

/// With 0.6 of its depth, or less, it is frosted, and that is what is written on it checked
/// against.
#[test]
fn no_pixel_of_a_frosted_body_passes_the_limit() {
    let gray = |v: u32| luminance(0xff00_0000 | v * 0x0001_0101);
    let (most, least) = (gray(0x46), gray(0xc6));
    let flat = |c: u32| vec![c | 0xff00_0000; W * H];
    let stripes = |a: u32, b: u32, n: usize| (0..W * H).map(|i| if (i % W / n + i / W / n) % 2 == 0 { a } else { b } | 0xff00_0000).collect::<Vec<u32>>();
    let mut all: Vec<Vec<u32>> = (1..9).map(|s| picture(s * 7919)).collect();
    all.extend([0, 0xff_ffff, 0xff, 0xff00, 0xff_0000, 0xffff, 0xff_ff00, 0xff_00ff, 0x80_8080].map(flat));
    all.extend([stripes(0xff, 0xff00, 40), stripes(0, 0xff_ffff, 64), stripes(0xff_0000, 0xffff, 90), stripes(0xff_00ff, 0xff00, 3)]);
    for (i, px) in all.iter().enumerate() {
        for depth in [0.6, 0.35] {
            for frost in [0.0, 6.0, 12.0] {
                let of = |light| Behind::of(px, (W, H), (0, 0), 1.25, &Recipe { depth, frost, ..recipe(light) }, None);
                let (dark, light) = (of(false), of(true));
                let hi = dark.deep.iter().map(|p| luminance(*p)).fold(0.0, f32::max);
                let lo = light.deep.iter().map(|p| luminance(*p)).fold(1.0, f32::min);
                assert!(hi <= most, "picture {i}, frost {frost}, depth {depth}: {hi} over {most}");
                assert!(lo >= least, "picture {i}, frost {frost}, depth {depth}: {lo} under {least}");
                if depth < 0.6 {
                    assert!(hi < most * 0.6 && lo > least + 0.15, "deeper: {hi} {lo}");
                }
            }
        }
    }
    for light in [false, true] {
        let sharp = Behind::of(&all[0], (W, H), (0, 0), 1.25, &Recipe { sharp: true, ..recipe(light) }, None);
        let l: Vec<f32> = sharp.deep.iter().map(|p| luminance(*p)).collect();
        assert!(l.iter().all(|l| if light { *l > 0.84 } else { *l < 0.016 }));
    }
}

/// It is not a gray veil: what is behind keeps its color, and its shapes.
#[test]
fn what_is_behind_is_still_seen() {
    let (red, blue) = (u32::from_le_bytes([200, 50, 40, 255]), u32::from_le_bytes([40, 80, 200, 255]));
    let px: Vec<u32> = (0..W * H).map(|i| if ((i % W) as f32 - 320.0).hypot((i / W) as f32 - 200.0) < 60.0 { red } else { blue }).collect();
    for light in [false, true] {
        let b = Behind::of(&px, (W, H), (0, 0), 1.25, &recipe(light), None);
        let at = |x: usize, y: usize| b.deep[y * W + x].to_le_bytes().map(i32::from);
        let (disc, sky) = (at(320, 200), at(40, 40));
        assert!(disc[0] > disc[2] + 25, "light {light}: {disc:?} is red");
        assert!(sky[2] > sky[0] + 25, "light {light}: {sky:?} is blue");
    }
}

/// What is past the corners of a well is worked out once for each row: every pixel is what it
/// is by itself, in a clip of one column.
#[test]
fn a_row_of_a_cut_is_its_pixels() {
    let (w, h) = (180usize, 90usize);
    let under: Vec<u32> = (0..w * h).map(|i| 0xff00_0000 | (i as u32).wrapping_mul(0x0001_3f07) & 0x00ff_ffff).collect();
    for (r, y1) in [(20.0, 72.4), (4.0, 40.0), (12.5, 24.0), (30.0, 88.6)] {
        for what in [Cut::Well([0, 0, 0, 38]), Cut::Well([255, 255, 255, 71]), Cut::Gel([96, 165, 250, 255])] {
            for (light, toward) in [(false, 1.0), (true, 1.0), (false, -1.0)] {
                let slab = Slab { x0: 3.0, y0: 2.6, x1: 171.4, y1, r, less: 0.0, rim: 0.0 };
                let mut whole = under.clone();
                cut(&mut Canvas { px: &mut whole, stride: w, at: (0, 0), clip: [0, 0, w as i32, h as i32] }, &slab, what, light, toward);
                let mut alone = under.clone();
                for x in 0..w as i32 {
                    cut(&mut Canvas { px: &mut alone, stride: w, at: (0, 0), clip: [x, 0, x + 1, h as i32] }, &slab, what, light, toward);
                }
                let apart = whole.iter().zip(&alone).filter(|(a, b)| a != b).count();
                assert_eq!(apart, 0, "r {r} {what:?} light {light}");
                assert!(whole != under);
            }
        }
    }
}

/// A body is a copy by place: a pane that moves is painted where it changes, and
/// it is the same picture.
#[test]
fn painted_in_parts_it_is_the_same() {
    let hole = |c| Some((hung(Side::Top, 250.0, 0.0, 390.0, 40.0), c));
    let swell = |d: Drawn, swell, glow| Drawn { through: Through { swell, glow, ..d.through }, ..d };
    let top = |a, b, c| pane(hung(Side::Top, a, 0.0, b, c));
    let floats = |x0, y0, x1, y1| pane(Outline { joint: 0.0, ..hung(Side::Top, x0, y0, x1, y1) });
    let shelf = |a, b| pane(Outline { shelf: [50.0, 0.0], ..hung(Side::Top, a, 0.0, b, 300.0) });
    let ways = [
        (top(200.0, 440.0, 60.0), top(180.37, 459.63, 91.9)),
        (top(100.0, 540.0, 300.0), top(110.5, 529.5, 250.25)),
        (Drawn { hole: hole(0.2), ..top(200.0, 440.0, 120.0) }, Drawn { hole: hole(0.7), ..top(190.0, 450.0, 130.0) }),
        (swell(top(150.0, 490.0, 200.0), 1.0, 0.8), swell(top(140.0, 500.0, 220.0), 0.6, 0.5)),
        (swell(top(150.0, 490.0, 200.0), 0.0, 0.1), swell(top(150.0, 490.0, 200.0), 0.0, 0.0)),
        (top(100.0, 540.0, 300.0), Drawn { lift: 0.4, ..top(100.0, 540.0, 300.0) }),
        (floats(100.0, 60.0, 500.0, 300.0), floats(96.4, 55.1, 504.0, 310.0)),
        (floats(100.0, 60.0, 180.0, 90.0), floats(120.0, 60.0, 200.0, 90.0)),
        (pane(hung(Side::Bottom, 100.0, 330.0, 540.0, 400.0)), pane(hung(Side::Bottom, 90.0, 318.5, 550.0, 400.0))),
        (pane(hung(Side::Left, 0.0, 80.0, 60.0, 300.0)), pane(hung(Side::Left, 0.0, 70.5, 82.25, 310.0))),
        (pane(hung(Side::Right, 560.0, 80.0, 640.0, 300.0)), pane(hung(Side::Right, 500.0, 70.5, 640.0, 310.0))),
        (pane(hung(Side::Top, 200.0, 55.0, 440.0, 200.0)), pane(hung(Side::Top, 190.0, 55.0, 450.0, 230.0))),
        (shelf(150.0, 500.0), shelf(140.0, 510.0)),
        (top(100.0, 400.0, 44.0), top(100.0, 430.5, 44.0)),
    ];
    for (light, sharp) in [(false, false), (true, false), (false, true)] {
        let b = Behind::of(&picture(99), (W, H), (0, 0), 1.25, &Recipe { sharp, ..recipe(light) }, None);
        let on = on(&b);
        for (i, (from, to)) in ways.iter().enumerate() {
            let (mut px, all) = (whole(from, &on), whole(to, &on));
            for r in from.dirty(to) {
                draw(to, &on, r.and(&ALL), &mut px);
            }
            let odd = px.iter().zip(&all).position(|(a, b)| a != b);
            assert!(odd.is_none(), "way {i}, light {light}: at {:?}, {:x?}", odd.map(|p| (p % W, p / W)), odd.map(|p| (px[p], all[p])));
            // And in parts of any size and place.
            let mut px = vec![0x1234_5678; W * H];
            let mut y = 0;
            while y < H as i32 {
                let tall = 1 + (y * 7 + i as i32) % 37;
                let mut x = 0;
                while x < W as i32 {
                    let wide = 1 + (x * 5 + y) % 91;
                    draw(to, &on, Px { x0: x, y0: y, x1: x + wide, y1: y + tall }.and(&ALL), &mut px);
                    x += wide;
                }
                y += tall;
            }
            let odd = px.iter().zip(&all).position(|(a, b)| a != b);
            assert!(odd.is_none(), "parts of {i}, light {light}: at {:?}, {:x?}", odd.map(|p| (p % W, p / W)), odd.map(|p| (px[p], all[p])));
            // Its surface has all of it.
            let r = to.bounds();
            let out = |i: usize| ((i % W) as i32) < r.x0 || (i % W) as i32 >= r.x1 || ((i / W) as i32) < r.y0 || (i / W) as i32 >= r.y1;
            assert!(all.iter().enumerate().all(|(i, p)| !out(i) || *p == 0), "{i}: more than {r:?}");
        }
    }
}

/// A page comes out of the notch of a bar at a side, on a busy machine: its second frame is far from
/// its first one, that was still in the notch. What there is past the edge it hangs from is of the
/// bar, however far back its arcs end (`held`): a strip of it was left there, over what the notch has.
#[test]
fn past_the_edge_it_hangs_from_there_is_nothing_of_it() {
    let b = over_a(23, false);
    for (side, at) in [(Side::Right, 560.0), (Side::Left, 80.0)] {
        // The notch, and what comes out of it: as deep and as long as that, `into` it.
        let isle = if side == Side::Right { hung(side, at, 150.0, W as f32, 260.0) } else { hung(side, 0.0, 150.0, at, 260.0) };
        let page = |deep: f32, long: f32, into: f32| {
            let (x0, x1) = if side == Side::Right { (at - deep + into, at + into) } else { (at - into, at - into + deep) };
            Drawn { on_bar: true, ..pane(held(hung(side, x0, 205.0 - long / 2.0, x1, 205.0 + long / 2.0), &[isle])) }
        };
        let first = page(40.0, 110.0, 30.0);
        for long in [112.0, 118.0, 130.0, 150.0, 200.0, 300.0] {
            let next = page(long, long, 0.0);
            let (mut px, all) = (whole(&first, &on(&b)), whole(&next, &on(&b)));
            for r in first.dirty(&next) {
                draw(&next, &on(&b), r.and(&ALL), &mut px);
            }
            assert!(px == all, "{side:?}, {long}: not the same as painted whole");
            let r = next.bounds();
            let out = |i: usize| ((i % W) as i32) < r.x0 || (i % W) as i32 >= r.x1;
            let left = all.iter().enumerate().filter(|(i, p)| out(*i) && **p != 0).count();
            assert_eq!(left, 0, "{side:?}, {long} long, shelf {:?}: px past where it hangs from", next.outline.shelf);
        }
    }
}

/// From one picture to another, and from ink: in between it is some of both.
/// Both of its rims and what is between them are in the same few columns.
#[test]
fn a_narrow_pane_is_whole_between_its_rims() {
    let b = over_a(5, false);
    let mut d = pane(Outline { x0: 101.0, y0: 40.0, x1: 191.0, y1: 340.0, r: 24.0, joint: 0.0, edge: Side::Top, shelf: [0.0; 2] });
    d.look.rim = 30.0;
    let all = whole(&d, &on(&b));
    let mut one = vec![0; W * H];
    for x in 90..200 {
        draw(&d, &on(&b), Px { x0: x, x1: x + 1, ..ALL }, &mut one);
    }
    for y in 80..300 {
        for x in 104..188 {
            let i = y * W + x;
            let far = all[i].to_le_bytes().iter().zip(one[i].to_le_bytes()).map(|(a, b)| a.abs_diff(b)).max();
            assert!(far <= Some(2), "{x} {y}: {:08x} {:08x}", all[i], one[i]);
        }
    }
}

#[test]
fn it_goes_from_what_it_showed() {
    let (a, b) = (over_a(5, false), over_a(77, false));
    let d = pane(hung(Side::Top, 100.0, 0.0, 540.0, 200.0));
    let one = |b: &Behind| whole(&d, &on(b));
    let (first, last) = (one(&a), one(&b));
    let at = |k: f32| whole(&Drawn { through: Through { was: Some((1, k)), ..d.through }, ..d }, &Under { was: Some(&a), ..on(&b) });
    assert!(at(0.0) == first && at(1.0) == last);
    let mid = at(0.5);
    let i = 100 * W + 300;
    for s in [0, 8, 16] {
        let c = |p: &[u32]| (p[i] >> s & 255) as i32;
        assert!((c(&mid) - (c(&first) + c(&last)) / 2).abs() <= 1);
    }
    // Out of ink.
    let ink = whole(&Drawn { through: Through { was: Some((0, 0.0)), ..d.through }, ..d }, &on(&b));
    assert_eq!(ink[i], 0xff00_0000);
}

/// The bar and what hangs from it are two surfaces: over each other they are one
/// body, with no line between them.
#[test]
fn no_seam_where_two_meet() {
    for light in [false, true] {
        let b = over_a(3, light);
        let island = pane(hung(Side::Top, 60.0, 0.0, 600.0, 55.0));
        let menu = pane(hung(Side::Top, 200.0, 55.0, 440.0, 300.0));
        let mates = [menu.outline];
        let bar = whole(&island, &Under { mates: &mates, ..on(&b) });
        let hangs = whole(&Drawn { on_bar: true, ..menu }, &on(&b));
        let both: Vec<u32> = bar.iter().zip(&hangs).map(|(a, b)| over(*a, *b)).collect();
        // As one shape.
        let slabs = [slab(&island.outline), slab(&menu.outline)];
        let shape = Shape { slabs: &slabs, wall: wall(&island.outline), joint: 20.0, hills: false };
        let mut one = vec![0; W * H];
        paint(&b, &shape, &Optics::of(13.75, 1.25, (0.0, 1.0)), &mut Canvas { px: &mut one, stride: W, at: (0, 0), clip: [0, 0, W as i32, H as i32] });
        for y in 0..80 {
            for x in 100..540 {
                let (p, q) = (both[y * W + x].to_le_bytes(), one[y * W + x].to_le_bytes());
                // Only the body: the shadows of the two lie over each other.
                if q[3] == 255 {
                    assert!((0..4).all(|c| p[c].abs_diff(q[c]) <= 2), "light {light}, {x},{y}: {p:?} {q:?}");
                }
            }
        }
    }
}

fn tree(fill: impl Fn(&mut Style)) -> Element<()> {
    let card = |r: f32| {
        ui::row(vec![ui::text("nosbar")]).with(|s| {
            s.background = Some(Color::hex(0x24_2528));
            s.radius = Radius::all(r);
            s.padding = Edges::all(12.0);
        })
    };
    ui::column(vec![card(18.0), card(9.0)]).with(|s| {
        fill(s);
        s.radius = Radius { tl: 0.0, tr: 0.0, br: 24.0, bl: 24.0 };
        s.joint = 16.0;
        s.padding = Edges::all(20.0);
        s.margin = Edges { left: 40.0, right: 40.0, bottom: 40.0, top: 0.0 };
        s.shadows = vec![Shadow { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, color: Color::rgba(0, 0, 0, 90), inset: false }];
    })
}

/// Who does not choose the glass has the same bytes as before there was any; and
/// so does a pane that nobody knows what is behind.
#[test]
fn ink_is_what_it_was() {
    let ink = Color::hex(0x0c_0e13);
    let of = |fill: &dyn Fn(&mut Style)| ui::render_pixmap(&tree(fill), 320, 200, None).unwrap().data().to_vec();
    let was = of(&|s| s.background = Some(ink));
    assert!(was == of(&|s| s.fill(ink)));
    assert!(was == of(&|s| s.fill(Fill::glass(ink))));
    let d = Drawn { look: Look { rim: 0.0, ..pane(Outline::default()).look }, through: Through::default(), ..pane(hung(Side::Top, 100.0, 0.0, 500.0, 200.0)) };
    let b = over_a(1, false);
    let mut plain = vec![0; W * H];
    d.paint(ALL, |y, x, row| plain[y as usize * W + x as usize..][..row.len()].copy_from_slice(row));
    assert!(plain == whole(&d, &on(&b)), "ink over a picture is ink");
}

/// A box over the blur of the compositor has less ink inside its rim, and one
/// with nothing to blur has all of it.
#[test]
fn over_a_blur_it_is_a_veil() {
    let d = pane(Outline { joint: 0.0, ..hung(Side::Top, 100.0, 100.0, 500.0, 300.0) });
    let alpha = |b: &Behind| {
        let px = whole(&d, &on(b));
        [px[200 * W + 300] >> 24, px[200 * W + 495] >> 24, px[20 * W + 20] >> 24]
    };
    let [body, rim, out] = alpha(&Behind::blurred(&recipe(false)));
    // The ink that keeps white behind it within `LIMIT`: 0.79.
    assert!((199..=204).contains(&body) && rim < 170 && out == 0, "{body} {rim} {out}");
    let plain = Behind::plain(0xffff_ffff, &Recipe { depth: 0.6, ..recipe(false) }, None);
    assert_eq!(alpha(&plain)[..2], [255, 255]);
    let px = whole(&d, &on(&plain));
    assert!(luminance(px[200 * W + 300]) <= 0.0612);
}

/// Pieces of a body for `Wl::blur_behind`: inside of it, and nearly all of it.
#[test]
fn what_is_blurred_is_inside_the_outline() {
    let o = hung(Side::Top, 125.0, 0.0, 500.0, 250.0);
    let parts = body_of(&o, 1.25);
    let s = slab(&o);
    for r in &parts {
        for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)] {
            assert!(s.field(x as f32 * 1.25, y as f32 * 1.25).d <= 0.5, "{r:?}");
        }
    }
    assert!(parts.iter().any(|r| (r.x1 - r.x0) >= 280) && parts.iter().any(|r| r.y1 >= 194));
}

/// What a pane costs: `scripts/dev/cargo-prueba test … glass::tests::bench -- --ignored --nocapture`.
#[test]
#[ignore = "it measures"]
fn bench() {
    let (w, h) = (2560usize, 1600usize);
    let px: Vec<u32> = (0..w * h).map(|i| 0xff00_0000 | (i as u32).wrapping_mul(2_654_435_761) >> 9).collect();
    let t = std::time::Instant::now();
    let b = Behind::of(&px, (w, h), (0, 0), 1.25, &recipe(false), None);
    println!("a wallpaper: {:.0} ms", t.elapsed().as_secs_f32() * 1e3);
    let time = |name: &str, f: &mut dyn FnMut()| {
        let mut all: Vec<f32> = (0..60).map(|_| {
            let t = std::time::Instant::now();
            f();
            t.elapsed().as_secs_f32() * 1e3
        }).collect();
        all.sort_by(f32::total_cmp);
        println!("{name}: median {:.2} ms, p95 {:.2}", all[30], all[57]);
    };
    let mut out = vec![0u32; w * h];
    let mut run = |name: &str, d: Drawn, next: Drawn| {
        let on = on(&b);
        let mut paint = |d: &Drawn, r: Px| d.paint_over(r, &on, |y, x, row| out[y as usize * w + x as usize..][..row.len()].copy_from_slice(row));
        let screen = Px { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
        time(&format!("{name}, whole"), &mut || paint(&d, d.bounds().and(&screen)));
        let parts = d.dirty(&next);
        time(&format!("{name}, a frame"), &mut || parts.iter().for_each(|r| paint(&next, r.and(&screen))));
    };
    let hang = |x0, y0, x1, y1| pane(Outline { r: 30.0, ..hung(Side::Top, x0, y0, x1, y1) });
    run("dashboard", hang(560.0, 0.0, 2000.0, 545.0), hang(557.0, 0.0, 2003.0, 551.0));
    run("menu", hang(1800.0, 55.0, 2240.0, 500.0), hang(1797.0, 55.0, 2243.0, 507.0));
    run("island", hang(-100.0, 0.0, 380.0, 55.0), hang(-100.0, 0.0, 384.0, 55.0));
}

/// A bar that is painted whole (another theme, another picture behind it): its
/// islands are one body, and none of them covers what another one says.
#[test]
fn every_island_keeps_what_is_on_it() {
    use super::super::element::{row, Element, Fill, Radius};
    use super::super::layout::{Ctx, Layouter};
    use super::super::paint::Painter;
    use super::super::state::ViewState;
    let red = Color::rgb(255, 0, 0);
    let island = || -> Element<()> {
        let says = row(vec![]).with(|s| (s.width, s.height, s.background) = (Some(40.0), Some(20.0), Some(red)));
        row(vec![says]).with(|s| {
            (s.width, s.height, s.joint, s.radius) = (Some(120.0), Some(40.0), 12.0, Radius::all(14.0));
            s.fill(Fill::glass(BLACK));
        })
    };
    let gap = || -> Element<()> { row(vec![]).with(|s| s.width = Some(60.0)) };
    let bar = row(vec![island(), gap(), island(), gap(), island()]);
    for light in [false, true] {
        let b = Behind::of(&picture(5), (W, H), (0, 0), 1.0, &recipe(light), None);
        let mut cx = Ctx { on: Some(super::On { behind: std::sync::Arc::new(b), at: (0, 0), scale: 1.0, clear: false, ground: None }), ..Ctx::default() };
        let vs = ViewState::default();
        let n = Layouter::new(&mut cx, &vs).layout(&bar, W as f32, H as f32);
        let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
        Painter::new(&mut cx, &vs).paint_root(&bar, &n, &mut pm);
        let px = |x: f32, y: f32| pm.pixel(x as u32, y as u32).unwrap();
        for i in [0, 2, 4] {
            let (own, says) = (n.children[i].rect, n.children[i].children[0].rect);
            let there = px(says.x + says.w / 2.0, says.y + says.h / 2.0);
            assert_eq!((there.red(), there.green(), there.blue()), (255, 0, 0), "the island {i} says nothing, light {light}");
            // And it has its own body around it.
            assert_eq!(px(own.right() - 20.0, own.y + own.h / 2.0).alpha(), 255, "{i}");
        }
        // The panes that are kept (`paint::Panes`) are the ones that were painted, also a part.
        for (x, y, w, h) in [(0, 0, W, H), (0, 0, W, H), (0, 0, W, H), (33, 7, 301, 190)] {
            let mut again = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
            Painter::new(&mut cx, &vs).paint_region(&bar, &n, &mut again, x as f32, y as f32);
            for j in 0..h {
                let (own, all) = (&again.pixels()[j * w..][..w], &pm.pixels()[(y + j) * W + x..][..w]);
                assert!(own == all, "light {light}, row {j} of {w}x{h}");
            }
        }
    }
}

/// The window of a bar ends some way past it, and what hangs from it has its own: beside
/// it there is one shadow and not two, with no step where that window ends.
#[test]
fn a_bar_leaves_the_shadow_of_a_menu_to_the_menu() {
    use super::super::element::{row, Element, Fill, Radius};
    use super::super::layout::{Ctx, Layouter};
    use super::super::paint::Painter;
    use super::super::state::ViewState;
    // As far as the window of the bar goes.
    const ENDS: usize = 80;
    let island: Element<()> = row(vec![]).with(|s| {
        (s.width, s.height, s.joint, s.radius, s.rim) = (Some(600.0), Some(55.0), 20.0, Radius::all(24.0), 13.75);
        s.fill(Fill::glass(BLACK));
    });
    let bar = row(vec![Element { halign: super::super::element::Align::Start, valign: super::super::element::Align::Start, ..island }]);
    for light in [false, true] {
        let b = std::sync::Arc::new(Behind::flat(0xffff_ffff, (W, H), (0, 0), &recipe(light), None));
        for deep in [3.0, 8.0, 20.0, 245.0] {
            let menu = Outline { r: 24f32.min(deep), joint: 20f32.min(deep), ..hung(Side::Top, 200.0, 55.0, 440.0, 55.0 + deep) };
            let mut cx = Ctx { on: Some(super::On { behind: b.clone(), at: (0, 0), scale: 1.25, clear: false, ground: None }), ..Ctx::default() };
            let vs = ViewState { mates: vec![menu.as_a_mate()], ..ViewState::default() };
            let n = Layouter::new(&mut cx, &vs).layout(&bar, W as f32, H as f32);
            let mut pm = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
            Painter::new(&mut cx, &vs).paint_root(&bar, &n, &mut pm);
            assert_eq!(n.children[0].rect, RectF::new(0.0, 0.0, 600.0, 55.0));
            let hangs = whole(&Drawn { on_bar: true, ..pane(menu) }, &on(&b));
            let its = |i: usize| if i / W < ENDS { u32::from_le_bytes(pm.data()[i * 4..][..4].try_into().unwrap()) } else { 0 };
            let both: Vec<u32> = (0..W * H).map(|i| over(over(0xffff_ffff, its(i)), hangs[i])).collect();
            let at = |x: usize, y: usize| (both[y * W + x] & 255) as i32;
            // Down beside the menu, and at the end of the window of the bar all along.
            for x in (170..194).chain(446..470) {
                let step = (ENDS - 6..ENDS + 6).map(|y| (at(x, y) - at(x, y + 1)).abs()).max().unwrap();
                assert!(step <= 6, "light {light}, {deep} deep, {x}: a step of {step}");
            }
            // And no line of its own where the menu begins and ends.
            for y in 64..ENDS {
                if deep < 9.0 {
                    let step = (150..490).map(|x| (at(x, y) - at(x + 1, y)).abs()).max().unwrap();
                    assert!(step <= 12, "light {light}, {deep} deep, row {y}: a tick of {step}");
                }
            }
        }
    }
}

/// A menu that goes back into a piece of a bar at a side, near the end of it and past it: on the
/// line where the two surfaces meet there is as much of one as of the other. Its arc went up
/// there on its own, as a thorn, for the bar had ended.
#[test]
fn a_menu_at_a_side_ends_with_its_piece() {
    let b = Behind::of(&vec![0xffff_ffff; W * H], (W, H), (0, 0), 1.25, &recipe(false), None);
    const EDGE: usize = 60;
    for right in [false, true] {
        let edge = if right { Side::Right } else { Side::Left };
        let x = |x: f32| if right { W as f32 - x } else { x };
        let of = |x0: f32, y0: f32, x1: f32, y1: f32| Outline { x0: x(x0).min(x(x1)), x1: x(x0).max(x(x1)), ..hung(edge, 0.0, y0, 0.0, y1) };
        let island = of(0.0, 120.0, EDGE as f32, 300.0);
        for (deep, y0, y1) in [(200.0, 60.0, 340.0), (200.0, 110.0, 290.0), (120.0, 124.0, 296.0), (60.0, 136.0, 284.0), (30.0, 122.0, 299.0), (12.0, 120.0, 300.0), (4.0, 150.0, 270.0), (200.0, 180.0, 240.0)] {
            let menu = of(EDGE as f32, y0, EDGE as f32 + deep, y1);
            let menu = Outline { r: menu.r.min(deep), joint: menu.joint.min(deep), ..menu };
            let bar = whole(&pane(island), &Under { mates: &[menu.as_a_mate()], ..on(&b) });
            let hangs = whole(&Drawn { on_bar: true, ..pane(held(menu, &[island])) }, &on(&b));
            let at = |px: &[u32], x: usize, y: usize| px[y * W + if right { W - 1 - x } else { x }] >> 24;
            let rows = |px: &[u32], x: usize| (20..H - 20).filter(|y| at(px, x, *y) > 200).fold((H, 0), |(a, b), y| (a.min(y), b.max(y)));
            let (its, own) = (rows(&bar, EDGE - 1), rows(&hangs, EDGE));
            // (Where the menu is all beside the piece, that one goes on past it.)
            let same = |a: usize, b: usize, inside: bool| a.abs_diff(b) <= 2 || inside;
            assert!(same(its.0, own.0, own.0 > its.0) && same(its.1, own.1, own.1 < its.1), "{edge:?}, {deep} deep, {y0} to {y1}: the bar has {its:?} and the menu {own:?}");
        }
        // Far from its ends there is nothing of it, however little of it is out: no line on the edge.
        for (deep, y0, y1) in [(20.0, 122.0, 299.0), (6.0, 122.0, 298.0), (2.25, 121.0, 299.0), (1.0, 120.5, 299.5), (0.5, 120.0, 300.0)] {
            let menu = of(EDGE as f32, y0, EDGE as f32 + deep, y1);
            let menu = Outline { r: menu.r.min(deep), joint: menu.joint.min(deep), ..menu };
            let hangs = whole(&Drawn { on_bar: true, ..pane(held(menu, &[island])) }, &on(&b));
            for (x, y) in (EDGE - 3..EDGE + 3).flat_map(|x| [(x, 60), (x, 80), (x, 350)]) {
                let a = hangs[y * W + if right { W - 1 - x } else { x }] >> 24;
                assert_eq!(a, 0, "{edge:?}, {deep} deep: something at {x}, {y}");
            }
        }
        // Far from both ends its arcs are whole; and with nothing known of the bar too.
        let menu = of(EDGE as f32, 180.0, 260.0, 240.0);
        assert_eq!(held(menu, &[island]).shelf, [0.0; 2]);
        assert_eq!(held(menu, &[]), menu);
    }
}

/// The same menu all the way back, by parts of a pixel: where its surface begins there is never more
/// of it than of the bar beside it, a tick of some pixels that came and went from a frame to the next.
#[test]
fn a_menu_goes_back_into_a_side_with_no_tick() {
    let b = Behind::of(&vec![0xffff_ffff; W * H], (W, H), (0, 0), 1.25, &recipe(false), None);
    const EDGE: usize = 60;
    let of = |x0: f32, y0: f32, x1: f32, y1: f32| hung(Side::Left, x0, y0, x1, y1);
    let island = of(0.0, 120.0, EDGE as f32, 300.0);
    let mut wrong = Vec::new();
    for i in 0..240 {
        // From far out and longer than the piece, to where it ends.
        let k = i as f32 / 240.0;
        let (deep, over) = (220.0 * (1.0 - k).powi(2) + 0.7, 70.0 * (1.0 - k).powi(3));
        let menu = of(EDGE as f32, 120.0 - over, EDGE as f32 + deep, 300.0 + over * 0.8);
        let menu = Outline { r: menu.r.min(deep), joint: menu.joint.min(deep), ..menu };
        let bar = whole(&pane(island), &Under { mates: &[menu.as_a_mate()], ..on(&b) });
        let hangs = whole(&Drawn { on_bar: true, ..pane(held(menu, &[island])) }, &on(&b));
        // How far up and down each column goes, to a part of a pixel.
        let ends = |px: &[u32], x: usize| {
            let a = |y: usize| f32::from((px[y * W + x] >> 24) as u8) / 255.0;
            let full: Vec<usize> = (20..H - 20).filter(|y| a(*y) > 0.97).collect();
            let (y0, y1) = (full.first().copied().unwrap_or(H / 2), full.last().copied().unwrap_or(H / 2));
            let more = |y: usize| { let v = a(y); if v > 0.5 { v } else { 0.0 } };
            (y0 as f32 - more(y0 - 1) - more(y0 - 2), y1 as f32 + more(y1 + 1) + more(y1 + 2))
        };
        let (its, own) = (ends(&bar, EDGE - 1), ends(&hangs, EDGE));
        let more = (its.0 - own.0).max(own.1 - its.1);
        // (The last three pixels of it are of the bar as much as of it.)
        if more > 1.0 && deep > 3.0 {
            wrong.push(format!("{i}: {deep:.1} deep, {over:.1} over: the bar {its:?}, the menu {own:?}, by {more:.1}, shelf {:?}", held(menu, &[island]).shelf));
        }
    }
    assert!(wrong.is_empty(), "{} of 240:\n{}", wrong.len(), wrong.join("\n"));
}

/// What has hardly come out of the bar has no arcs deeper than itself beside it.
#[test]
fn a_shallow_drop_has_small_arcs() {
    let b = Behind::of(&picture(3), (W, H), (0, 0), 1.25, &recipe(false), None);
    let island = pane(hung(Side::Top, 60.0, 0.0, 560.0, 60.0));
    let drop = Outline { joint: 6.0, r: 6.0, ..hung(Side::Top, 250.0, 60.0, 350.0, 66.0) };
    let mates = [island.outline, drop];
    let bar = whole(&island, &Under { mates: &mates, ..on(&b) });
    let body = |x: usize, y: usize| bar[y * W + x] >> 24 == 255;
    assert!(body(300, 62) && body(150, 58), "there is a body");
    for x in (230..250).chain(350..370) {
        assert!((67..90).all(|y| !body(x, y)), "{x}: a wing under a drop 6 deep");
    }
}

/// A menu that opens right after another is, until its own picture comes, over the one of that
/// menu, that may be at the other end of the bar: there is no ground in it, and no harm.
#[test]
fn a_pane_away_from_the_picture_has_no_ground() {
    use super::ground::{Ground, Region};
    let white = Behind::of(&[0xffff_ffff; W * H], (W, H), (2000, 60), 1.25, &Recipe { smoke: 0.0, ..recipe(false) }, None);
    let of = |x: f32, y: f32| {
        let rect = RectF::new(x, y, 300.0, 200.0);
        let pane = Region { key: 1, path: Vec::new(), rect, r: 20.0, out: [x, y, x + 300.0, y + 200.0], apart: false, hangs: None };
        Ground::of(&white, pane.out, &pane, 1.25, true).is_some()
    };
    assert!(of(2000.0, 60.0) && of(1800.0, 40.0), "over it, or some of it");
    for (x, y) in [(250.0, 60.0), (2000.0 + W as f32, 60.0), (2000.0, 60.0 + H as f32 + 900.0), (250.0, 1300.0)] {
        assert!(!of(x, y), "{x} {y}");
    }
}

/// What two themes share of a wallpaper is made once, and each has the same picture as if
/// it had been made for it alone.
#[test]
fn the_ground_of_a_wallpaper_is_the_same_for_every_theme() {
    let (px, size) = (picture(11), (W, H));
    // Clear, half way, and frosted.
    for depth in [1.0, 0.8, 0.6] {
        let all = [recipe(false), recipe(true), Recipe { tint: ([200, 40, 90], 0.5), ..recipe(true) }].map(|r| Recipe { depth, ..r });
        let mut ground = Ground::of(&px, size, (0, 0), 1.25, &all[0], None);
        for (i, r) in all.iter().enumerate() {
            assert!(ground.fits(r, size, 1.25));
            if i == 2 {
                // The ink was back meanwhile.
                ground.rest();
            }
            let (own, alone) = (ground.glass(r, Some(&|| Some(px.clone()))), Behind::of(&px, size, (0, 0), 1.25, r, None));
            assert!(own.deep == alone.deep && own.clear == alone.clear, "{r:?}");
            assert_eq!((own.room, own.levels, own.light), (alone.room, alone.levels, alone.light));
        }
        let more = Recipe { sharp: true, ..recipe(false) };
        assert!(!ground.fits(&more, size, 1.25) && !ground.fits(&all[0], size, 1.5) && !ground.fits(&all[0], (W, H - 4), 1.25));
        assert!(!ground.fits(&Recipe { frost: 30.0, ..all[0] }, size, 1.25));
        // What is busy is quieter the more frosted it is.
        assert!(!ground.fits(&Recipe { depth: depth - 0.3, ..all[0] }, size, 1.25) || depth <= 0.6);
    }
}

/// Two monitors get another wallpaper, one right after the other, and the bars are painted
/// again when there is news (`Engine::see_through`): whenever it looks, it never takes the
/// number of the second one without what goes with it.
#[test]
fn nobody_misses_the_wallpaper_of_the_second_monitor() {
    use std::sync::atomic::AtomicUsize;
    const TIMES: usize = 4000;
    let outputs = ["race-1", "race-2"];
    let (asked, over) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let ids = || outputs.map(|o| behind(o, "", Px::default()).map(|b| b.id));
    std::thread::scope(|s| {
        s.spawn(|| {
            for i in 1..=TIMES {
                while asked.load(Ordering::Acquire) < i {
                    std::hint::spin_loop();
                }
                for o in outputs {
                    put(o, None, Some(Arc::new(Behind::flat(i as u32, (4, 4), (0, 0), &recipe(false), None))));
                }
                over.store(i, Ordering::Release);
            }
        });
        let (mut was, mut painted) = (news(), ids());
        for i in 1..=TIMES {
            asked.store(i, Ordering::Release);
            loop {
                let done = over.load(Ordering::Acquire) == i;
                let is = news();
                if is.1 != was.1 {
                    painted = ids();
                }
                assert!(is.1 == was.1 || is.0 != was.0, "one that says it is no news");
                was = is;
                if done {
                    break;
                }
            }
            assert_eq!(painted, ids(), "round {i}");
        }
    });
    outputs.iter().for_each(|o| put(o, None, None));
}

/// What the shade of a text costs, once and each time that it is painted:
/// `scripts/dev/cargo-prueba test … glass::tests::bench_shades -- --ignored --nocapture`.
#[test]
#[ignore = "it measures"]
fn bench_shades() {
    use super::super::element::{Ellipsize, Font, FontWeight};
    use super::super::text::{TextEngine, TextSpec};
    let (w, h) = (600usize, 80usize);
    let ground: Vec<[u8; 4]> = (0..w * h).map(|i| { let v = (i % w / 8 * 37 % 256) as u8; [v, 255 - v, v / 2 + 90, 255] }).collect();
    let time = |n: u32, f: &mut dyn FnMut()| {
        let t = std::time::Instant::now();
        (0..n).for_each(|_| f());
        t.elapsed().as_secs_f32() * 1e6 / n as f32
    };
    for (what, text, size) in [("a name", "Internal microphone", 17.5), ("a line", "The quick brown fox jumps over the lazy dog, twice", 17.5), ("the clock", "12:48", 60.0)] {
        let spec = TextSpec { text, font: Font::Sans, size, weight: FontWeight::Normal, wrap: false, ellipsize: Ellipsize::None };
        let mut engine = TextEngine::default();
        let own = engine.pixmap(&spec, None, BLACK, 0.0).unwrap();
        let (pm, at) = (own.pixmap.clone(), (own.x, own.y));
        let once = time(200, &mut || drop(std::hint::black_box(Halo::of(&pm, at, size))));
        let halo = Halo::of(&pm, at, size);
        let shade = halo::Shade::of(Color::hex(0xf1f4fa), halo::TEXT, halo::Comes::Whole);
        let mut px = ground.clone();
        let copy = time(400, &mut || px.copy_from_slice(&ground));
        let each = time(400, &mut || {
            px.copy_from_slice(&ground);
            halo.lay(&mut halo::Sheet { px: &mut px, stride: w, clip: [0, 0, w as i32, h as i32], under: None, clear: false, ground: None }, (20, 10), &shade);
        });
        println!("{what}, {}x{}: made {once:.1} us, laid {:.1} us", halo.w, halo.h, each - copy);
    }
}

/// A white window ends under a pane, along its edge: in the band the red and the blue of it are
/// seen some px from the green, and that was an orange line as long as the pane. Now no color of
/// the band is told from a gray by more than a hint, dark or light, along an edge or in a corner.
#[test]
fn the_end_of_a_window_draws_no_orange_line() {
    let tint = |p: u32| [(0, 8), (8, 16), (0, 16)].map(|(a, b)| ((p >> a & 255) as i32 - (p >> b & 255) as i32).abs()).into_iter().max().unwrap();
    for light in [false, true] {
        let mut most = 0;
        // Wherever it ends, below or at its right.
        for (at, down) in (300..344).step_by(3).flat_map(|at| [(at, true), (at + 160, false)]) {
            let px: Vec<u32> = (0..W * H).map(|i| if (if down { i / W } else { i % W }) >= at { 0xffff_ffff } else { 0xff0c_0c0c }).collect();
            let b = Behind::of(&px, (W, H), (0, 0), 1.25, &recipe(light), None);
            let d = pane(Outline { r: 30.0, joint: 0.0, ..hung(Side::Top, 100.0, 60.0, 500.0, 340.0) });
            let d = Drawn { look: Look { rim: 24.0, ..d.look }, ..d };
            let px = whole(&d, &on(&b));
            // (Not its hair of light, nor its shadow.)
            most = most.max((64..336).flat_map(|y| (104..496).map(move |x| (x, y))).map(|(x, y)| tint(px[y * W + x])).max().unwrap());
        }
        assert!(most <= 20, "light {light}: {most}");
    }
}
