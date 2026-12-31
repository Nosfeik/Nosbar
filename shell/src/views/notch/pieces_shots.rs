//! The gallery: every piece of the menus in every state, to look at beside the
//! design. Changes the global accent: run alone,
//! `scripts/dev/cargo-prueba test --profile prueba --lib pieces_shots -- --ignored --test-threads 1`
//! writes `target/visual/pieces/` (or the folder of `NOSBAR_SHOTS`), dark and
//! light, with a rose, a yellow and a grey accent, and the palette Midnight.

use super::super::Msg;
use super::kit as k;
use super::pieces::{self as p, size, Cell, Is, Level, Notice, Over, Track};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, scale::Scale, Align, Color, Edges, Element, FontWeight, Radius};
use k::{g, ic};
use super::super::pildora::widgets::GEAR;

/// A pink, a yellow and a grey.
const ACCENTS: [(&str, (u32, u32)); 3] = [("rosa", (0xf75e7d, 0xd11f42)), ("amarillo", (0xf7cf5a, 0x946500)), ("pizarra", (0x9cabc0, 0x56657c))];

fn nothing() -> Msg {
    Msg::Close("gallery")
}

/// How a piece is caught: the pointer on it, the button down, or the keyboard.
#[derive(Clone, Copy, PartialEq)]
enum Pose {
    Hover,
    Press,
    Keys,
}

fn posed(mut e: Element<Msg>, pose: Pose) -> Element<Msg> {
    if pose == Pose::Keys {
        crate::views::focus::light(&mut e, &[], k::accent(), k::text(), k::pane());
        return e;
    }
    let mut on = e.hover.take();
    if pose == Pose::Press {
        on = e.pressed.take();
    }
    if let Some(s) = on {
        if s.background.is_some() {
            e.style.background = s.background;
        }
        if s.color.is_some() {
            (e.style.color, e.style.raw_color) = (s.color, s.raw_color);
        }
        if !s.shadows.is_empty() {
            e.style.shadows = s.shadows;
        }
    }
    e
}

fn said(what: &str, e: Element<Msg>) -> Element<Msg> {
    let what = p::dimmed(k::label(what, size::SMALL, FontWeight::Normal)).halign(Align::Center);
    ui::column(vec![ui::column(vec![e.halign(Align::Center)]), what]).spacing(6.0)
}
fn wide(w: f32, e: Element<Msg>) -> Element<Msg> {
    ui::row(vec![e.expand(true)]).with(|s| s.width = Some(w))
}
fn states(of: impl Fn(Is) -> Element<Msg>) -> Vec<Element<Msg>> {
    vec![
        said("reposo", of(Is::Plain)),
        said("puntero", posed(of(Is::Plain), Pose::Hover)),
        said("apretado", posed(of(Is::Plain), Pose::Press)),
        said("teclado", posed(of(Is::Plain), Pose::Keys)),
        said("principal", of(Is::Main)),
        said("prendido", of(Is::On(1.0))),
        said("elegido", of(Is::Chosen(1.0))),
        said("elegido, teclado", posed(of(Is::Chosen(1.0)), Pose::Keys)),
        said("no disponible", of(Is::Unable)),
    ]
}
fn line(all: Vec<Element<Msg>>) -> Element<Msg> {
    ui::row(all).spacing(14.0).halign(Align::Start)
}
fn part(title: &str, lines: Vec<Element<Msg>>) -> Element<Msg> {
    p::card(size::CARD_ROOMY, 12.0, std::iter::once(p::heading(title, None, vec![])).chain(lines).collect())
}

