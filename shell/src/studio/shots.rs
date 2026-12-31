//! The window with everything in it, a picture of each page, in the colors of
//! both palettes, dark and light:
//! `SHOTS=dir scripts/dev/cargo-prueba test --profile prueba --lib studio::shots -- --ignored --test-threads 1`.
//! `ONLY=pointer,zoom` leaves the rest out, `LANG_OF=en` is in English.

use std::path::{Path, PathBuf};

use super::app::{Ink, Msg, Sel, ShelfMsg, Studio, Tab};
use super::cut::tests::project;
use super::keys::Action;
use super::silences::Silences;
use crate::services::recorder::library::Item;
use crate::services::recorder::project::{Annot, AnnotKind, Line, Moment, MomentKind, Project, Sound, Zoom};
use crate::services::recorder::render::hush::Life;
use crate::theme::{self, ColorStyle, Palette, Theme};
use crate::ui::{self, scale::Scale, App, Screen};

fn full() -> Project {
    let mut p = project();
    p.clips[0].system = Some(0);
    p.clips[0].mic = Some(1);
    p.clips[0].camera = true;
    p.clips[0].cursor = true;
    let z = |at, auto, follow| Zoom { clip: 1, at, len: 1_800, scale: 2.0, x: 0.4, y: 0.4, auto, follow, ..Zoom::default() };
    p.zooms = vec![z(200, true, false), z(2_500, false, true), z(5_000, true, true), z(7_500, false, false)];
    let kinds = [AnnotKind::Text, AnnotKind::Arrow, AnnotKind::Image, AnnotKind::Blur];
    let one = |(i, k): (usize, &AnnotKind)| Annot {
        clip: 1,
        at: 2_200 * i as u64,
        len: 2_000,
        kind: *k,
        x: 0.1,
        y: 0.1,
        w: 0.3,
        h: 0.2,
        size: 0.08,
        strength: 0.5,
        text: "Hola".into(),
        file: "/a/logo.png".into(),
        ..Default::default()
    };
    p.annots = kinds.iter().enumerate().map(one).collect();
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 2_000, text: "una línea".into(), ..Default::default() }];
    p.captions.on = true;
    p.sounds = vec![Sound { file: "/a/musica.mp3".into(), to: 5_000, volume: 1.0, ..Default::default() }];
    p.cursor.show = true;
    p.cursor.click = "ripple".into();
    p.camera.show = true;
    p.camera.react = "shrink".into();
    p.moments = vec![Moment { clip: 1, at: 1_000, len: 3_000, how: MomentKind::Full }, Moment { clip: 1, at: 6_000, len: 2_500, how: MomentKind::Hidden }];
    p.camera.crop = [0.1, 0.1, 0.6, 0.8];
    p
}

fn open() -> Studio {
    let mut st = Studio::new(false);
    st.open("/tmp/none.nosrec".into(), full()).unwrap();
    st.missing.clear();
    st.models = vec![("tiny".into(), 77_700_000, false), ("base".into(), 147_900_000, true), ("small".into(), 487_600_000, false)];
    st.at = 3_000.0;
    st
}

/// A page: its name and how to get to it.
type Page = (&'static str, fn(&mut Studio));

fn ground(st: &mut Studio, kind: &'static str) {
    st.edit("b", |p| {
        p.frame.background = kind.into();
        if kind == "gradient" {
            p.frame.colors = vec!["#3584e4".into(), "#c061cb".into(), "#f6d32d".into()];
        }
    });
}

fn shelf(st: &mut Studio) {
    let day = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_798_000_000);
    let one = |(i, name): (usize, &str)| Item { dir: PathBuf::from(format!("/a/{name}")), name: name.into(), len: 24_000, when: day, sound: i != 1, camera: i != 2, uses: Vec::new(), size: 48_000_000 << i, out: (i == 0).then_some(day), group: if i == 2 { "Familia".into() } else { String::new() } };
    st.shelf.items = Some(["Demo de la app", "Tutorial corto", "Vertical"].into_iter().enumerate().map(one).collect());
    let _ = st.update(Msg::Shelf(ShelfMsg::Hover("/a/Tutorial corto".into(), true)));
}

