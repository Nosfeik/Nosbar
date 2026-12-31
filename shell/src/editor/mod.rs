//! `nosbar screenshot edit [FILE]`: a native Gradia for the bar. Its
//! own process (like the lockscreen) with one regular window (WM_CLASS and
//! app id `nosbar-editor`) that edits one picture: Gradia's background
//! and image options, its drawing tools, crop, turn and flip, undo/redo,
//! zoom, and copy or save. Without FILE it starts empty: open, paste or drop
//! a picture. On GNOME it draws its own title bar (`ui/wayland/normal.rs`).
//!
//! - `frame.rs`: background, padding, radius, shadow, aspect, watermark.
//! - `annot.rs`: the annotations (pen, text, shapes, numbers...).
//! - `censor.rs`: hiding things for good.
//! - `tools.rs`: tools, shortcuts, palettes and their options.
//! - `render.rs` / `overlay.rs`: the canvas picture and editing aids.
//! - `pixels.rs`: scaling and copying big pictures on several threads.
//! - `export.rs`: the full-resolution result, its formats, save and copy.
//! - `portal.rs`: the desktop's file dialogs; `ocr.rs`: text in a picture.
//! - `app.rs`: state and keys; `canvas.rs`: pointer, zoom and crop;
//!   `view.rs`, `view_side.rs`, `view_tools.rs`: the widgets.
//! - `store.rs`: what is remembered between images (`editor.json`).

pub mod annot;
pub mod app;
pub mod canvas;
pub mod censor;
pub mod export;
pub mod frame;
pub mod history;
mod ocr;
pub mod overlay;
pub mod picker;
pub mod pixels;
pub mod portal;
pub mod render;
pub mod store;
pub mod text;
pub mod tools;
pub mod thumbs;
pub mod view;
pub mod view_side;
pub mod view_tools;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub use view::hash_of;

use crate::i18n::tr;
use crate::settings::{self, Settings};

pub const CLASS: &str = "nosbar-editor";

fn usage() -> &'static str {
    tr(
        "uso: nosbar screenshot edit [ARCHIVO]\n\
       nosbar screenshot edit [ARCHIVO] --render-preview SALIDA.png [--size WxH] [--scale S] [--light|--dark]\n\
Abre ARCHIVO (PNG, JPEG o WebP) en el editor de imágenes, o el editor vacío\n\
para abrir o pegar una. --render-preview lo dibuja en un PNG sin pantalla.",
        "usage: nosbar screenshot edit [FILE]\n\
       nosbar screenshot edit [FILE] --render-preview OUT.png [--size WxH] [--scale S] [--light|--dark]\n\
Opens FILE (PNG, JPEG or WebP) in the image editor, or an empty one to open\n\
or paste a picture. --render-preview draws the editor into a PNG without a\n\
display.",
    )
}

/// Tell the window that something a worker thread did is ready.
pub(crate) fn wake() {
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::bus::command(vec!["editor-wake".into()], tx);
}

#[derive(Debug, PartialEq)]
enum Cmd {
    Help,
    Edit(Option<PathBuf>),
    Preview { input: Option<PathBuf>, out: PathBuf, size: (u32, u32), scale: f32, light: Option<bool> },
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let mut input = None;
    let mut out = None;
    let mut size = (app::SIZE.0, app::SIZE.1);
    let mut scale = 1.0;
    let mut light = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a}: missing value"));
        match a.as_str() {
            "-h" | "--help" | "help" => return Ok(Cmd::Help),
            "--render-preview" => out = Some(PathBuf::from(val()?)),
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size: expected WxH")?;
                size = (w.parse().map_err(|_| "--size: bad width")?, h.parse().map_err(|_| "--size: bad height")?);
                if size.0 < 320 || size.1 < 240 || size.0 > 8192 || size.1 > 8192 {
                    return Err("--size: out of range".into());
                }
            }
            "--scale" => scale = val()?.parse().map_err(|_| "--scale: expected a number")?,
            "--light" => light = Some(true),
            "--dark" => light = Some(false),
            other if other.starts_with('-') => return Err(format!("edit: unknown argument {other}\n{}", usage())),
            other if input.is_none() => input = Some(PathBuf::from(other)),
            other => return Err(format!("edit: one file at a time ({other})")),
        }
    }
    // File managers may hand out a URI.
    let input = input.map(|p| p.to_str().and_then(portal::path_of).unwrap_or(p));
    Ok(match out {
        Some(out) => Cmd::Preview { input, out, size, scale, light },
        None => Cmd::Edit(input),
    })
}

/// /proc/PID/comm of the editor, so `pkill -x nosbar` (a bar restart)
/// leaves an open edit alone.
fn set_process_name() {
    let name = c"nosbar-editor";
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr() as libc::c_ulong, 0, 0, 0) };
}

/// The last value of a topic of the running bar.
fn asked(topic: &str) -> Option<serde_json::Value> {
    let reply = crate::ipc::try_daemon(&["dump".into(), topic.into()])?.ok()??;
    serde_json::from_str(&reply).ok()
}

/// The accent of the wallpaper, from the running bar, when Ajustes uses it.
fn wallpaper_accent(s: &Settings) -> Option<String> {
    if s.get("wallpaper.accent").as_bool() != Some(true) || s.style() == crate::theme::ColorStyle::Midnight {
        return None;
    }
    let v = asked("wallpaper_accent")?;
    let a = v["accent"].as_str()?;
    settings::ACCENTS.contains(&a).then(|| a.to_string())
}

