//! Presets: a look and a mode under a name (views/notch/pop_presets.rs).
//!
//! They live in `presets.json` beside the settings, with the four of
//! `factory` until the first change. Settings belong to the UI thread, so
//! the view reads and applies those in one go; the rest (commands of other
//! services, the wallpaper, the file) happens here, on one thread.
//!
//! Topic `presets`: the `Book`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub id: String,
    /// Empty: one of the factory's, named in the user's language.
    pub name: String,
    /// Setting → value. What it doesn't name stays as it is.
    pub settings: BTreeMap<String, Value>,
    /// Mode → state (`MODES` in the view), and the command that sets it.
    pub modes: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<PathBuf>,
    /// Its small picture, for the preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub presets: Vec<Preset>,
    /// The last one applied, and what it replaced.
    pub active: Option<String>,
    pub before: Option<Preset>,
    /// The active one before this one.
    pub last: Option<String>,
    /// The one just removed: where it was, and whether it was the active one.
    #[serde(skip)]
    pub gone: Option<(usize, Preset, bool)>,
}

/// The ones it comes with.
pub fn factory() -> Vec<Preset> {
    let make = |id: &str, settings: &[(&str, Value)], modes: &[(&str, &str)]| Preset {
        id: id.into(),
        settings: settings.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
        modes: modes.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
        ..Preset::default()
    };
    let look = |theme: &str, night: &str| {
        [
            ("bar.theme", Value::from(theme)),
            ("display.night_light", night.into()),
            ("animations.reduced", "auto".into()),
            ("animations.shadows", true.into()),
        ]
    };
    const CALM: &[(&str, &str)] = &[("dnd", "off"), ("caffeine", "off"), ("game", "off")];
    vec![
        make("night", &look("dark", "on"), CALM),
        make("light", &look("light", "off"), CALM),
        make("focus", &[("animations.reduced", true.into())], &[("dnd", "on"), ("caffeine", "on"), ("game", "off")]),
        make(
            "game",
            &[("animations.reduced", true.into()), ("animations.shadows", false.into()), ("animations.blur", false.into())],
            &[("dnd", "on"), ("caffeine", "on"), ("game", "on"), ("power", "performance")],
        ),
    ]
}

type Commands = Vec<Vec<String>>;
enum Job {
    /// Add it, or replace the one with its id. The wallpaper is the current one.
    Store(Preset),
    Rename(String, String),
    Remove(String),
    /// The last one removed comes back.
    Undelete,
    /// The view applied this preset over `before`: the commands left.
    Applied { id: String, before: Preset, run: Commands },
    /// The view put `before` back.
    Reverted(Commands),
}

fn file() -> PathBuf {
    crate::settings::config_dir().join("nosbar/presets.json")
}

fn load() -> Book {
    let text = std::fs::read(file()).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_else(|_| {
        if !text.is_empty() {
            // The next change writes over it.
            let _ = std::fs::copy(file(), file().with_extension("json.damaged"));
        }
        Book { presets: factory(), ..Book::default() }
    })
}

fn change(book: &mut Book, job: Job) -> Commands {
    let wallpaper = |path: &Option<PathBuf>| {
        path.iter().map(|p| vec!["wallpaper".into(), "file".into(), p.to_string_lossy().into_owned()]).collect::<Commands>()
    };
    match job {
        Job::Store(p) => {
            // What is on screen is what it says.
            book.active = Some(p.id.clone());
            match book.presets.iter_mut().find(|q| q.id == p.id) {
                Some(old) => *old = p,
                None => book.presets.push(p),
            }
            Vec::new()
        }
        Job::Rename(id, name) => {
            if let Some(p) = book.presets.iter_mut().find(|p| p.id == id) {
                p.name = name;
            }
            Vec::new()
        }
        Job::Remove(id) => {
            if let Some(i) = book.presets.iter().position(|p| p.id == id) {
                let active = book.active.take_if(|a| *a == id).is_some();
                book.gone = Some((i, book.presets.remove(i), active));
            }
            Vec::new()
        }
        Job::Undelete => {
            if let Some((i, p, active)) = book.gone.take() {
                if active && book.active.is_none() {
                    book.active = Some(p.id.clone());
                }
                book.presets.insert(i.min(book.presets.len()), p);
            }
            Vec::new()
        }
        Job::Applied { id, mut before, mut run } => {
            let next = book.presets.iter().find(|p| p.id == id).and_then(|p| p.wallpaper.clone());
            if next.is_none() || next == before.wallpaper {
                before.wallpaper = None;
            } else {
                run.extend(wallpaper(&next));
            }
            book.last = book.active.replace(id);
            book.before = Some(before);
            run
        }
        Job::Reverted(mut run) => {
            run.extend(wallpaper(&book.before.take().and_then(|b| b.wallpaper)));
            book.active = book.last.take();
            run
        }
    }
}