/// Some keys in its recording.
fn typed(st: &mut Studio) {
    use crate::services::recorder::render::keys::{Pressed, What};
    st.edit("t", |p| (p.clips[0].cursor, p.clips[0].dir) = (true, "/none/typed".into()));
    st.missing.clear();
    let key = |t: f64, name: &str, mods: &str| Pressed { t, what: What::Key { name: name.into(), mods: mods.into(), rep: false } };
    let mut keys = vec![key(1000.0, "p", "ctrl+shift"), key(2600.0, "left", ""), key(2800.0, "left", ""), key(3000.0, "left", ""), key(4600.0, "enter", ""), key(6500.0, "tab", "alt")];
    keys.extend("nmap".chars().enumerate().map(|(i, c)| Pressed { t: 8000.0 + 100.0 * i as f64, what: What::Text(c.to_string()) }));
    *st.typed.borrow_mut() = super::pressed::Read::with("/none/typed", keys);
}

const PAGES: &[Page] = &[
    ("key", |st| {
        typed(st);
        let clip = st.p.clips[0].id;
        st.edit("h", |p| p.keys.out.push(crate::services::recorder::project::KeyOut { clip, at: 4600, gone: false }));
        st.missing.clear();
        st.select(Sel::Key { clip, at: 1000 });
    }),
    ("captions-keys", |st| {
        typed(st);
        st.tab = Tab::Captions;
    }),
    ("drop-keys", |st| {
        typed(st);
        st.act(Action::DropKeys);
    }),
    ("background", |_| {}),
    ("gradient", |st| ground(st, "gradient")),
    ("color", |st| ground(st, "color")),
    ("image", |st| ground(st, "image")),
    ("video", |st| ground(st, "video")),
    ("sides", |st| st.sides = true),
    ("pointer", |st| st.tab = Tab::Pointer),
    ("only-clicks", |st| {
        st.edit("c", |p| p.cursor.set_show(false));
        st.tab = Tab::Pointer;
    }),
    ("only-pointer", |st| {
        st.edit("c", |p| p.cursor.set_clicks(false));
        st.tab = Tab::Pointer;
    }),
    ("no-pointer", |st| {
        st.edit("c", |p| p.clips.iter_mut().for_each(|c| c.cursor = false));
        st.tab = Tab::Pointer;
    }),
    ("camera", |st| st.tab = Tab::Camera),
    ("camera-room-get", |st| {
        st.edit("r", |p| p.camera.room = "blur".into());
        (st.tab, st.room.missing) = (Tab::Camera, true);
    }),
    ("camera-room-blur", |st| {
        st.edit("r", |p| p.camera.room = "blur".into());
        (st.tab, st.room.model) = (Tab::Camera, true);
        st.matting = Some(super::app::Job { done: 0.42, since: std::time::Instant::now(), stop: Default::default() });
    }),
    ("camera-room-none", |st| {
        st.edit("r", |p| p.camera.room = "none".into());
        (st.tab, st.room.model) = (Tab::Camera, true);
    }),
    ("no-camera", |st| {
        st.edit("c", |p| p.clips[0].camera = false);
        st.tab = Tab::Camera;
    }),
    ("captions", |st| st.tab = Tab::Captions),
    ("captions-mark", |st| {
        st.tab = Tab::Captions;
        st.edit("w", |p| p.captions.spoken = "mark".into());
    }),
    ("captions-none", |st| {
        st.tab = Tab::Captions;
        st.edit("w", |p| p.captions = Default::default());
    }),
    ("export", |st| st.tab = Tab::Export),
    ("exported", |st| {
        st.edit("e", |p| p.export.format = "gif".into());
        st.exported = Some("/a/Demo.gif".into());
        st.tab = Tab::Export;
    }),
    ("piece", |st| st.select(Sel::Piece(0))),
    ("muted", |st| {
        st.select(Sel::Piece(0));
        st.act(Action::Mute);
    }),
    ("zoom", |st| st.select(Sel::Zoom(1))),
    ("suggested", |st| st.select(Sel::Zoom(0))),
    ("moment", |st| st.select(Sel::Moment(0))),
    ("text", |st| st.select(Sel::Annot(0))),
    ("arrow", |st| st.select(Sel::Annot(1))),
    ("blur", |st| st.select(Sel::Annot(3))),
    ("line", |st| st.select(Sel::Line(0))),
    ("sound", |st| st.select(Sel::Sound(0))),
    ("menu-piece", |st| {
        st.select(Sel::Piece(0));
        st.open_menu((300.0, 80.0));
    }),
    ("menu-zoom", |st| {
        st.select(Sel::Zoom(0));
        st.open_menu((300.0, 80.0));
    }),
    ("menu-more", |st| drop(st.update(Msg::MenuAt(super::app::Of::More, (900.0, 48.0))))),
    ("shortcuts", |st| {
        st.act(Action::Keys);
        st.rebind = Some(Action::Split);
    }),
    ("crop", |st| drop(st.update(Msg::Crop(true)))),
    ("crop-shape", |st| {
        drop(st.update(Msg::Crop(true)));
        drop(st.update(Msg::Cropping(super::crop::Set::Shape(2))));
    }),
    ("freeze", |st| st.act(Action::Freeze)),
    ("silences", |st| {
        let life = Life { len: 10_000.0, voice: vec![(900.0, 3_100.0), (5_200.0, 7_000.0)], hand: vec![(3_600.0, 3_900.0)] };
        st.silences = Some(Silences { life: [(1, std::sync::Arc::new(life))].into(), ..Default::default() });
    }),
    ("no-panel", |st| {
        st.panel = false;
        st.playing = true;
    }),
    ("colors", |st| {
        st.tab = Tab::Pointer;
        drop(st.update(Msg::Pick(Ink::Click)));
    }),
    ("looks", |st| {
        st.act(Action::Looks);
        some_looks(st);
    }),
    ("library-looks", |st| {
        st.library = true;
        shelf(st);
        st.shelf.pick(Path::new("/a/Vertical"));
        some_looks(st);
        st.act(Action::Looks);
        some_looks(st);
    }),
    ("library", |st| {
        st.library = true;
        shelf(st);
    }),
    ("library-chosen", |st| {
        st.library = true;
        shelf(st);
        st.shelf.pick(Path::new("/a/Vertical"));
        st.shelf.mark_picked();
        st.shelf.pick(Path::new("/a/Demo de la app"));
        st.shelf.mark_picked();
    }),
    ("library-folders", |st| {
        st.library = true;
        shelf(st);
        st.shelf.pick(Path::new("/a/Demo de la app"));
        st.ask_where();
    }),
    ("library-delete", |st| {
        st.library = true;
        shelf(st);
        st.shelf.mark_all();
        st.shelf.ask_delete();
    }),
    ("out-part", |st| {
        st.tab = Tab::Export;
        let long = super::cut::length(&st.p);
        st.edit("mark", |p| super::cut::mark(p, false, long * 0.2));
        st.edit("mark", |p| super::cut::mark(p, true, long * 0.7));
        st.weighed = Some(super::outgoing::Weight { of: st.p.clone(), own: 8_400_000, mp4: None });
    }),
    ("out-gif", |st| {
        st.tab = Tab::Export;
        st.edit("g", |p| crate::services::recorder::formats::encode(p, "gif"));
        st.weighed = Some(super::outgoing::Weight { of: st.p.clone(), own: 31_000_000, mp4: Some(8_400_000) });
    }),
    ("out-webm", |st| {
        st.tab = Tab::Export;
        st.edit("g", |p| crate::services::recorder::formats::encode(p, "webm"));
        st.also = vec!["reels", "square"];
        st.weighed = Some(super::outgoing::Weight { of: st.p.clone(), own: 3_100_000, mp4: Some(8_400_000) });
    }),
    ("menu-tile", |st| {
        st.library = true;
        shelf(st);
        st.shelf.pick(Path::new("/a/Vertical"));
        st.menu = Some(super::app::Menu { of: super::app::Of::Tile, at: (300.0, 120.0) });
    }),
    ("menu-library", |st| {
        st.library = true;
        shelf(st);
        let _ = st.update(Msg::MenuAt(super::app::Of::More, (900.0, 48.0)));
    }),
    ("dropping", |st| st.shelf.dropping = true),
];

