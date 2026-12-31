//! Review captures of the launcher and the emoji picker with this machine's
//! applications, written to `$SHOTS`. They change the global theme, so run
//! them alone: `SHOTS=dir scripts/dev/cargo-prueba test --lib launcher_shots -- --ignored --test-threads 1`.

use std::path::Path;

use super::super::ShellApp;
use super::{frame, Act, Page, NOTCH};
use crate::services::{apps, emoji};
use crate::settings as cfg;
use crate::theme::{self, Theme};
use crate::ui::{self, scale::Scale, App, KeyPress, Screen};

const SCREEN: Screen = Screen { width: 2048, height: 1280 };

fn shoot(app: &ShellApp, dir: &Path, name: &str, scale: f32) {
    let el = frame::view(&app.st, SCREEN).with(|s| s.background = Some(ui::Color::hex(0x5b7f95)));
    let path = dir.join(format!("{name}.png"));
    ui::render_to_png_scaled(el, 640, 460, Scale::new(scale), None, &path).unwrap();
}

#[test]
#[ignore = "captures for review"]
fn launcher_shots() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    apps::query("");
    emoji::prepare(35);
    ui::transition::set_motion(ui::transition::Motion::Off);
    for (theme, tag) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        theme::set(theme);
        let mut app = ShellApp::new();
        let mut go = |page, text: &'static str, keys: &[KeyPress], name: &str, scale| {
            app.update(super::super::Msg::Close(NOTCH));
            app.update(super::super::Msg::Notch(Act::Open(page)));
            if !text.is_empty() {
                let field = if page == Page::Emoji { "notch/emoji" } else { "notch/launcher" };
                app.update(super::super::Msg::Input(field, text.into()));
            }
            for k in keys {
                app.on_chord(NOTCH, ui::Chord { key: k, sym: 0, mods: 0, field: None, end: true });
            }
            shoot(&app, dir, &format!("{tag}-{name}"), scale);
        };
        use KeyPress::{Down, Right};
        go(Page::Launcher, "", &[], "apps", 1.25);
        go(Page::Launcher, "", &[Down, Down], "apps-2x", 2.0);
        go(Page::Launcher, "te", &[Down], "te", 1.25);
        go(Page::Launcher, "code", &[Right], "actions", 1.25);
        go(Page::Launcher, "200 + 15%", &[], "calc", 1.25);
        go(Page::Launcher, "> ls -la ~/src", &[], "run", 1.25);
        go(Page::Launcher, "emo", &[], "page", 1.25);
        go(Page::Launcher, "receta de mole", &[], "web", 1.25);
        go(Page::Emoji, "", &[Down, Right, Right], "emoji", 1.25);
        go(Page::Emoji, "corazon", &[], "emoji-search", 1.25);
    }
}