fn tabs(over: Over, text: bool, named: &[(&'static str, &str)], glide: &str) -> Element<Msg> {
    let all = named.iter().map(|(icon, name)| Cell { key: format!("{glide}-{name}"), icon: Some(icon), name: (*name).into(), msg: nothing() });
    p::cells(over, glide, Some(0), text, all.collect())
}

fn note(title: &str, when: &str, line: &str, actions: &[&str], n: usize) -> Notice {
    let face = ui::row(vec![k::glyph(g::CHECK, 22.0).with(|s| (s.color, s.raw_color) = (Some(Color::hex(0xffffff)), true)).expand(true)]).with(|s| {
        (s.width, s.height) = (Some(size::FACE), Some(size::FACE));
        (s.radius, s.background) = (Radius::all(size::FACE_R), Some(Color::hex(0x3d6fe0)));
    });
    Notice {
        actions: actions.iter().map(|a| p::named(Over::Card, Is::Plain, None, a, nothing())).collect(),
        more: (n > 1).then(|| p::counter(Over::Card, n, 0.0, nothing())),
        close: Some(p::close(nothing())),
        ..Notice::new(face, p::says(title, when, line, false))
    }
}

fn levels() -> Vec<Element<Msg>> {
    const W: f32 = 285.0;
    const MUTES: Track = Track::button().reads(p::READS);
    const LIGHT: Track = Track::new().reads(p::READS);
    const NAMED: Track = Track::new().head(86.0).reads(p::READS);
    let volume = |v: f32, says: &'static str, silent: bool| Level {
        icon: Some(p::level_icon(if silent { g::SPEAKER_X } else { g::SPEAKER })),
        value: Some(v),
        says,
        silent,
        ..Level::new(MUTES)
    };
    let light = |v: f32, says: &'static str| Level { icon: Some(p::level_icon(g::SUN)), value: Some(v), says, ..Level::new(LIGHT) };
    let peak = |v: Option<f32>, says: &'static str| Level { name: "Pico", value: v, says, inside: true, ..Level::new(NAMED) };
    let of = |f, all: Vec<(&str, Level)>| line(all.into_iter().map(|(t, l)| said(t, wide(W, p::level_of(f, l)))).collect());
    let mut out = Vec::new();
    for f in [p::Face::Fill, p::Face::Line] {
        out.push(of(f, vec![("62", volume(0.62, "", false)), ("62, con número", volume(0.62, "62", false)), ("en silencio", volume(0.62, "62", true)), ("0", volume(0.0, "0", false))]));
        out.push(of(f, vec![("85", light(0.85, "85")), ("30", light(0.30, "30")), ("100", light(1.0, "100")), ("0", light(0.0, "0"))]));
        let loud = Level { loud: true, ..volume(1.0, "120", false) };
        const BARE: Track = Track::new().head(0.0).reads(p::READS);
        let bare = Level { value: Some(0.45), says: "45", over: Over::Window, ..Level::new(BARE) };
        out.push(of(f, vec![("con nombre", peak(Some(0.55), "80 W")), ("sin valor", peak(None, "–")), ("más de 100", loud), ("sin dibujo", bare)]));
        let loud = Level { loud: true, ..light(1.0, "120") };
        out.push(of(f, vec![("más de 100", loud)]));
        let keys = said("teclado", wide(W, posed(p::level_of(f, volume(0.4, "40", false)), Pose::Keys)));
        let keys_light = said("teclado", wide(W, posed(p::level_of(f, light(0.4, "40")), Pose::Keys)));
        let up = |v: f32, says: &'static str| said(says, p::standing_of(f, Level { icon: Some(p::level_icon(g::SPEAKER)), value: Some(v), says, ..Level::new(MUTES) }, 240.0));
        out.push(line(vec![keys, keys_light, up(0.84, "84"), up(0.2, "20"), up(1.0, "100"), up(0.06, "6"), up(0.0, "0")]));
    }
    out
}

pub(super) fn sheet() -> Element<Msg> {
    let color = |what: &str, c: Color| {
        said(&format!("{what} #{:02X}{:02X}{:02X}", c.r, c.g, c.b), ui::row(vec![]).with(|s| (s.width, s.height, s.radius, s.background) = (Some(120.0), Some(48.0), Radius::all(size::BOX_R), Some(c))))
    };
    let colors = vec![
        color("elegido", k::accent()), color("prendido", p::on_soft().0), color("prendido, puntero", p::on_soft().1), color("donde vas", k::common()), color("puntero", p::raised()), color("apretado", k::common_hover()),
        color("carta", k::pane()), color("renglón", p::row_over()), color("borde", k::line()), color("letra", k::text()), color("tenue", p::dim()), color("tenue sobre puntero", p::dim_raised()), color("puntos", p::dots()), color("peligro", p::danger()),
    ];
    let row = |is: Is, over| {
        let parts = vec![p::row_icon(g::LOCK), p::row_name("Bloquear"), p::row_aside(is, k::glyph(g::LOCK_SIMPLE, 17.0))];
        wide(230.0, p::row(over, is, size::MAIN, parts, nothing()))
    };
    let rows = |over| {
        let one = |is| row(is, over);
        let hover = |is, pose| {
            let e = p::row(over, is, size::MAIN, vec![p::row_icon(g::LOCK), p::row_name("Bloquear")], nothing());
            wide(230.0, posed(e, pose))
        };
        line(vec![said("reposo", one(Is::Plain)), said("reposo, con canal", one(Is::Here(0.0))), said("puntero", hover(Is::Plain, Pose::Hover)), said("donde vas", one(Is::Here(1.0))), said("elegido", one(Is::Chosen(1.0))), said("teclado", hover(Is::Plain, Pose::Keys)), said("no disponible", one(Is::Unable))])
    };
    let task = |is: Is| {
        let name = p::boxed(Over::Card, is, size::TILE, vec![p::row_name("Cambiar los menús flotantes")], nothing());
        let rest = [ic::PALETTE, g::TRASH].map(|i| p::cell(Over::Card, is, size::TILE, i, nothing()));
        wide(420.0, p::joined(is.filled(), std::iter::once(name).chain(rest).collect()))
    };
    let network = |over, is: Is| {
        let row = p::row(over, is, size::LEAST, vec![p::row_icon(g::WIFI), p::row_name("Casa")], nothing());
        wide(314.0, p::joined(is.filled(), vec![row, p::arrow(over, is, size::LEAST, 0.0, nothing())]))
    };
    let tile = |is, name: Option<&str>| wide(if name.is_some() { 141.0 } else { 74.0 }, p::tile(is, g::WIFI, name, nothing()));
    let tiles = |name: Option<&str>| {
        let bare = |pose| wide(if name.is_some() { 141.0 } else { 74.0 }, posed(p::tile(Is::Plain, g::WIFI, name, nothing()), pose));
        line(vec![
            said("prendida", tile(Is::On(1.0), name)), said("a medias", tile(Is::On(0.6), name)), said("apagada", tile(Is::Plain, name)), said("puntero", bare(Pose::Hover)),
            said("apretada", bare(Pose::Press)), said("teclado", bare(Pose::Keys)), said("no disponible", tile(Is::Unable, name)),
        ])
    };
    let switch = |over, on, able, pose: Option<Pose>| {
        let e = p::switched(over, size::TILE, &format!("gallery/switch-{on}"), "Overdrive", on, able, nothing());
        wide(184.0, if let Some(pose) = pose { posed(e, pose) } else { e })
    };
    let switches = |over| {
        line(vec![
            said("prendido", switch(over, true, true, None)), said("apagado", switch(over, false, true, None)), said("puntero", switch(over, false, true, Some(Pose::Hover))),
            said("teclado", switch(over, false, true, Some(Pose::Keys))), said("no disponible", switch(over, false, false, None)),
        ])
    };
    // On glass they are on the window they are in.
    let black = (!theme::is_glass()).then(k::bg);
    let on_black = |e: Element<Msg>| ui::column(vec![e]).with(|s| (s.background, s.padding, s.radius) = (black, Edges::all(size::AIR), Radius::all(size::CARD_R)));
    let times = [(g::MOON, "Oscuro"), (g::SUN, "Claro"), (g::MONITOR, "Automático")];
    let pages = [(g::DESKTOP, "Inicio"), (g::IMAGE, "Fondos"), (g::CPU, "Sistema"), (g::FAN, "Ventiladores"), (g::CHECK, "Tareas"), (GEAR, "Ajustes")];
    let shown = note("Captura copiada", "ahora", "829 × 1019 · Screenshots", &["Editar", "Carpeta"], 4);
    let rest = note("dGPU suspendida", "3 min", "RTX 4060", &[], 93);
    let toast = note("Pagar la renta", "ahora", "Hoy a las 9:00", &["Posponer", "Descartar"], 1);
    let keyed = |e: Element<Msg>| posed(e, Pose::Keys);
    let ground = |c: &str| if c.is_empty() { None } else { Some(g::PLUS) };
    let parts = vec![
        part("Colores", vec![line(colors)]),
        part("Botón de dibujo", vec![line(states(|is| p::button(Over::Card, is, g::X, nothing()))), on_black(line(states(|is| p::button(Over::Window, is, GEAR, nothing()))))]),
        part("Botón con nombre", vec![
            line(states(|is| p::named(Over::Card, is, ground(""), "Editar", nothing()))),
            line(vec![
                said("con dibujo", p::named(Over::Card, Is::Plain, Some(ic::CLEAR_ALL), "Limpiar", nothing())),
                said("abre un grupo", p::counter(Over::Card, 93, 0.0, nothing())),
                said("abierto", p::counter(Over::Card, 4, 1.0, nothing())),
                said("termina", p::ending(p::named(Over::Card, Is::Main, None, "Terminar", nothing()))),
                said("secundario", p::lesser(Over::Card, g::PREV, nothing())),
                said("el principal", p::button(Over::Card, Is::Main, g::PAUSE, nothing()).with(|s| s.width = Some(70.0))),
            ]),
        ]),
        part("Loseta", vec![tiles(Some("Casa 5G")), tiles(None)]),
        part("Renglón con palanca", vec![switches(Over::Card), on_black(switches(Over::Window))]),
        part("Pestañas y segmentos", vec![
            on_black(wide(480.0, tabs(Over::Window, false, &pages, "gallery/tabs"))),
            line(vec![wide(376.0, tabs(Over::Card, true, &times, "gallery/named")), wide(224.0, tabs(Over::Card, false, &times, "gallery/bare"))]),
        ]),
        part("Slider", levels()),
        part("Aviso", vec![
            line(vec![said("reposo", wide(560.0, p::notice(rest, nothing()))), said("puntero", wide(560.0, p::notice(Notice { pointed: true, ..shown }, nothing())))]),
            line(vec![said("al llegar", wide(416.0, p::notice(Notice { under: true, ..toast }, nothing()))), said("teclado", wide(560.0, keyed(p::notice(note("dGPU suspendida", "3 min", "RTX 4060", &[], 1), nothing()))))]),
        ]),
        part("Renglón de lista", vec![
            rows(Over::Card),
            on_black(rows(Over::Window)),
            line(vec![said("con caja, donde vas", task(Is::Here(1.0))), said("con caja, reposo", task(Is::Here(0.0)))]),
            line(vec![said("guarda más", network(Over::Card, Is::Plain)), said("guarda más, elegido", network(Over::Card, Is::Chosen(1.0))), said("guarda más, donde vas", network(Over::Card, Is::Here(1.0)))]),
            line(vec![said("la marca que se desliza", wide(300.0, p::cursor().with(|s| s.height = Some(size::MAIN))))]),
        ]),
        part("Encabezado, color y dato", vec![
            wide(560.0, p::heading("Notificaciones", Some(100), vec![p::named(Over::Card, Is::Plain, Some(ic::CLEAR_ALL), "Limpiar", nothing())])),
            line(vec![
                said("elegido", p::swatch(k::accent(), true, Some(g::IMAGE), nothing())), said("reposo", p::swatch(Color::hex(0x60a5fa), false, None, nothing())),
                said("puntero", posed(p::swatch(Color::hex(0x60a5fa), false, None, nothing()), Pose::Hover)), p::fact("MUX", "Híbrido"), p::fact("dGPU", "Activa"), p::section("Disponibles"),
            ]),
        ]),
    ];
    p::window(None, parts)
}

#[test]
#[ignore = "changes the global accent; writes target/visual/pieces"]
fn the_gallery() {
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/pieces"), Into::into);
    std::fs::create_dir_all(&out).unwrap();
    ui::transition::set_motion(ui::transition::Motion::Off);
    let scale = Scale::output(std::env::var("NOSBAR_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.25));
    let shot = |name: &str, t: Theme| {
        let wall = Color::hex(if t == Theme::Dark { 0x7d0a22 } else { 0x9fc3b1 });
        let view = || {
            let e = sheet().halign(Align::Start).valign(Align::Start);
            let (w, h) = ui::size_of(&e, 4000.0, 8000.0);
            let e = ui::column(vec![e]).with(|s| (s.background, s.padding) = (Some(wall), Edges::all(24.0)));
            (e, w as u32 + 48, h as u32 + 48)
        };
        let (e, w, h) = ui::scale::viewing(scale, view);
        let side = if t == Theme::Dark { "oscuro" } else { "claro" };
        ui::render_pixmap_scaled(e, w, h, scale).unwrap().save_png(out.join(format!("{name}-{side}.png"))).unwrap();
    };
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        for (name, accent) in ACCENTS {
            theme::set_notch_accent(accent);
            shot(name, t);
        }
        // Nobody has drawn it: the same rules with its own tones.
        theme::scoped_palette(Some(theme::Palette::Midnight));
        theme::set_notch_accent(theme::Palette::Midnight.hue("blue").unwrap().color);
        shot("midnight", t);
        theme::scoped_palette(Some(theme::Palette::Glass));
        theme::set_notch_accent(theme::notch_palette("blue").unwrap());
        shot("vidrio", t);
        theme::scoped_palette(None);
    }
    theme::scoped(None);
}

/// The gallery on glass over the wallpapers of `NOSBAR_PAPERS` (a folder of png), dark and light,
/// to be looked at: `scripts/dev/cargo-prueba test --profile prueba --lib glass_shots -- --ignored`.
#[test]
#[ignore = "writes target/visual/glass"]
fn glass_shots() {
    use crate::ui::glass::{Behind, Recipe};
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/glass"), Into::into);
    std::fs::create_dir_all(&out).unwrap();
    let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    ui::transition::set_motion(ui::transition::Motion::Off);
    let scale = Scale::output(1.25);
    theme::scoped_palette(Some(theme::Palette::Glass));
    let accents = [("azul", "blue"), ("rosa", "pink"), ("amarillo", "yellow")];
    for name in std::env::var("NOSBAR_PAPER").unwrap_or_else(|_| "sierra,ciudad,hojas,nieve".into()).split(',') {
        let paper = image::open(papers.join(format!("{name}.png"))).unwrap().to_rgba8();
        let (pw, ph) = (paper.width() as usize, paper.height() as usize);
        let px: Vec<u32> = paper.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
        for t in [Theme::Dark, Theme::Light] {
            theme::scoped(Some((t, ColorStyle::Nosbar)));
            let side = if t == Theme::Dark { "oscuro" } else { "claro" };
            for (tag, accent) in accents.iter().take(if name == "sierra" { 3 } else { 1 }) {
                theme::set_notch_accent(theme::notch_palette(accent).unwrap());
                let behind = std::sync::Arc::new(Behind::of(&px, (pw, ph), (0, 0), scale.factor(), &Recipe::now().unwrap(), None));
                for page in 0..3 {
                let up = page as f32 * 1180.0 - 40.0;
                let view = || ui::overlay(vec![sheet().halign(Align::Start).valign(Align::Start).with(|s| s.margin = Edges { top: -up, left: 40.0, bottom: up - 4000.0, right: 0.0 })]);
                let (w, h) = ((pw as f32 / scale.factor()) as u32, (ph as f32 / scale.factor()) as u32);
                ui::over_glass(Some((behind.clone(), scale.factor())));
                let glass = ui::render_pixmap_scaled(ui::scale::viewing(scale, view), w, h, scale).unwrap();
                ui::over_glass(None);
                let mut all = tiny_skia::Pixmap::new(pw as u32, ph as u32).unwrap();
                for (to, p) in all.data_mut().chunks_exact_mut(4).zip(&px) {
                    to.copy_from_slice(&p.to_le_bytes());
                }
                all.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                all.save_png(out.join(format!("{name}-{side}-{tag}-{page}.png"))).unwrap();
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// The lens on its way between tabs, six moments of it, over the look of a card.
#[test]
#[ignore = "writes target/visual/glass"]
fn lens_shots() {
    let out = std::env::var("NOSBAR_SHOTS").map_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/glass"), Into::into);
    std::fs::create_dir_all(&out).unwrap();
    ui::transition::set_motion(ui::transition::Motion::Full);
    let scale = Scale::output(1.25);
    theme::scoped_palette(Some(theme::Palette::Glass));
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        theme::set_notch_accent(theme::notch_palette("blue").unwrap());
        let body = Color::hex(if t == Theme::Light { 0xdce6ee } else { 0x2c3a4a });
        let pages = [(g::DESKTOP, "Inicio"), (g::IMAGE, "Fondos"), (g::CPU, "Sistema"), (g::FAN, "Ventiladores"), (g::CHECK, "Tareas"), (GEAR, "Ajustes")];
        let strip = |sel: usize| {
            let all = pages.iter().map(|(icon, name)| Cell { key: (*name).into(), icon: Some(*icon), name: (*name).into(), msg: nothing() }).collect();
            p::cells(Over::Window, "lens/tabs", Some(sel), false, all).with(|s| s.width = Some(480.0))
        };
        let t0 = std::time::Instant::now();
        let mut all = tiny_skia::Pixmap::new(640, 12 * 90).unwrap();
        all.fill(tiny_skia::Color::from_rgba8(body.r, body.g, body.b, 255));
        ui::transition::set_now(Some(t0));
        let _ = ui::scale::viewing(scale, || strip(1));
        for (i, ms) in [0, 16, 33, 50, 80, 110, 150, 200, 260, 320, 420, 700].into_iter().enumerate() {
            ui::transition::set_now(Some(t0 + std::time::Duration::from_millis(ms + 1)));
            let e = ui::scale::viewing(scale, || ui::column(vec![strip(4)]).with(|s| s.padding = Edges::all(12.0)));
            let pm = ui::render_pixmap_scaled(e, 504, 72, scale).unwrap();
            all.draw_pixmap(0, i as i32 * 90, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        // What a frame of it takes, all of the strip: its view and its paint.
        let (n, frames) = (std::time::Instant::now(), 200);
        for i in 0..frames {
            ui::transition::set_now(Some(t0 + std::time::Duration::from_micros(1_000_000 + i * 2000)));
            let e = ui::scale::viewing(scale, || strip(if i < 100 { 1 } else { 4 }));
            let _ = ui::render_pixmap_scaled(e, 480, 48, scale).unwrap();
        }
        println!("{t:?}: a frame of the lens {:.0} us", n.elapsed().as_secs_f64() * 1e6 / frames as f64);
        ui::transition::set_now(None);
        ui::tween::forget("lens");
        all.save_png(out.join(format!("lente-{}.png", if t == Theme::Dark { "oscuro" } else { "claro" }))).unwrap();
    }
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// What painting a slider costs beside the thin line it takes the place of.
#[test]
#[ignore = "prints times"]
fn what_a_slider_costs() {
    use super::widgets::draw;
    use std::time::Instant;
    let ink = draw::Ink { done: p::raised(), rest: p::dim(), mark: k::accent() };
    let slide = |face, v| draw::Slide { up: false, face, start: 48.0, tail: 0.0, radius: (13.0, 13.0), value: Some(v), look: 0.0, asleep: false, inside: false };
    let time = |what: &str, one: &dyn Fn(f32)| {
        let t = Instant::now();
        (0..2000).for_each(|i| one(i as f32 / 2000.0));
        println!("{what}: {:.1} us", t.elapsed().as_secs_f64() * 1e6 / 2000.0);
    };
    // As long as the one of the start, at 1.25.
    time("box, 48 tall", &|v| drop(draw::slide(676, 60, 1.25, slide(p::Face::Fill, v), None, ink)));
    time("line, 48 tall", &|v| drop(draw::slide(676, 60, 1.25, slide(p::Face::Line, v), None, ink)));
}

/// The quick settings in glass over the papers of `NOSBAR_PAPERS` that `NOSBAR_PAPER` names, dark
/// and light, one beside the other as they are on a screen of 1.25, in one picture.
#[test]
#[ignore = "writes the picture NOSBAR_SHOTS names"]
fn quick_shot() {
    use crate::ui::glass::{Behind, Recipe};
    let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").expect("a folder with wallpapers"));
    ui::transition::set_motion(ui::transition::Motion::Off);
    let scale = Scale::output(1.25);
    theme::scoped_palette(Some(theme::Palette::Glass));
    let quick = || {
        let tile = |is: Is, icon: &str, name: &str| p::tile(is, icon, Some(name), nothing());
        let (on, off) = (Is::On(1.0), Is::Plain);
        let two = |a: Element<Msg>, b: Element<Msg>| ui::row(vec![a, b]).spacing(size::BETWEEN).homogeneous(true);
        let level = |icon: &str, v: f32, track: Track| p::level(Level { icon: Some(p::level_icon(icon)), value: Some(v), ..Level::new(track) });
        p::card(size::CARD_ROOMY, size::BETWEEN, vec![
            tile(on, g::WIFI, "HomeNetwork5G"),
            two(tile(on, g::BLUETOOTH, "Bluetooth"), tile(off, ic::THEME, "Oscuro")),
            two(tile(off, ic::NIGHT_LIGHT, "Luz nocturna"), tile(on, ic::CAFFEINE, "Cafeína")),
            two(tile(off, ic::GAME_MODE, "Juego"), tile(on, g::BELL_SLASH, "No molestar")),
            level(g::SUN, 0.93, Track::new()),
            level(g::MIC, 0.86, Track::button()),
        ])
    };
    let names: Vec<String> = std::env::var("NOSBAR_PAPER").unwrap_or_else(|_| "gris,hojas".into()).split(',').map(str::to_owned).collect();
    const CELL: (u32, u32) = (450, 530);
    let mut all = tiny_skia::Pixmap::new(CELL.0 * 2, CELL.1 * names.len() as u32).unwrap();
    for (row, name) in names.iter().enumerate() {
        let paper = image::open(papers.join(format!("{name}.png"))).unwrap().to_rgba8();
        let off = (paper.width().saturating_sub(CELL.0 * 2) / 2, paper.height().saturating_sub(CELL.1) / 2);
        for (col, t) in [Theme::Light, Theme::Dark].into_iter().enumerate() {
            theme::scoped(Some((t, ColorStyle::Nosbar)));
            theme::set_notch_accent(theme::notch_palette(&std::env::var("NOSBAR_ACCENT").unwrap_or_else(|_| "blue".into())).unwrap());
            let part = image::imageops::crop_imm(&paper, off.0 + col as u32 * CELL.0, off.1, CELL.0, CELL.1).to_image();
            let px: Vec<u32> = part.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
            let behind = std::sync::Arc::new(Behind::of(&px, (CELL.0 as usize, CELL.1 as usize), (0, 0), scale.factor(), &Recipe::now().unwrap(), None));
            let view = || ui::overlay(vec![p::window(None, vec![quick()]).halign(Align::Center).valign(Align::Center).with(|s| s.width = Some(322.0))]);
            ui::over_glass(Some((behind, scale.factor())));
            let glass = ui::render_pixmap_scaled(ui::scale::viewing(scale, view), (CELL.0 as f32 / 1.25) as u32, (CELL.1 as f32 / 1.25) as u32, scale).unwrap();
            ui::over_glass(None);
            let mut one = tiny_skia::Pixmap::new(CELL.0, CELL.1).unwrap();
            for (to, p) in one.data_mut().chunks_exact_mut(4).zip(&px) {
                to.copy_from_slice(&p.to_le_bytes());
            }
            let same = (&tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity());
            one.draw_pixmap(0, 0, glass.as_ref(), same.0, same.1, None);
            all.draw_pixmap(col as i32 * CELL.0 as i32, row as i32 * CELL.1 as i32, one.as_ref(), same.0, same.1, None);
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    all.save_png(std::env::var("NOSBAR_SHOTS").expect("a file")).unwrap();
}

/// Every piece on the clear pane over the worst there can be behind it, white, black and what is
/// between: what is written on it 4.5 to 1 and a glyph 3, against the pixels that are around the
/// letters once they are painted (with their shade), dark and light, with every accent.
/// `NOSBAR_READS=1` prints the least of each.
#[test]
fn contrast_on_glass_of_each_piece() {
    use crate::ui::glass::{Behind, Recipe};
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped_palette(Some(theme::Palette::Glass));
    let scale = Scale::output(1.25);
    const W: u32 = 760;
    const H: u32 = 420;
    let sheet = || {
        let named = |is: Is| p::named(Over::Card, is, Some(g::X), "Editar", nothing());
        let tile = |is: Is| wide(150.0, p::tile(is, g::WIFI, Some("Casa 5G"), nothing()));
        let row = |is: Is| wide(220.0, p::row(Over::Card, is, size::MAIN, vec![p::row_icon(g::LOCK), p::row_name("Bloquear")], nothing()));
        let level = |track: Track, v: f32| wide(230.0, p::level(Level { icon: Some(p::level_icon(g::SUN)), value: Some(v), ..Level::new(track) }));
        let all = [Is::Plain, Is::Main, Is::On(1.0), Is::Chosen(1.0)];
        let times = [(g::MOON, "Oscuro"), (g::SUN, "Claro"), (g::MONITOR, "Automático")];
        ui::column(vec![
            line(all.map(named).into_iter().collect()),
            line(all.map(tile).into_iter().collect()),
            line([Is::Here(1.0), Is::Chosen(1.0)].map(row).into_iter().chain([posed(row(Is::Plain), Pose::Hover)]).collect()),
            line(vec![level(Track::new(), 0.7), level(Track::button(), 0.2)]),
            line(vec![wide(376.0, tabs(Over::Card, true, &times, "contrast/tabs")), wide(180.0, p::switched(Over::Card, size::TILE, "contrast/switch", "Overdrive", true, true, nothing()))]),
            line(vec![p::ending(named(Is::Main))]),
        ]).spacing(8.0).with(|s| {
            // On a pane, as all of them are in the shell: its ink is the one of what is on it.
            (s.padding, s.color, s.font, s.radius) = (Edges::all(18.0), Some(k::text()), Some(ui::Font::Condensed), Radius::all(28.0));
            s.fill(k::surface());
        })
    };
    fn hidden(mut e: Element<Msg>) -> Element<Msg> {
        match &mut e.kind {
            ui::Kind::Text { .. } => (e.style.color, e.style.raw_color) = (Some(Color::TRANSPARENT), true),
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => *children = std::mem::take(children).into_iter().map(hidden).collect(),
            _ => {}
        }
        e
    }
    let px = |v: f32| (v * scale.factor()).round() as u32;
    let (w, h) = (px(W as f32), px(H as f32));
    let paint = |e: Element<Msg>| ui::render_pixmap_scaled(e, W, H, scale).unwrap();
    let place = |e: Element<Msg>| ui::overlay(vec![e.halign(Align::Start).valign(Align::Start)]);
    let mut least: std::collections::BTreeMap<(bool, bool), (f64, String)> = Default::default();
    let mut wrong = Vec::new();
    let names: Vec<_> = crate::settings::NOTCH_ACCENTS.iter().filter(|n| theme::notch_palette(n).is_some()).collect();
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        for name in &names {
            theme::set_notch_accent(theme::notch_palette(name).unwrap());
            // Where the letters are: what they change on nothing.
            ui::over_glass(None);
            let view = |hide: bool| ui::scale::viewing(scale, || place(if hide { hidden(sheet()) } else { sheet() }));
            let (with, without) = (paint(view(false)), paint(view(true)));
            let letter = |x: u32, y: u32| (0..4).map(|c| with.data()[((y * w + x) * 4 + c) as usize].abs_diff(without.data()[((y * w + x) * 4 + c) as usize])).max().unwrap_or(0);
            let texts = ui::scale::viewing(scale, || {
                let mut e = place(sheet());
                scale.element(&mut e);
                ui::texts(&e, w as f32, h as f32)
            });
            // (The accents say nothing of what is behind: the two ends for all of them.)
            let grounds: &[u32] = if *name == names[0] { &[0xffffff, 0x000000, 0x808080, 0xf0e000, 0x1030d0, 0xd01020] } else { &[0xffffff, 0x000000] };
            for ground in grounds {
                let c = Color::hex(*ground);
                let one = u32::from_le_bytes([c.r, c.g, c.b, 255]);
                let behind = Behind::of(&vec![one; (w * h) as usize], (w as usize, h as usize), (0, 0), scale.factor(), &Recipe::now().unwrap(), None);
                let mut base = tiny_skia::Pixmap::new(w, h).unwrap();
                for (to, p) in base.data_mut().chunks_exact_mut(4).zip(&behind.deep) {
                    to.copy_from_slice(&p.to_le_bytes());
                }
                ui::over_glass(Some((std::sync::Arc::new(behind), scale.factor())));
                let glass = paint(view(false));
                ui::over_glass(None);
                base.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                let at = |x: u32, y: u32| base.pixel(x, y).map(|p| Color::rgb(p.red(), p.green(), p.blue())).unwrap();
                for (text, r) in &texts {
                    let (x0, y0, x1, y1) = (r.0.max(2.0) as u32, r.1.max(2.0) as u32, ((r.0 + r.2) as u32).min(w - 3), ((r.1 + r.3) as u32).min(h - 3));
                    let all: Vec<(u32, u32)> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).collect();
                    let Some(full) = all.iter().map(|(x, y)| letter(*x, *y)).max().filter(|m| *m > 40) else { continue };
                    let ink: Vec<_> = all.iter().copied().filter(|(x, y)| letter(*x, *y) >= full - 6).collect();
                    // What is beside them: the nearest that has nothing of them, two away at most.
                    let mut seen: Vec<f64> = ink.iter().filter_map(|(x, y)| {
                        let own = at(*x, *y);
                        [(1i32, 0i32), (-1, 0), (0, 1), (0, -1), (2, 0), (-2, 0), (0, 2), (0, -2)].iter()
                            .map(|(dx, dy)| ((*x as i32 + dx) as u32, (*y as i32 + dy) as u32))
                            .filter(|(x, y)| letter(*x, *y) == 0)
                            .map(|(x, y)| theme::contrast(own, at(x, y)))
                            .reduce(f64::min)
                    }).collect();
                    if seen.is_empty() {
                        continue;
                    }
                    seen.sort_by(f64::total_cmp);
                    // (Of the letters some pixels are where two of them meet: the twentieth part.)
                    let worst = seen[seen.len() / 20];
                    let glyph = text.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c as u32 >= 0xf_0000);
                    let said = format!("{t:?} {name} over #{ground:06x}: «{text}» at {:.0},{:.0}: {worst:.2}", r.0 / 1.25, r.1 / 1.25);
                    let l = least.entry((t == Theme::Light, glyph)).or_insert((99.0, String::new()));
                    if worst < l.0 {
                        *l = (worst, said.clone());
                    }
                    if worst < if glyph { 3.0 } else { 4.5 } {
                        wrong.push((worst, said));
                    }
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    wrong.sort_by(|a, b| a.0.total_cmp(&b.0));
    if std::env::var_os("NOSBAR_READS").is_some() {
        println!("least: {least:#?}\n{} under:\n{}", wrong.len(), wrong.iter().take(80).map(|w| w.1.as_str()).collect::<Vec<_>>().join("\n"));
    }
    // The floor where a wallpaper makes more impossible without closing the glass.
    let floor: Vec<_> = wrong.iter().filter(|w| w.0 < 3.0).map(|w| w.1.as_str()).collect();
    assert!(floor.is_empty(), "{} of them:\n{}", floor.len(), floor.join("\n"));
}

/// What tells a state on a glass of a person's at the clear end of its slider, where the pane says
/// nothing of its own: a tile that is on from one that is off, what a level has done from what is
/// left of it, a switch from its knob and the chosen one of some by its edge, 3 to 1, whatever is
/// behind, dark and light, with every accent. `NOSBAR_READS=1` prints the least of each.
#[test]
fn states_on_glass_at_its_clear_end() {
    let (_here, lens) = theme::store::tests::lens("states-lens");
    states_told(lens, 2.95, &[]);
}
/// On the shell's own glass what is chosen, of some in a box, of some tabs and of a list, is told
/// from the rest by its edge too, 3 to 1: by its veil alone, in light over a white window, it was
/// 1.08.
#[test]
fn what_is_chosen_is_told_on_glass() {
    states_told(theme::Palette::Glass, 2.95, &["a row", "a cell", "a tab"]);
}
/// And with the slider on its way there, where the smoke and the milk are going. (The least there is:
/// the line around a chosen row, with no color for accent, in light over a pure blue: 2.86.)
#[test]
fn states_on_glass_on_the_way_to_its_clear_end() {
    for v in [0.85, 0.9, 0.95, 0.975] {
        let (_here, glass) = theme::store::tests::clear("states-way", v);
        states_told(glass, 2.8, &[]);
    }
}
/// `only`: those, and not all of them.
fn states_told(lens: theme::Palette, least_told: f64, only: &[&str]) {
    use crate::ui::glass::{Behind, Recipe};
    ui::transition::set_motion(ui::transition::Motion::Off);
    theme::scoped_palette(Some(lens));
    let scale = Scale::output(1.25);
    const W: u32 = 520;
    const H: u32 = 320;
    let sheet = || {
        let tile = |key: &'static str, is: Is| ui::row(vec![wide(180.0, p::tile(is, g::WIFI, None, nothing()))]).key(key);
        let row = |key: &'static str, is: Is| ui::row(vec![wide(180.0, p::row(Over::Card, is, size::MAIN, vec![p::row_icon(g::LOCK)], nothing()))]).key(key);
        let times = [(g::MOON, "Oscuro"), (g::SUN, "Claro")];
        ui::column(vec![
            line(vec![tile("on", Is::On(1.0)), tile("off", Is::Plain)]),
            line(vec![row("here", Is::Here(1.0)), ui::row(vec![tabs(Over::Card, true, &times, "states/cells")]).key("cells")]),
            ui::row(vec![tabs(Over::Window, true, &times, "states/tabs")]).halign(Align::Start).key("tabs"),
            line(vec![ui::row(vec![wide(300.0, k::slider(0.5, |_| nothing()))]).key("level"), ui::row(vec![p::switch("states/on", true, true)]).key("switch"), ui::row(vec![p::switch("states/off", false, true)]).key("idle")]),
        ]).spacing(10.0).with(|s| {
            (s.padding, s.color, s.font, s.radius) = (Edges::all(18.0), Some(k::text()), Some(ui::Font::Condensed), Radius::all(28.0));
            s.fill(k::surface());
        })
    };
    let place = |e: Element<Msg>| ui::overlay(vec![e.halign(Align::Start).valign(Align::Start)]);
    let (w, h) = ((W as f32 * 1.25) as usize, (H as f32 * 1.25) as usize);
    // A page with lines beside something dark with lights in it.
    let busy: Vec<u32> = (0..w * h).map(|i| {
        let (x, y) = (i % w, i / w);
        let lit = if x < w / 2 { y % 14 > 5 } else { (x / 9 * 31 + y / 9 * 17) % 11 == 0 };
        if lit { 0xffff_ffff } else { 0xff18_1410 }
    }).collect();
    let mut papers: Vec<(String, Vec<u32>)> = [0xffffff, 0x000000, 0x808080, 0x6c6c6c, 0x9c9c9c, 0xf0e000, 0x1030d0].map(|c: u32| {
        let c = Color::hex(c);
        (format!("{c:?}"), vec![u32::from_le_bytes([c.r, c.g, c.b, 255]); w * h])
    }).into();
    papers.push(("busy".into(), busy));
    let mut least: std::collections::BTreeMap<(&str, bool), (f64, String)> = Default::default();
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        for name in crate::settings::NOTCH_ACCENTS.iter().filter(|n| theme::notch_palette(n).is_some()) {
            theme::set_notch_accent(theme::notch_palette(name).unwrap());
            let at = |key: &str| ui::locate(&place(sheet()), W as f32, H as f32, key).map(|r| [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| (v * 1.25).round() as u32)).unwrap();
            let [on, off, here, cells, strip, level, switch, idle] = ["on", "off", "here", "cells", "tabs", "level", "switch", "idle"].map(at);
            for (paper, px) in &papers {
                let behind = Behind::of(px, (w, h), (0, 0), 1.25, &Recipe::now().unwrap(), None);
                let mut base = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
                for (to, p) in base.data_mut().chunks_exact_mut(4).zip(&behind.deep) {
                    to.copy_from_slice(&p.to_le_bytes());
                }
                ui::over_glass(Some((std::sync::Arc::new(behind), 1.25)));
                let glass = ui::render_pixmap_scaled(ui::scale::viewing(scale, || place(sheet())), W, H, scale).unwrap();
                ui::over_glass(None);
                base.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                if let Some(dir) = std::env::var_os("NOSBAR_SHOTS").filter(|_| ["slate", "blue"].contains(name)) {
                    base.save_png(std::path::Path::new(&dir).join(format!("estados-{t:?}-{name}-{}.png", paper.replace([' ', '{', '}', ':', ','], "")))).unwrap();
                }
                let px = |x: u32, y: u32| base.pixel(x, y).map(|p| Color::rgb(p.red(), p.green(), p.blue())).unwrap();
                // The middle one of what is full against the tenth of the other side that is nearest.
                let told = |full: [u32; 4], other: [u32; 4]| {
                    let all = |[x0, y0, x1, y1]: [u32; 4]| {
                        let mut all: Vec<Color> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| px(x, y)).collect();
                        all.sort_by(|a, b| theme::luminance(*a).total_cmp(&theme::luminance(*b)));
                        all
                    };
                    let (full, other) = (all(full), all(other));
                    let (is, n) = (full[full.len() / 2], other.len());
                    theme::contrast(is, other[n / 10]).min(theme::contrast(is, other[n - 1 - n / 10]))
                };
                // The line at the foot of one (`y`) against what is out of it, where that is least.
                let edge = |x0: u32, x1: u32, y: u32| {
                    let mut all: Vec<f64> = (x0..x1).map(|x| {
                        let out = px(x, y + 3);
                        // (Or against what is in it, which goes the other way.)
                        (y - 3..y).map(|v| theme::contrast(px(x, v), out).max(theme::contrast(px(x, v), px(x, y - 6)))).fold(1.0, f64::max)
                    }).collect();
                    all.sort_by(f64::total_cmp);
                    all[all.len() / 10]
                };
                let knob = |r: [u32; 4], x0: u32, x1: u32| {
                    let y = (r[1] + r[3]) / 2;
                    (x0..x1).map(|x| theme::contrast(px(x, y), Color::hex(0xffffff))).fold(1.0, f64::max)
                };
                let (mid, half) = ((level[1] + level[3]) / 2, (level[0] + level[2]) / 2);
                let (cell, tab) = ((cells[2] - cells[0]) / 2, (strip[2] - strip[0]) / 2);
                // (Each is in the middle of its line, and may be less tall than it.)
                let best = |ys: std::ops::Range<u32>, of: &dyn Fn(u32) -> f64| ys.map(of).fold(1.0, f64::max);
                for (what, r) in [
                    ("a tile", told([on[0] + 40, on[1] + 6, on[2] - 40, on[1] + 12], [off[0] + 40, off[1] + 6, off[2] - 40, off[1] + 12])),
                    ("a level", best(mid - 6..mid + 6, &|y| told([level[0] + 12, y, half - 40, y + 3], [half + 40, y, level[2] - 12, y + 3]))),
                    ("a row", best(here[3] - 16..here[3] + 2, &|y| edge(here[0] + 40, here[2] - 40, y))),
                    ("a cell", best(cells[3] - 16..cells[3] + 2, &|y| edge(cells[0] + 40, cells[0] + cell - 40, y))),
                    ("a tab", best(strip[3] - 16..strip[3] + 2, &|y| edge(strip[0] + 40, strip[0] + tab - 40, y))),
                    ("a knob, on", knob(switch, switch[0] + 6, switch[2] - 6)),
                    ("a knob, off", knob(idle, idle[0] + 6, idle[2] - 6)),
                ] {
                    let l = least.entry((what, t == Theme::Light)).or_insert((99.0, String::new()));
                    if r < l.0 {
                        *l = (r, format!("{name} over {paper}"));
                    }
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    if std::env::var_os("NOSBAR_READS").is_some() {
        println!("least: {least:#?}");
    }
    let low: Vec<_> = least.iter().filter(|(k, v)| v.0 < least_told && (only.is_empty() || only.contains(&k.0))).collect();
    assert!(low.is_empty(), "{low:#?}");
}

/// `view`, with what it is on, over a paper of one color or `px`.
fn over_paper(px: &[u32], (w, h): (u32, u32), view: impl Fn() -> Element<Msg>) -> tiny_skia::Pixmap {
    use crate::ui::glass::{Behind, Recipe};
    let scale = Scale::output(1.25);
    let all = ((w as f32 * 1.25) as usize, (h as f32 * 1.25) as usize);
    let behind = Behind::of(px, all, (0, 0), 1.25, &Recipe::now().unwrap(), None);
    let mut base = tiny_skia::Pixmap::new(all.0 as u32, all.1 as u32).unwrap();
    for (to, p) in base.data_mut().chunks_exact_mut(4).zip(&behind.deep) {
        to.copy_from_slice(&p.to_le_bytes());
    }
    ui::over_glass(Some((std::sync::Arc::new(behind), 1.25)));
    let glass = ui::render_pixmap_scaled(ui::scale::viewing(scale, || ui::overlay(vec![view().halign(Align::Start).valign(Align::Start)])), w, h, scale).unwrap();
    ui::over_glass(None);
    base.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    base
}
fn flat_paper(c: u32, (w, h): (u32, u32)) -> Vec<u32> {
    let c = Color::hex(c);
    vec![u32::from_le_bytes([c.r, c.g, c.b, 255]); (w as f32 * 1.25) as usize * (h as f32 * 1.25) as usize]
}
fn at_px(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> Color {
    pm.pixel(x, y).map(|p| Color::rgb(p.red(), p.green(), p.blue())).unwrap()
}

/// What is written over the shell's own glass has no blot around it where it reads: the hint of a
/// field («Contraseña») and the row one is in, over what is worst for each. And that hint reads, 3
/// to 1, and is not as strong as what is written.
#[test]
fn a_hint_and_a_row_have_no_blot() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    const SIZE: (u32, u32) = (420, 190);
    let mut wrong = Vec::new();
    // (At the clear end the ink of a pane is the other one over what is of the other side.)
    let own = theme::store::tests::lens("hint-lens");
    let papers = [&[0xffffff, 0xc8c8c8, 0x808080, 0x404040, 0x04070c][..], &[0xffffff, 0x202226, 0x04070c][..]];
    for ((palette, papers), t) in [theme::Palette::Glass, own.1].into_iter().zip(papers).flat_map(|p| [Theme::Dark, Theme::Light].map(|t| (p, t))) {
        theme::scoped_palette(Some(palette));
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        theme::set_notch_accent(theme::notch_palette("slate").unwrap());
        let sheet = |value: &'static str| move || {
            // As in a list: the mark goes under the words, and is another thing.
            let words = ui::row(vec![k::bold("Ajustes de GTK").valign(Align::Center)]).with(|s| s.padding.left = 60.0);
            let row = ui::overlay(vec![p::cursor(), words]).with(|s| s.height = Some(size::MAIN));
            ui::column(vec![wide(300.0, k::search("none", value, g::LOCK, "Contraseña")).key("field"), wide(300.0, row).key("row")]).spacing(12.0).with(|s| {
                (s.padding, s.color, s.font, s.radius) = (Edges::all(18.0), Some(k::text()), Some(ui::Font::Condensed), Radius::all(28.0));
                s.fill(k::surface());
            })
        };
        let place = |key: &str| ui::locate(&ui::overlay(vec![sheet("")().halign(Align::Start).valign(Align::Start)]), SIZE.0 as f32, SIZE.1 as f32, key).map(|r| [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| (v * 1.25).round() as u32)).unwrap();
        let (field, row) = (place("field"), place("row"));
        for paper in papers {
            let px = flat_paper(*paper, SIZE);
            let (pm, typed) = (over_paper(&px, SIZE, sheet("")), over_paper(&px, SIZE, sheet("Contraseña")));
            for (what, [x0, y0, x1, y1]) in [("the hint", field), ("the row", row)] {
                // Past its glyph, and inside of its corners.
                let part = |pm: &tiny_skia::Pixmap| -> Vec<Color> { (y0 + 8..y1 - 8).flat_map(|y| (x0 + 52..x1 - 60).map(move |x| (x, y))).map(|(x, y)| at_px(pm, x, y)).collect() };
                let all = part(&pm);
                let own = at_px(&pm, x1 - 60, (y0 + y1) / 2);
                let ink = |all: &[Color]| all.iter().map(|c| theme::contrast(*c, own)).fold(1.0, f64::max);
                // A blot goes away from the ink: darker than its box in the dark, lighter in light.
                let far = all.iter().map(|c| i32::from(c.g) - i32::from(own.g)).max_by_key(|v| v.abs()).unwrap();
                let blot = all.iter().map(|c| (i32::from(own.g) - i32::from(c.g)) * far.signum()).max().unwrap();
                let reads = ink(&all);
                let said = format!("{palette:?} {t:?} over #{paper:06x}: {what} {reads:.2}, a blot of {blot}, on {own:?}");
                if std::env::var_os("NOSBAR_READS").is_some() {
                    println!("{said}");
                }
                let least = if what == "the hint" { 3.0 } else { 4.5 };
                if reads < least || blot > 3 || what == "the hint" && reads > ink(&part(&typed)) * 0.9 {
                    wrong.push(said);
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Nor under the second line of a chosen row, that says less than its name.
#[test]
fn the_second_line_of_a_row_has_no_blot() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    const SIZE: (u32, u32) = (420, 110);
    let mut wrong = Vec::new();
    theme::scoped_palette(Some(theme::Palette::Glass));
    for t in [Theme::Dark, Theme::Light] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        theme::set_notch_accent(theme::notch_palette("slate").unwrap());
        let sheet = || {
            let words = super::list::second(k::label("11:50 PM  Copia de las fotos", size::SMALL, ui::FontWeight::Normal), 1.0).valign(Align::Center);
            let words = ui::row(vec![words]).with(|s| s.padding.left = 60.0);
            let row = ui::overlay(vec![p::cursor(), words]).with(|s| s.height = Some(size::MAIN));
            ui::column(vec![wide(300.0, row).key("row")]).with(|s| {
                (s.padding, s.color, s.font, s.radius) = (Edges::all(18.0), Some(k::text()), Some(ui::Font::Condensed), Radius::all(28.0));
                s.fill(k::surface());
            })
        };
        let r = ui::locate(&ui::overlay(vec![sheet().halign(Align::Start).valign(Align::Start)]), SIZE.0 as f32, SIZE.1 as f32, "row").unwrap();
        let [x0, y0, x1, y1] = [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| (v * 1.25).round() as u32);
        for paper in [0xffffff, 0xc8c8c8, 0x808080, 0x404040, 0x04070c] {
            let pm = over_paper(&flat_paper(paper, SIZE), SIZE, sheet);
            let own = i32::from(at_px(&pm, x1 - 40, (y0 + y1) / 2).g);
            let all: Vec<i32> = (y0 + 8..y1 - 8).flat_map(|y| (x0 + 52..x1 - 60).map(move |x| (x, y))).map(|(x, y)| i32::from(at_px(&pm, x, y).g) - own).collect();
            let far = all.iter().copied().max_by_key(|v| v.abs()).unwrap();
            let blot = all.iter().map(|v| -v * far.signum()).max().unwrap();
            let said = format!("{t:?} over #{paper:06x}: a blot of {blot} on {own}");
            if std::env::var_os("NOSBAR_READS").is_some() {
                println!("{said}");
            }
            if blot > 3 {
                wrong.push(said);
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every kind of word there is in the menus, by the color it is written in.
fn words() -> Vec<(&'static str, Color)> {
    vec![
        ("texto", k::text()), ("segundo", k::text2()), ("tenue", p::dim()), ("tenue alzado", p::dim_raised()), ("tenue palabra", p::dim_words()),
        ("hecho", p::dim_raised().mix(k::text(), 0.55)), ("error", k::red()), ("borrar", p::danger()), ("aviso", k::orange()), ("amarillo", k::yellow()),
        ("verde", k::green()), ("cielo", k::sky()), ("acento", k::accent_glyph()),
    ]
}
/// On what they are written: the pane, and what a piece or a row lays over it.
const ON: [&str; 8] = ["panel", "carta", "fila", "fila apuntada", "botón", "elegido", "marca", "termina"];
/// All of them on each, or a glyph of each ink: its key is `word/on`. `bare`: with none.
fn words_on(bare: bool, glyphs: bool) -> Element<Msg> {
    let cell = |(name, ink): (&str, Color), on: &str| {
        let e = || if glyphs { k::glyph(g::WARNING, size::ROW_ICON) } else { k::label(name, size::SMALL, FontWeight::Medium) };
        let word = || vec![e().valign(Align::Center).with(|s| (s.color, s.raw_color) = (Some(if bare { Color::TRANSPARENT } else { ink }), true))];
        let of = |over, is| p::boxed(over, is, 36.0, word(), nothing());
        let e = match on {
            "panel" => ui::row(word()).with(|s| (s.height, s.padding) = (Some(36.0), Edges::vh(0.0, size::ENDS))),
            "carta" => ui::row(word()).with(|s| {
                (s.height, s.padding, s.radius) = (Some(36.0), Edges::vh(0.0, size::ENDS), Radius::all(size::BOX_R));
                s.background = Some(k::pane());
            }),
            "fila" => of(Over::Card, Is::Plain),
            "fila apuntada" => {
                let mut e = of(Over::Card, Is::Plain);
                if let Some(h) = e.hover.take() {
                    (e.style.background, e.style.made, e.style.rim) = (h.background, h.made, h.rim);
                }
                e
            }
            "botón" => of(Over::Card, Is::Main),
            "elegido" => of(Over::Card, Is::Chosen(1.0)),
            // Drawn apart, under the words, that begin after its ghost.
            "marca" => ui::overlay(vec![p::cursor(), ui::row(word()).with(|s| s.padding.left = p::PAST_CURSOR)]).with(|s| s.height = Some(36.0)),
            // (Its words are of the ink of the text whatever they say.)
            _ => p::ending(of(Over::Card, Is::Plain)),
        };
        wide(if on == "marca" { 150.0 } else { 118.0 }, e).key(format!("{name}/{on}"))
    };
    let rows = words().into_iter().map(|w| ui::row(ON.iter().map(|on| cell(w, on)).collect()).spacing(6.0)).collect();
    ui::column(rows).spacing(4.0).with(|s| {
        (s.padding, s.color, s.font, s.radius) = (Edges::all(18.0), Some(k::text()), Some(ui::Font::Condensed), Radius::all(28.0));
        s.fill(k::surface());
    })
}

/// No word on glass has a blot around it, whatever its color is and whatever it is on: it is read by
/// its ink (`ink::nearer`), 4.5 to 1, and a glyph 3. The tests of contrast don't see one, for they read the word with
/// its shade under it: here what is painted without its letters is compared with what is there when
/// nobody writes. With the inks that they say it fails, and that is looked at too. `NOSBAR_SHOTS`: a
/// sheet of all of them, before and now.
#[test]
fn no_word_on_glass_has_a_blot() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    const SIZE: (u32, u32) = (1120, 760);
    let (mut wrong, mut was, mut seen) = (Vec::new(), std::collections::BTreeSet::new(), 0);
    theme::scoped_palette(Some(theme::Palette::Glass));
    for (t, glyphs) in [Theme::Dark, Theme::Light].into_iter().flat_map(|t| [(t, false), (t, true)]) {
        let what = if glyphs { "glyph" } else { "word" };
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        theme::set_notch_accent(theme::notch_palette("slate").unwrap());
        let place = ui::overlay(vec![words_on(false, glyphs).halign(Align::Start).valign(Align::Start)]);
        let at: Vec<(String, [u32; 4])> = words().iter().flat_map(|w| ON.iter().map(move |on| format!("{}/{on}", w.0))).map(|key| {
            let r = ui::locate(&place, SIZE.0 as f32, SIZE.1 as f32, &key).unwrap();
            (key, [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| (v * 1.25).round() as u32))
        }).collect();
        for paper in [0xffffff, 0xc8c8c8, 0x808080, 0x404040, 0x04070c] {
            let px = flat_paper(paper, SIZE);
            let nobody = || over_paper(&px, SIZE, || words_on(true, glyphs));
            // (The ghost of the mark is a letter too.)
            let (none, bare) = (nobody(), ui::paint::without_ink(nobody));
            let written = || over_paper(&px, SIZE, || words_on(false, glyphs));
            let shaded = || ui::paint::without_ink(written);
            let now = [written(), shaded()];
            let before = ui::paint::as_it_says(|| [written(), shaded()]);
            if let Some(dir) = std::env::var_os("NOSBAR_SHOTS") {
                for (name, pm) in [("antes", &before[0]), ("ahora", &now[0])] {
                    pm.save_png(std::path::Path::new(&dir).join(format!("{what}-{t:?}-{paper:06x}-{name}.png"))).unwrap();
                }
            }
            for (key, [x0, y0, x1, y1]) in &at {
                let all = || (y0 + 3..y1 - 3).flat_map(|y| (x0 + 6..x1 - 6).map(move |x| (x, y)));
                let look = |[with, shade]: &[tiny_skia::Pixmap; 2]| {
                    let blot = all().map(|(x, y)| at_px(shade, x, y).g.abs_diff(at_px(&bare, x, y).g)).max().unwrap();
                    let reads = all().map(|(x, y)| theme::contrast(at_px(with, x, y), at_px(&none, x, y))).fold(1.0, f64::max);
                    (blot, reads)
                };
                let (blot, reads) = look(&now);
                seen += 1;
                if look(&before).0 > 3 {
                    was.insert(format!("{what} {t:?} {key}"));
                }
                if blot > 3 || reads < if glyphs { 3.0 } else { 4.5 } {
                    wrong.push(format!("{what} {t:?} over #{paper:06x}: {key} {reads:.2}, a blot of {blot}"));
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    if std::env::var_os("NOSBAR_READS").is_some() {
        println!("{seen} seen; {} kinds had a blot as they say it:\n{}", was.len(), was.iter().cloned().collect::<Vec<_>>().join("\n"));
    }
    assert!(was.len() > 20, "it sees no blot where there was one: {was:?}");
    assert!(wrong.is_empty(), "{} of {seen}:\n{}", wrong.len(), wrong.join("\n"));
}

/// A knob that is held is as light as the pane it is on, so what is in it has the ink of that one:
/// over a dark wallpaper, in light, on a glass clearer than the shell's own, it was a black hole.
#[test]
fn a_held_knob_is_of_its_pane() {
    use crate::ui::glass::lens::LIFTED;
    ui::transition::set_motion(ui::transition::Motion::Off);
    const SIZE: (u32, u32) = (380, 90);
    let sheet = || {
        let e = ui::row(vec![wide(300.0, k::slider(0.5, |_| nothing())).key("level")]);
        e.with(|s| {
            (s.padding, s.color, s.radius) = (Edges::all(26.0), Some(k::text()), Radius::all(28.0));
            s.fill(k::surface());
        })
    };
    let mut wrong = Vec::new();
    for v in [0.0, 0.9, 0.95, 1.0] {
        let own = (v > 0.0).then(|| theme::store::tests::clear("held-knob", v));
        theme::scoped_palette(Some(own.as_ref().map_or(theme::Palette::Glass, |o| o.1)));
        for t in [Theme::Dark, Theme::Light] {
            theme::scoped(Some((t, ColorStyle::Nosbar)));
            theme::set_notch_accent(theme::notch_palette("slate").unwrap());
            let r = ui::locate(&ui::overlay(vec![sheet().halign(Align::Start).valign(Align::Start)]), SIZE.0 as f32, SIZE.1 as f32, "level").map(|r| [r.0, r.1, r.0 + r.2, r.1 + r.3].map(|v| (v * 1.25).round() as u32)).unwrap();
            let (cx, cy) = ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
            for paper in [0xffffff, 0x808080, 0x202226, 0x04070c] {
                LIFTED.set(1.0);
                let pm = over_paper(&flat_paper(paper, SIZE), SIZE, sheet);
                LIFTED.set(0.0);
                if let Some(dir) = std::env::var_os("NOSBAR_SHOTS") {
                    pm.save_png(std::path::Path::new(&dir).join(format!("perilla-{t:?}-{v}-{paper:06x}.png"))).unwrap();
                }
                // Over its glyph and its track, inside of its edge.
                let mut body: Vec<Color> = (cy - 17..cy - 13).flat_map(|y| (cx - 14..cx + 14).map(move |x| (x, y))).map(|(x, y)| at_px(&pm, x, y)).collect();
                body.sort_by(|a, b| theme::luminance(*a).total_cmp(&theme::luminance(*b)));
                let (body, pane) = (body[body.len() / 2], at_px(&pm, r[0] + 60, cy - 15));
                let far = theme::contrast(body, pane);
                let said = format!("{t:?} at {v} over #{paper:06x}: the lens {body:?} on {pane:?}, {far:.2}");
                if std::env::var_os("NOSBAR_READS").is_some() {
                    println!("{said}");
                }
                if far > 1.7 {
                    wrong.push(said);
                }
            }
        }
        theme::scoped(None);
        theme::scoped_palette(None);
        drop(own);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