/// Settings → Animations, as the bar has them: off or reduced, how fast, and
/// when the icons move.
/// Not its saver of a low battery, which only the bar knows about.
fn set_motion(s: &Settings) {
    crate::ui::transition::set_duration_factor(s.anim_duration());
    crate::ui::icon_motion::set_when(s.icons_move());
    crate::views::set_motion(s.effects(false));
}

/// Settings, language, theme, style and accent, like the bar. On GNOME the
/// theme is the desktop's (`keep_theme`: set apart).
pub(crate) fn load_settings(keep_theme: bool) -> Settings {
    let s = settings::load();
    settings::install(s.clone());
    crate::views::reads(&s);
    set_motion(&s);
    if !keep_theme {
        crate::theme::set(s.theme());
    }
    crate::theme::set_style(s.style());
    let accent = wallpaper_accent(&s).unwrap_or_else(|| s.accent());
    crate::theme::set_accent(&accent);
    // The editor wears the notch's look, with or without it.
    if settings::live() {
        let palette = s.palette();
        crate::theme::set_palette(palette);
        crate::theme::set_notch_accent(match palette.hue(&s.s("notch.palette_accent")) {
            Some(own) => own.color,
            None => crate::views::notch::wallpapers::accent_outside(&s.s("notch.accent"), asked),
        });
    }
    s
}

fn edit(path: Option<&Path>) -> Result<(), String> {
    set_process_name();
    // Where to save is worked out from it.
    let path = path.map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
    let path = path.as_deref();
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    // The desktop says light or dark there, and the window follows it.
    let full = crate::session::full();
    // All of it takes a moment: at the same time.
    std::thread::spawn(text::warm);
    let scheme = std::thread::spawn(move || full.then(crate::services::appearance::read).flatten());
    let (s, img) = std::thread::scope(|sc| {
        let img = path.map(|p| sc.spawn(move || frame::load(p)));
        (load_settings(full), img.map(|t| t.join().unwrap_or_else(|_| Err("bad picture".into()))))
    });
    if let Some(scheme) = scheme.join().ok().flatten() {
        use crate::theme::Theme;
        crate::theme::set(if scheme == "dark" { Theme::Dark } else { Theme::Light });
    }
    crate::services::behind::own::start(app::WINDOW, app::SIZE);
    if full {
        crate::services::appearance::watch();
    } else {
        let _ = crate::ui::scale::global();
    }
    let ed = match (path, img) {
        (Some(p), Some(Ok(img))) => app::Editor::new(p.to_path_buf(), img, &s),
        // Opened from the file manager: say it where it can be seen.
        (Some(_), Some(Err(e))) if full => {
            eprintln!("nosbar: screenshot edit: {e}");
            app::Editor::failed(&s)
        }
        (_, Some(Err(e))) => return Err(e),
        _ => app::Editor::nothing(&s),
    };
    if !ed.empty {
        // While the window is being made.
        render::warm(ed.cache.clone(), ed.job(1.0, 1.0));
    }
    // First thing the event loop does: arm the settings watch.
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::bus::command(vec!["editor-start".into()], tx);
    crate::ui::run(ed)
}

/// The editor of `input` as it opens, in a PNG.
fn preview(input: Option<&Path>, out: &Path, size: (u32, u32), scale: f32, light: Option<bool>) -> Result<(), String> {
    let s = load_settings(false);
    if let Some(light) = light {
        crate::theme::set(if light { crate::theme::Theme::Light } else { crate::theme::Theme::Dark });
    }
    let mut ed = match input {
        Some(p) => app::Editor::new(p.to_path_buf(), frame::load(p)?, &s),
        None => app::Editor::nothing(&s),
    };
    let sc = crate::ui::scale::Scale::new(scale);
    ed.fixed_scale = true;
    ed.ui.set(sc.factor());
    let el = crate::ui::scale::viewing(sc, || view::view(&ed, crate::ui::Screen { width: size.0, height: size.1 }));
    crate::ui::render_to_png_scaled(el, size.0, size.1, sc, None, out)
}

pub fn main(args: &[String]) -> ExitCode {
    let result = match parse(args) {
        Ok(Cmd::Help) => {
            println!("{}", usage());
            Ok(())
        }
        Ok(Cmd::Edit(path)) => edit(path.as_deref()),
        Ok(Cmd::Preview { input, out, size, scale, light }) => preview(input.as_deref(), &out, size, scale, light),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: screenshot edit: {}", crate::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_the_file_and_the_preview() {
        assert_eq!(parse(&args(&["/tmp/a.png"])), Ok(Cmd::Edit(Some("/tmp/a.png".into()))));
        assert_eq!(parse(&args(&["file:///tmp/a%20b.png"])), Ok(Cmd::Edit(Some("/tmp/a b.png".into()))));
        assert_eq!(parse(&args(&[])), Ok(Cmd::Edit(None)));
        assert_eq!(parse(&args(&["--help"])), Ok(Cmd::Help));
        assert!(parse(&args(&["a.png", "b.png"])).is_err());
        assert!(parse(&args(&["a.png", "--bogus"])).is_err());
        assert_eq!(
            parse(&args(&["a.png", "--render-preview", "o.png", "--size", "800x600", "--scale", "1.6", "--light"])),
            Ok(Cmd::Preview { input: Some("a.png".into()), out: "o.png".into(), size: (800, 600), scale: 1.6, light: Some(true) })
        );
    }
}