/// What the design has in its drawings, for the pictures and the measures.
fn drawn() -> ShellApp {
    use serde_json::json;
    let mut app = ShellApp::new();
    app.st.screen = SCREEN;
    let ago = |min: i64| chrono::Utc::now().timestamp() - 60 * min;
    app.st.topics.insert("clipboard", json!({"count": 4, "items": [
        {"id": 4, "type": "color", "preview": "#F75E7C", "mono": true, "color": [247, 94, 124, 255], "bytes": 7, "at": ago(4), "pinned": false},
        {"id": 3, "type": "code", "preview": "cargo build --release", "mono": true, "bytes": 21, "at": ago(4), "pinned": false},
        {"id": 2, "type": "link", "preview": "https://archlinux.org/packages", "domain": "archlinux.org", "bytes": 30, "at": ago(4), "pinned": true},
        {"id": 1, "type": "text", "preview": "Texto copiado", "bytes": 13, "at": ago(4), "pinned": false},
    ]}));
    app.st.topics.insert("shortcuts", super::keys::sample::shortcuts());
    app
}
/// The launcher, the emoji and the tools in their states, for `pages_glass`.
pub fn in_glass() -> Vec<(String, ShellApp)> {
    apps::query("");
    emoji::prepare(35);
    emoji::all();
    let open = |page: Page, text: &str, keys: &[KeyPress]| {
        let mut app = drawn();
        go(&mut app, page);
        if !text.is_empty() {
            app.update(super::super::Msg::Input(if page == Page::Emoji { "notch/emoji" } else { "notch/launcher" }, text.into()));
        }
        for k in keys {
            app.on_chord(NOTCH, ui::Chord { key: k, sym: 0, mods: 0, field: None, end: true });
        }
        app
    };
    use KeyPress::{Down, Right};
    let mut kinds = open(Page::Launcher, "", &[]);
    super::launcher::every_kind(&mut kinds.st, 1);
    [
        ("launcher-empty", open(Page::Launcher, "", &[])),
        ("launcher-results", open(Page::Launcher, "te", &[Down])),
        ("launcher-actions", open(Page::Launcher, "code", &[Right])),
        ("launcher-calculator", open(Page::Launcher, "200 + 15%", &[])),
        ("launcher-nothing", open(Page::Launcher, "zzqqxx", &[])),
        ("launcher-kinds", kinds),
        ("launcher-emoji", open(Page::Emoji, "", &[Down, Right, Right])),
        ("launcher-emoji-search", open(Page::Emoji, "heart", &[])),
        ("launcher-tools", open(Page::Tools, "", &[])),
    ]
    .map(|(name, app)| (name.to_owned(), app))
    .into()
}
fn go(app: &mut ShellApp, page: Page) {
    app.update(super::super::Msg::Close(NOTCH));
    app.update(super::super::Msg::Notch(Act::Open(page)));
}

/// The boxes of all that is clicked in the list on screen, in its order, in
/// logical px of a page at 1.25, and the size of the page.
fn clicked(app: &ShellApp, page: Page) -> ((f32, f32), Vec<(f32, f32, f32, f32)>) {
    use super::super::Msg;
    fn walk(e: &ui::Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<Vec<u32>>) {
        if !e.visible {
            return;
        }
        if e.on_click.is_some() || e.on_pointer.is_some() {
            out.push(path.clone());
        }
        for i in 0..ui::child_count(e) {
            let Some(c) = ui::child_at(e, i) else { continue };
            path.push(i as u32);
            walk(c, path, out);
            path.pop();
        }
    }
    ui::scale::viewing(Scale::new(1.25), || {
        let el = ui::tween::at_rest(|| page.view(&app.st, SCREEN));
        let (w, h) = page.size(&app.st, SCREEN);
        let mut paths = Vec::new();
        walk(&el, &mut Vec::new(), &mut paths);
        let paths: Vec<&[u32]> = paths.iter().map(Vec::as_slice).collect();
        ((w, h), ui::boxes(&el, w, h, &paths))
    })
}

