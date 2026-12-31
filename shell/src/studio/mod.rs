//! The recorder's window (`nosbar rec open|new|library`): the recordings and
//! the editor of one of them. Its own process, like the image editor, whose
//! widgets it is made of. App id `nosbar-recorder`.
//!
//! - `cut.rs`: the timeline as arithmetic; `geo.rs`: where things are in the
//!   finished frame. No drawing, no files.
//! - `app.rs`: what is open and what each action does to it; `keys.rs`: the
//!   actions and their shortcuts; `history.rs`: undo.
//! - `silences.rs`: what to take out where nothing happens.
//! - `focus.rs`: the keyboard on the controls; `walk.rs`, on what is on the
//!   timeline; `pressed.rs`: the keys that were pressed.
//! - `moments.rs`: where the webcam is not in its bubble.
//! - `preview.rs`: the frame on its own thread; `sound.rs`: what it sounds
//!   like; `media.rs`: strips of frames and waves; `fonts.rs`.
//! - `view.rs`, `stage.rs` (preview), `lanes.rs` (timeline), `side.rs`
//!   (panel), `shelf.rs` (recordings), `looks.rs` (what is kept to use in
//!   other videos), `ask.rs`: the widgets and their pointer.
//! - `outgoing.rs`: what an export takes on disk, the part of the video that
//!   goes out, and its file on the clipboard.
//!
//! What draws and exports is `services/recorder/render`, and the captions
//! come from `services/recorder/voice`.

pub mod app;
mod ask;
mod crop;
pub mod cut;
mod focus;
mod fonts;
pub mod geo;
pub mod history;
pub mod keys;
pub mod lanes;
mod looks;
mod media;
pub mod moments;
mod outgoing;
pub mod pressed;
mod preview;
mod shelf;
mod side;
mod silences;
mod sound;
mod stage;
mod view;
mod walk;

#[cfg(test)]
mod shots;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_keys;
#[cfg(test)]
mod tests_subs;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::i18n::tr;
use crate::services::recorder::render::{export, nearest, size, suggest, unmatted, Renderer};
use crate::services::recorder::voice::{models, transcribe};

use crate::services::recorder::library;

pub const CLASS: &str = "nosbar-recorder";
/// Of the icon font, as play is.
const PAUSE: &str = "\u{e39e}";
const EYE: &str = "\u{e220}";
const EYE_OFF: &str = "\u{e224}";
/// The verbs of `nosbar rec` that are this window's.
pub const VERBS: [&str; 4] = ["open", "new", "library", "keys"];

fn usage() -> &'static str {
    tr(
        "uso: nosbar rec open CARPETA\n\
       nosbar rec library|new\n\
       nosbar rec keys\n\
Edita una grabación (una carpeta NOMBRE.nosrec) o las muestra todas; `keys`,\n\
con los atajos del editor para cambiarlos.",
        "usage: nosbar rec open DIR\n\
       nosbar rec library|new\n\
       nosbar rec keys\n\
Edits a recording (a NAME.nosrec folder), or shows all of them; `keys`, with\n\
the shortcuts of the editor to change them.",
    )
}

/// `nosbar rec …` from the bar, on its own.
pub fn launch(args: &[&str]) -> Result<(), String> {
    let exe = crate::services::screenshot::own_exe()?;
    crate::services::util::spawn(&exe.to_string_lossy(), args)
}

/// How close a new zoom gets, put by hand or not. Only on the window's
/// thread, which is the one that has the settings.
fn close() -> f32 {
    crate::settings::current().get("recorder.zoom.scale").as_float().map_or(1.8, |v| v as f32)
}

/// How the zooms of a new video move. On the window's thread too.
fn motion() -> String {
    crate::settings::current().s("recorder.zoom.motion")
}

/// Tell the window that something a thread did is ready.
pub(crate) fn wake() {
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::bus::command(vec!["studio-wake".into()], tx);
}

#[derive(Debug, PartialEq)]
enum Cmd {
    Help,
    Open(PathBuf),
    Library,
    Keys,
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let dir = |s: &str| s.strip_prefix("file:").map_or_else(|| PathBuf::from(s), |_| crate::editor::portal::path_of(s).unwrap_or_else(|| s.into()));
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [_, "-h" | "--help" | "help"] => Ok(Cmd::Help),
        ["open", d] => Ok(Cmd::Open(dir(d))),
        ["library"] | ["new"] => Ok(Cmd::Library),
        ["keys"] => Ok(Cmd::Keys),
        _ => Err(usage().into()),
    }
}

/// /proc/PID/comm, so `pkill -x nosbar` (a bar restart) leaves it alone.
fn set_process_name() {
    let name = c"nosbar-recorder";
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr() as libc::c_ulong, 0, 0, 0) };
}

fn run(dir: Option<&Path>, keys: bool) -> Result<(), String> {
    set_process_name();
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    // The desktop says light or dark there, and the window follows it.
    let full = crate::session::full();
    let scheme = std::thread::spawn(move || full.then(crate::services::appearance::read).flatten());
    // The path stays right wherever the process goes.
    let dir = dir.map(|d| std::path::absolute(d).unwrap_or_else(|_| d.to_path_buf()));
    let project = dir.clone().map(|d| std::thread::spawn(move || library::read(&d)));
    crate::editor::load_settings(full);
    if let Some(scheme) = scheme.join().ok().flatten() {
        use crate::theme::Theme;
        crate::theme::set(if scheme == "dark" { Theme::Dark } else { Theme::Light });
    }
    crate::services::behind::own::start(crate::editor::app::WINDOW, app::SIZE);
    if full {
        crate::services::appearance::watch();
    } else {
        let _ = crate::ui::scale::global();
    }
    let mut st = app::Studio::new(full);
    let read = project.map(|t| t.join().unwrap_or_else(|_| Err("bad project".into())));
    match (dir, read) {
        (Some(d), Some(Ok(p))) => st.open(d, p)?,
        (Some(_), Some(Err(e))) => {
            // Opened from somewhere without a terminal: said in the window.
            eprintln!("nosbar: rec: {e}");
            st.failed(e);
        }
        _ => st.look(),
    }
    if keys {
        st.act(keys::Action::Keys);
    }
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::bus::command(vec!["studio-start".into()], tx);
    crate::ui::run(st)
}

pub fn main(args: &[String]) -> ExitCode {
    let result = match parse(args) {
        Ok(Cmd::Help) => {
            println!("{}", usage());
            Ok(())
        }
        Ok(Cmd::Open(dir)) => run(Some(&dir), false),
        Ok(Cmd::Library) => run(None, false),
        Ok(Cmd::Keys) => run(None, true),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: rec: {}", crate::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    }
}