/// The first is the one it has, the second for the new recordings.
fn some_looks(st: &mut Studio) {
    use crate::services::recorder::looks::{Look, Named};
    let mut q = (*st.p).clone();
    let mine = Look::of(&q);
    q.frame.radius = 0.08;
    let of = |name: &str, look: &Look| Named { name: name.into(), look: look.clone() };
    st.looks.set(vec![of("Demo", &mine), of("Clases de los viernes por la tarde", &Look::of(&q)), of("Reels", &Look::of(&q))]);
    let mut s = crate::settings::current();
    s.set("recorder.look.default", crate::settings::Val::Str("Reels".into())).unwrap();
    crate::settings::install(s);
}

/// As `notch::scales::what_is_said_fits_in_both_languages`, of the editor.
#[test]
fn what_is_said_fits_in_both_languages() {
    let ours = crate::i18n::tests::ours();
    let screen = Screen { width: 1280, height: 820 };
    let mut found = std::collections::BTreeMap::new();
    ui::transition::set_motion(ui::transition::Motion::Off);
    for lang in ["en", "es"] {
        let mut words = crate::settings::Settings::builtin();
        words.set("general.language", crate::settings::Val::Str(lang.into())).unwrap();
        crate::settings::install(words);
        for (name, to) in PAGES {
            let mut st = open();
            to(&mut st);
            let _ = ui::tween::at_rest(|| st.view("editor", screen));
            for scale in [1.0, 1.25] {
                for (text, by) in ui::fit::tight(|| ui::tween::at_rest(|| st.view("editor", screen)), (1280.0, 820.0), scale) {
                    if ours(&text) {
                        found.entry((lang, text)).or_insert_with(|| format!("{by:.0} px, {name} at {scale}"));
                    }
                }
            }
        }
    }
    let found: Vec<_> = found.into_iter().map(|((lang, text), at)| format!("{lang} {text:?}: {at}")).collect();
    assert!(found.is_empty(), "{} texts:\n{}", found.len(), found.join("\n"));
}