/// What is clicked is as big as in the drawings (whose px are 1.25 to one of
/// these) and as far from what is beside it.
#[test]
fn they_measure_what_was_drawn() {
    ui::transition::set_motion(ui::transition::Motion::Off);
    let notes = crate::services::notes::TestDir::new("measures");
    for name in ["Una.md", "Dos.md"] {
        notes.put(name, "algo");
    }
    notes.load();
    emoji::all();
    let base = cfg::with(|s| s.clone());
    let mut s = base.clone();
    s.set("general.language", cfg::Val::Str("es".into())).unwrap();
    cfg::install(s);
    let mut app = drawn();
    // In px of the drawing: at most 2 off, which are its fractions.
    let near = |what: &str, is: (f32, f32), drawn: (f32, f32)| {
        let is = (is.0 * 1.25, is.1 * 1.25);
        assert!((is.0 - drawn.0).abs() <= 2.0 && (is.1 - drawn.1).abs() <= 2.0, "{what}: {is:?} and not {drawn:?}");
    };
    let apart = |what: &str, a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), drawn: f32| {
        let gap = if b.1 > a.1 + 1.0 { b.1 - a.1 - a.3 } else { b.0 - a.0 - a.2 } * 1.25;
        assert!((gap - drawn).abs() <= 1.0, "{what}: {gap} apart and not {drawn}");
    };
    // The window has 24 more across and 22 more down: its air, and its line on
    // the free sides.
    let window = |what: &str, (w, h): (f32, f32), drawn: (f32, f32)| near(what, (w + 24.0, h + 22.0), drawn);
    let size = |r: &(f32, f32, f32, f32)| (r.2, r.3);

    go(&mut app, Page::Launcher);
    super::launcher::six_apps(&mut app.st);
    let (page, all) = clicked(&app, Page::Launcher);
    window("launcher", page, (640.0, 487.0));
    assert_eq!(all.len(), 7);
    near("where you are", size(&all[0]), (538.0, 60.0));
    near("its arrow", size(&all[1]), (56.0, 60.0));
    near("a row", size(&all[2]), (598.0, 60.0));
    apart("the arrow", all[0], all[1], 4.0);
    apart("the rows", all[2], all[3], 4.0);

    go(&mut app, Page::Clipboard);
    let (page, all) = clicked(&app, Page::Clipboard);
    window("clipboard", page, (1210.0, 619.0));
    near("delete all", size(&all[0]), (60.0, 60.0));
    for i in 1..4 {
        near("a filter", size(&all[i]), (138.0, 60.0));
    }
    apart("the filters", all[1], all[2], 8.0);
    apart("delete all and the filters", all[0], all[3], 8.0);
    // Seven rows of 60, with 4 between them.
    near("the rows", size(&all[4]), (418.0, 7.0 * 64.0 - 4.0));
    super::clipboard::actions(&mut app.st);
    let (_, all) = clicked(&app, Page::Clipboard);
    let cells = &all[5..9];
    for (i, c) in cells.iter().enumerate() {
        near("what is done to a row", size(c), (60.0, 60.0));
        if i > 0 {
            apart("what is done to a row", cells[i - 1], *c, 4.0);
        }
    }

    go(&mut app, Page::Notes);
    let (page, all) = clicked(&app, Page::Notes);
    window("notes", page, (1210.0, 619.0));
    near("new", size(&all[0]), (60.0, 60.0));
    near("a note", size(&all[1]), (418.0, 60.0));
    apart("the notes", all[1], all[2], 4.0);
    near("pin", size(&all[3]), (60.0, 60.0));
    apart("pin and delete", all[3], all[4], 8.0);

    go(&mut app, Page::Emoji);
    let (page, all) = clicked(&app, Page::Emoji);
    window("emoji", page, (640.0, 527.0));
    near("the tone", size(&all[0]), (60.0, 60.0));
    near("an emoji", size(&all[1]), (56.2, 56.0));
    apart("the emoji", all[1], all[2], 4.0);
    let tabs = &all[all.len() - 9..];
    near("a group", size(&tabs[0]), (57.4, 56.0));
    apart("the groups", tabs[0], tabs[1], 4.0);

    go(&mut app, Page::Keys);
    let (page, all) = clicked(&app, Page::Keys);
    window("shortcuts", page, (1610.0, 736.0));
    near("a shortcut", size(&all[0]), (506.0, 56.0));
    apart("the columns", all[0], all[1], 8.0);
    apart("the rows", all[0], all[2], 4.0);
    near("change it", size(all.last().unwrap()), (60.0, 60.0));
    cfg::install(base);
}