fn sender() -> &'static Mutex<Option<Sender<Job>>> {
    static T: OnceLock<Mutex<Option<Sender<Job>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}
fn send(job: Job) {
    if let Some(tx) = sender().lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(job);
    }
}

pub fn store(p: Preset) {
    send(Job::Store(p));
}
pub fn rename(id: &str, name: &str) {
    send(Job::Rename(id.into(), name.into()));
}
pub fn remove(id: &str) {
    send(Job::Remove(id.into()));
}
pub fn undelete() {
    send(Job::Undelete);
}
pub fn applied(id: &str, before: Preset, run: Commands) {
    send(Job::Applied { id: id.into(), before, run });
}
pub fn reverted(run: Commands) {
    send(Job::Reverted(run));
}

pub fn start() {
    let (tx, rx) = mpsc::channel();
    *sender().lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    std::thread::spawn(move || {
        let mut book = load();
        let publish = |b: &Book| {
            if let Ok(v) = serde_json::to_value(b) {
                crate::bus::publish("presets", &v);
            }
        };
        publish(&book);
        for mut job in rx {
            match &mut job {
                Job::Store(p) => {
                    (p.wallpaper, p.thumb) = super::wallpaper::current_with_thumb().unzip();
                }
                Job::Applied { before, .. } => before.wallpaper = super::wallpaper::current(),
                _ => {}
            }
            let run = change(&mut book, job);
            publish(&book);
            if let Ok(text) = serde_json::to_string_pretty(&book) {
                super::unsaved::check(("Presets", "Presets"), &crate::settings::write_atomic(&file(), &text));
            }
            for words in run {
                if let Err(e) = crate::ipc::dispatch(&words) {
                    eprintln!("nosbar: {}: {e}", words.join(" "));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_factory_names_real_settings() {
        for p in factory() {
            for (k, v) in &p.settings {
                assert!(crate::settings::val(k, v).is_some(), "{}: {k}", p.id);
            }
        }
    }

    #[test]
    fn apply_and_go_back() {
        let mut b = Book { presets: factory(), ..Book::default() };
        let sea = PathBuf::from("/w/sea.png");
        b.presets[0].wallpaper = Some(PathBuf::from("/w/moon.png"));
        let dnd = vec!["notify".to_owned(), "dnd".into(), "on".into()];
        let before = Preset { wallpaper: Some(sea.clone()), ..Preset::default() };
        // Focus has no wallpaper: going back leaves it alone.
        let run = change(&mut b, Job::Applied { id: "focus".into(), before: before.clone(), run: vec![dnd.clone()] });
        assert_eq!(run, [dnd]);
        assert_eq!(b.before.as_ref().unwrap().wallpaper, None);
        let run = change(&mut b, Job::Applied { id: "night".into(), before, run: vec![] });
        assert_eq!(run, [["wallpaper", "file", "/w/moon.png"]]);
        assert_eq!((b.active.as_deref(), b.last.as_deref()), (Some("night"), Some("focus")));
        let run = change(&mut b, Job::Reverted(vec![]));
        assert_eq!(run, [["wallpaper", "file", "/w/sea.png"]]);
        assert_eq!((b.active.as_deref(), &b.before), (Some("focus"), &None));
    }

    #[test]
    fn store_rename_and_remove() {
        let mut b = Book { presets: factory(), ..Book::default() };
        change(&mut b, Job::Store(Preset { id: "u1".into(), name: "A".into(), ..Preset::default() }));
        change(&mut b, Job::Store(Preset { id: "u1".into(), name: "B".into(), ..Preset::default() }));
        change(&mut b, Job::Rename("night".into(), "Moon".into()));
        assert_eq!((b.presets.len(), b.presets[4].name.as_str(), b.presets[0].name.as_str()), (5, "B", "Moon"));
        assert_eq!(b.active.as_deref(), Some("u1"));
        change(&mut b, Job::Remove("u1".into()));
        assert_eq!((b.presets.len(), &b.active), (4, &None));
        // Back in its place, and the one in use if nothing took over.
        change(&mut b, Job::Undelete);
        assert_eq!((b.presets.len(), b.presets[4].id.as_str(), b.active.as_deref()), (5, "u1", Some("u1")));
        change(&mut b, Job::Undelete);
        assert_eq!(b.presets.len(), 5);
        change(&mut b, Job::Remove("night".into()));
        change(&mut b, Job::Remove("u1".into()));
        change(&mut b, Job::Applied { id: "focus".into(), before: Preset::default(), run: vec![] });
        change(&mut b, Job::Undelete);
        assert_eq!((b.presets.last().unwrap().id.as_str(), b.active.as_deref()), ("u1", Some("focus")));
        let text = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Book>(&text).unwrap(), b);
    }
}