#[test]
#[ignore = "pictures"]
fn every_page() {
    let Some(dir) = std::env::var_os("SHOTS") else { return };
    let dir = Path::new(&dir);
    let only = std::env::var("ONLY").unwrap_or_default();
    let of = |name: &str| only.is_empty() || only.split(',').any(|o| name.contains(o));
    let mut words = crate::settings::Settings::builtin();
    words.set("general.language", crate::settings::Val::Str(std::env::var("LANG_OF").unwrap_or("es".into()))).unwrap();
    crate::settings::install(words);
    ui::transition::set_motion(ui::transition::Motion::Off);
    for (palette, p) in [(Palette::Nosbar, "nosbar"), (Palette::Midnight, "midnight"), (Palette::Glass, "glass")] {
        for (theme, t) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            let tag = format!("{p}-{t}");
            theme::scoped(Some((theme, ColorStyle::Nosbar)));
            theme::scoped_palette(Some(palette));
            for (name, to) in PAGES.iter().filter(|x| of(&format!("{}-{tag}", x.0))) {
                let mut st = open();
                to(&mut st);
                let screen = Screen { width: 1280, height: 900 };
                // Twice: the first one says how wide the lanes are.
                let _ = ui::tween::at_rest(|| st.view("editor", screen));
                let el = ui::tween::at_rest(|| st.view("editor", screen));
                ui::render_to_png_scaled(el, 1280, 900, Scale::new(4.0 / 3.0), None, &dir.join(format!("{name}-{tag}.png"))).unwrap();
            }
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}