/// Every list of the notch as the design draws it, dark and light:
/// `SHOTS=dir scripts/dev/cargo-prueba test --profile prueba --lib as_they_were_drawn -- --ignored --test-threads 1`
/// (`NOSBAR_SCALE=1.6` for another scale).
#[test]
#[ignore = "pictures"]
fn as_they_were_drawn() {
    use super::super::Msg;
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    let scale = Scale::new(std::env::var("NOSBAR_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.25));
    let notes = crate::services::notes::TestDir::new("drawn");
    notes.put("Súper.md", "Leche, café, tortillas");
    std::thread::sleep(std::time::Duration::from_millis(20));
    notes.put("Plantas del balcón.md", "Plantas del balcón\n- [x] comprar la tierra\n- [ ] cambiar la maceta\n- [ ] apuntar los riegos\n\n`agua` y **listo**\n");
    notes.load();
    emoji::prepare(35);
    ui::transition::set_motion(ui::transition::Motion::Off);
    let base = cfg::with(|s| s.clone());
    let mut s = base.clone();
    s.set("general.language", cfg::Val::Str("es".into())).unwrap();
    s.set("notch.enabled", cfg::Val::Str("on".into())).unwrap();
    cfg::install(s);
    for (theme, tag) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
        theme::set(theme);
        theme::scoped(Some((theme, theme::ColorStyle::Nosbar)));
        let mut app = drawn();
        let shot = |app: &ShellApp, name: &str, wide: u32| {
            ui::tween::forget("notch");
            let el = ui::scale::viewing(scale, || App::view(app, NOTCH, SCREEN));
            let el = ui::overlay(vec![ui::spacer().with(|s| s.background = Some(ui::Color::hex(0x7d0a22))), el]);
            let whole = ui::render_pixmap_scaled(el, SCREEN.width, 640, scale).unwrap();
            let (w, h) = ((wide as f32 * scale.factor()) as u32, whole.height());
            let mut cut = tiny_skia::Pixmap::new(w, h).unwrap();
            let x = (whole.width() - w) as i32 / 2;
            cut.draw_pixmap(-x, 0, whole.as_ref(), &Default::default(), Default::default(), None);
            cut.save_png(dir.join(format!("{name}-{tag}.png"))).unwrap();
        };
        go(&mut app, Page::Launcher);
        super::launcher::every_kind(&mut app.st, 0);
        shot(&app, "lanzador", 620);
        super::launcher::every_kind(&mut app.st, 3);
        shot(&app, "lanzador-otros", 620);
        go(&mut app, Page::Emoji);
        shot(&app, "emoji", 620);
        app.update(Msg::Notch(Act::Emoji(super::emoji::Act::ToneOfAll)));
        shot(&app, "emoji-tonos", 620);
        go(&mut app, Page::Clipboard);
        for (i, name) in ["color", "codigo", "enlace", "texto"].into_iter().enumerate() {
            if i > 0 {
                app.on_key(NOTCH, KeyPress::Down);
            }
            shot(&app, &format!("portapapeles-{name}"), 1060);
        }
        app.on_key(NOTCH, KeyPress::Up);
        super::clipboard::actions(&mut app.st);
        shot(&app, "portapapeles-acciones", 1060);
        app.update(Msg::Notch(Act::Clipboard(super::clipboard::Act::Rename)));
        shot(&app, "portapapeles-nombre", 1060);
        app.update(Msg::Notch(Act::Clipboard(super::clipboard::Act::Clear)));
        app.update(Msg::Notch(Act::Clipboard(super::clipboard::Act::Filter(crate::services::clipboard::Filter::Pinned))));
        shot(&app, "portapapeles-borrar", 1060);
        go(&mut app, Page::Notes);
        shot(&app, "notas", 1060);
        app.update(Msg::Notch(Act::Notes(super::notes::Act::Pin)));
        shot(&app, "notas-fijada", 1060);
        app.update(Msg::Notch(Act::Notes(super::notes::Act::Delete)));
        shot(&app, "notas-borrada", 1060);
        app.update(Msg::Notch(Act::Notes(super::notes::Act::Undelete)));
        go(&mut app, Page::Keys);
        shot(&app, "atajos", 1380);
        for (n, id) in super::keys::kinds(&app.st).into_iter().enumerate() {
            app.update(Msg::Notch(Act::Keys(super::keys::Act::Pick(id))));
            shot(&app, &format!("atajos-{}", n + 1), 1380);
        }
    }
    theme::scoped(None);
    cfg::install(base);
}

/// The first frame of each list and the ones of typing in it: what the
/// message, the view and all of its layout and paint take. Medians of many, in
/// ms: `scripts/dev/cargo-prueba test --profile prueba --lib first_frame -- --ignored --nocapture --test-threads 1`.
#[test]
#[ignore = "times"]
fn first_frame_and_typing() {
    use super::super::Msg;
    use serde_json::json;
    const ROUNDS: usize = 40;
    let notes = crate::services::notes::TestDir::new("times");
    for i in 0..60 {
        notes.put(&format!("Nota {i} de la semana.md"), "- [ ] regar las plantas\n- [x] sacar la basura\n\nEstuve leyendo **el libro** de `ayer`.\n");
    }
    notes.load();
    apps::query("");
    let kinds = ["text", "code", "link", "color"];
    let copies: Vec<_> = (0..300)
        .map(|i| json!({"id": i + 1, "type": kinds[i % 4], "preview": format!("algo copiado {i}"), "domain": "example.com", "mono": i % 4 == 1, "color": [247, 94, 124, 255], "bytes": 40 + i, "at": 1_700_000_000, "pinned": false}))
        .collect();
    ui::transition::set_motion(ui::transition::Motion::Off);
    let mut app = ShellApp::new();
    app.st.topics.insert("clipboard", json!({"count": copies.len(), "items": copies}));
    app.st.topics.insert("shortcuts", super::keys::sample::shortcuts());
    let pages = [
        (Page::Launcher, "notch/launcher", "term"),
        (Page::Emoji, "notch/emoji", "cora"),
        (Page::Clipboard, "notch/clipboard", ""),
        (Page::Notes, "notch/notes", "nota"),
        (Page::Keys, "notch/keys", "vent"),
    ];
    let frame = |app: &mut ShellApp, msg: Msg| {
        let t = std::time::Instant::now();
        app.update(msg);
        let update = t.elapsed();
        let el = App::view(app, NOTCH, SCREEN);
        let view = t.elapsed() - update;
        ui::render_pixmap_scaled(el, SCREEN.width, 640, Scale::new(1.25)).unwrap();
        [update, view, t.elapsed() - update - view].map(|d| d.as_secs_f64() * 1000.0)
    };
    let median = |all: &[[f64; 3]]| {
        let of = |i: usize| {
            let mut v: Vec<f64> = all.iter().map(|a| a[i]).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        format!("update {:5.2} view {:5.2} layout and paint {:5.2}", of(0), of(1), of(2))
    };
    for (page, field, text) in pages {
        let (mut first, mut typed) = (Vec::new(), Vec::new());
        for round in 0..ROUNDS + 5 {
            app.update(Msg::Close(NOTCH));
            let one = frame(&mut app, Msg::Notch(Act::Open(page)));
            // The first ones fill the caches of the letters and the icons.
            if round >= 5 {
                first.push(one);
            }
            for n in 1..=text.chars().count() {
                let one = frame(&mut app, Msg::Input(field, text.chars().take(n).collect()));
                if round >= 5 {
                    typed.push(one);
                }
            }
        }
        println!("{:10} first  {}", page.name(), median(&first));
        if !typed.is_empty() {
            println!("{:10} typing {}", page.name(), median(&typed));
        }
    }
}

/// The tabs, the lines of icons and the lists of the notch, in both palettes,
/// dark and light, under the bar on top and beside it:
/// `SHOTS=dir scripts/dev/cargo-prueba test --profile prueba --lib where_the_icons -- --ignored --test-threads 1`.
#[test]
#[ignore = "pictures"]
fn where_the_icons_of_the_notch_are() {
    use crate::theme::{ColorStyle, Palette};
    use serde_json::json;
    const SCREEN: Screen = Screen { width: 1920, height: 1200 };
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    ui::transition::set_motion(ui::transition::Motion::Off);
    let base = cfg::with(|s| s.clone());
    for (palette, p) in [(Palette::Nosbar, "nosbar"), (Palette::Midnight, "midnight")] {
        for (theme, t) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            for pos in ["top", "left"] {
                let mut s = base.clone();
                for (key, val) in [("notch.enabled", "on"), ("bar.position", pos), ("notch.palette", palette.as_str())] {
                    s.set(key, cfg::Val::Str(val.into())).unwrap();
                }
                cfg::install(s);
                theme::set(theme);
                theme::scoped(Some((theme, ColorStyle::Nosbar)));
                theme::scoped_palette(Some(palette));
                let mut app = super::widgets::shots::full(None);
                app.st.pos = if pos == "top" { super::super::BarPos::Top } else { super::super::BarPos::Left };
                app.st.topics.insert("rog", json!({"available": true}));
                app.st.topics.insert("leave", json!({"suspend": true, "hibernate": true}));
                app.st.topics.insert("wallpapers", json!({"count": 0, "rows": []}));
                let save = |app: &ShellApp, name: &str, window: &str| {
                    // The television is only one more size: once is enough.
                    let all = if (p, t) == ("nosbar", "dark") { &[4.0 / 3.0, 1.0][..] } else { &[4.0 / 3.0] };
                    for scale in all {
                        ui::tween::forget("notch");
                        let scale = Scale::new(*scale);
                        let el = ui::scale::viewing(scale, || App::view(app, window, SCREEN));
                        let page = ui::overlay(vec![ui::spacer().with(|s| s.background = Some(ui::Color::hex(0x5b6b8c))), el]);
                        let x = if scale == Scale::new(1.0) { "-1x" } else { "" };
                        let tall = if pos == "top" { 560 } else { SCREEN.height };
                        let path = dir.join(format!("{name}-{p}-{t}-{pos}{x}.png"));
                        ui::render_to_png_scaled(page, SCREEN.width, tall, scale, None, &path).unwrap();
                    }
                };
                for page in [Page::Widgets, Page::Wallpapers, Page::Power, Page::Tools] {
                    app.st.notch.page = Some(page);
                    save(&app, page.name(), NOTCH);
                }
                app.st.notch.page = Some(Page::Launcher);
                for (n, from) in [0, 8, 12].into_iter().enumerate() {
                    super::launcher::every_kind(&mut app.st, from);
                    save(&app, &format!("launcher-{n}"), NOTCH);
                }
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
    cfg::install(base);
}

/// Each icon of `ONLY` alone, at the size of `SIZES` (logical px) and the two
/// scales, white on black, for a sheet with numbers instead of names.
#[test]
#[ignore = "pictures"]
fn one_by_one() {
    let (Some(dir), Ok(only), Ok(sizes)) = (std::env::var_os("SHOTS"), std::env::var("ONLY"), std::env::var("SIZES")) else { return };
    let dir = Path::new(&dir);
    theme::set(Theme::Dark);
    for i in super::kit::ic::ALL.iter().filter(|i| only.split(',').any(|o| o == i.1)) {
        for size in sizes.split(',').map(|s| s.parse::<f32>().unwrap()) {
            for scale in [1.0, 4.0 / 3.0] {
                let side = size + 6.0;
                let e = super::kit::glyph(i.0, size).with(|s| (s.width, s.height, s.color) = (Some(side), Some(side), Some(ui::Color::hex(0xe8ecf4))));
                let e = ui::row(vec![e]).with(|s| s.background = Some(ui::Color::hex(0x0b0d12)));
                let path = dir.join(format!("{}-{size}-{scale:.2}.png", i.1.replace('/', "_")));
                ui::render_to_png_scaled(e, side as u32, side as u32, Scale::new(scale), None, &path).unwrap();
            }
        }
    }
}
