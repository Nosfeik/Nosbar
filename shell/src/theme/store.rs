//! The themes of files: `themes/<slug>.toml` beside the settings. They are read
//! once and kept, each in its place (`Palette::Own`), so a view asks for a color
//! of one as it does for one of the shell's. A file that is broken is not a theme:
//! what names it falls back to the first palette, and `list` says what is wrong.

use super::derive::{self, Nudge};
use super::palette::{Palette, Tones};
use super::skin::{Broken, Modes, Skin, Surface, Why};
use super::veil::Veils;
use crate::settings as cfg;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock, RwLock};

/// A theme and all its colors.
pub struct Loaded {
    pub skin: Skin,
    /// The ones that are not the ones it says.
    pub nudges: Vec<Nudge>,
    pub surface: Surface,
    /// What is on its panes, if they are glass.
    pub(super) veils: Veils,
    tones: Arc<Tones>,
    sharp: OnceLock<Arc<Tones>>,
}

impl Loaded {
    pub fn new(skin: Skin) -> Self {
        let made = derive::make(&skin);
        Self { skin, nudges: made.nudges, surface: made.surface, veils: made.veils, tones: Arc::new(made.tones), sharp: OnceLock::new() }
    }
    pub fn tones(&self) -> &Arc<Tones> {
        &self.tones
    }
    pub(super) fn sharp(&self) -> &Arc<Tones> {
        self.sharp.get_or_init(|| Arc::new(derive::sharp(&self.tones)))
    }
}

struct Slot {
    slug: &'static str,
    /// The folder of its file: each test has its own.
    home: Option<PathBuf>,
    now: Result<Arc<Loaded>, Broken>,
    /// The file as it was read or written last.
    text: String,
}

static SLOTS: RwLock<Vec<Slot>> = RwLock::new(Vec::new());
/// One more with each change of any of them.
static TURN: AtomicU64 = AtomicU64::new(1);

/// In a terminal, what is wrong with a file is said when it is asked about, not with each
/// thing that is done to another one.
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(super) fn quiet() {
    QUIET.store(true, Ordering::Relaxed);
}

fn slots() -> std::sync::RwLockReadGuard<'static, Vec<Slot>> {
    SLOTS.read().unwrap_or_else(|e| e.into_inner())
}

/// For what keeps something made from the colors.
pub fn turn() -> u64 {
    TURN.load(Ordering::Relaxed)
}

/// What a place has when its theme went away under it.
fn fallback() -> Arc<Loaded> {
    static ONE: LazyLock<Arc<Loaded>> = LazyLock::new(|| Arc::new(Loaded::new(Skin::of(Palette::Nosbar))));
    ONE.clone()
}

/// `f` of the theme in that place. It is asked for many times in a frame: each
/// thread keeps the last one.
pub(super) fn with<R>(i: u8, f: impl FnOnce(&Loaded) -> R) -> R {
    type Kept = Option<(u8, u64, Arc<Loaded>)>;
    thread_local! {
        static LAST: RefCell<Kept> = const { RefCell::new(None) };
    }
    LAST.with(|last| {
        let turn = turn();
        let kept = last.borrow().as_ref().filter(|(j, t, _)| (*j, *t) == (i, turn)).map(|k| k.2.clone());
        let one = kept.unwrap_or_else(|| {
            let one = slots().get(usize::from(i)).and_then(|s| s.now.as_ref().ok().cloned()).unwrap_or_else(fallback);
            *last.borrow_mut() = Some((i, turn, one.clone()));
            one
        });
        f(&one)
    })
}

pub(super) fn slug(i: u8) -> &'static str {
    slots().get(usize::from(i)).map_or("", |s| s.slug)
}
pub(super) fn name(i: u8) -> String {
    with(i, |l| l.skin.name.clone())
}
pub(super) fn modes(i: u8) -> Modes {
    with(i, |l| l.skin.modes)
}

/// A name a file can have, and `notch.palette` too.
pub fn is_slug(s: &str) -> bool {
    (1..=48).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The theme of that name, read now if nobody did.
pub fn find(slug: &str) -> Option<Palette> {
    if !is_slug(slug) {
        return None;
    }
    let look = || {
        let all = slots();
        let at = all.iter().position(|s| s.slug == slug);
        at.map(|i| (i, all[i].now.is_ok()))
    };
    // It is let go of before the file is read: that writes in the same place, and whoever
    // starts with a theme of a file in use would wait for itself.
    let mut known = look();
    if known.is_none() {
        // Nor it is looked for again until `refresh`.
        read(slug);
        known = look();
    }
    known.filter(|(_, good)| *good).and_then(|(i, _)| Some(Palette::Own(u8::try_from(i).ok().filter(|i| *i < 250)?)))
}

pub fn loaded(slug: &str) -> Option<Arc<Loaded>> {
    slots().iter().find(|s| s.slug == slug).and_then(|s| s.now.as_ref().ok().cloned())
}

/// Every file there is, by its name: the theme, or what is wrong with it.
pub fn list() -> Vec<(&'static str, Result<Arc<Loaded>, Broken>)> {
    let home = dir();
    let there = |s: &&Slot| s.home == home && !matches!(&s.now, Err(Broken { why: Why::File(_), .. }));
    let mut all: Vec<_> = slots().iter().filter(there).map(|s| (s.slug, s.now.clone())).collect();
    all.sort_by_key(|(slug, now)| (now.as_ref().map_or_else(|_| (*slug).to_owned(), |l| l.skin.name.to_lowercase()), *slug));
    all
}

fn put(slug: &str, text: String, now: Result<Arc<Loaded>, Broken>) {
    let mut all = SLOTS.write().unwrap_or_else(|e| e.into_inner());
    match all.iter_mut().find(|s| s.slug == slug) {
        Some(s) => (s.text, s.now, s.home) = (text, now, dir()),
        // One for each name there was, for as long as the shell runs.
        None => all.push(Slot { slug: Box::leak(slug.to_owned().into_boxed_str()), home: dir(), text, now }),
    }
    drop(all);
    TURN.fetch_add(1, Ordering::Relaxed);
}

// ---------------------------------------------------------------- files

#[cfg(test)]
thread_local! {
    /// Where the files of this test are. Without it there are none.
    static HERE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}
#[cfg(test)]
pub fn scoped_dir(dir: Option<PathBuf>) {
    HERE.with(|h| *h.borrow_mut() = dir);
}

pub fn dir() -> Option<PathBuf> {
    #[cfg(test)]
    return HERE.with(|h| h.borrow().clone());
    #[cfg(not(test))]
    return cfg::path().parent().map(|p| p.join("themes"));
}
fn file(slug: &str) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{slug}.toml")))
}
/// Where the ones that were deleted wait to be asked for again.
fn bin(slug: &str) -> Option<PathBuf> {
    dir().map(|d| d.join(".deleted").join(format!("{slug}.toml")))
}

/// A theme is a page of text: nothing longer is one.
const MOST: u64 = 256 * 1024;

pub fn text_of(path: &Path) -> Result<String, Broken> {
    let broken = |e: String| Broken { line: 0, why: Why::File(e) };
    let long = std::fs::metadata(path).map_err(|e| broken(e.to_string()))?;
    if !long.is_file() || long.len() > MOST {
        return Err(broken(cfg::tr("no es un tema", "it is not a theme").into()));
    }
    let bytes = std::fs::read(path).map_err(|e| broken(e.to_string()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn read(slug: &str) {
    let Some(path) = file(slug) else { return };
    let text = text_of(&path);
    let known = slots().iter().any(|s| s.slug == slug && s.now.is_ok() && text.as_ref().is_ok_and(|t| *t == s.text));
    if known {
        return;
    }
    let now = text.clone().and_then(|t| Skin::parse(&t));
    if let Err(e) = &now {
        // One that is not there was never written, or was deleted.
        if !QUIET.load(Ordering::Relaxed) && (!matches!(e.why, Why::File(_)) || path.exists()) {
            eprintln!("nosbar: {}: {e}", path.display());
        }
    }
    let named = now.map(|mut s| {
        if s.name.is_empty() {
            s.name = slug.to_owned();
        }
        Arc::new(Loaded::new(s))
    });
    put(slug, text.unwrap_or_default(), named);
}

/// Look at the folder again: what is new, what somebody wrote in one, and what is
/// not there any more.
pub fn refresh() {
    let Some(home) = dir() else { return };
    let found = std::fs::read_dir(&home).into_iter().flatten().flatten().filter_map(|f| {
        let path = f.path();
        let slug = path.file_stem()?.to_str()?.to_owned();
        (path.extension()? == "toml" && is_slug(&slug) && !Palette::NAMES.contains(&slug.as_str())).then_some(slug)
    });
    let mut all: Vec<String> = found.collect();
    let known: Vec<String> = slots().iter().filter(|s| s.now.is_ok() && s.home.as_ref() == Some(&home)).map(|s| s.slug.to_owned()).collect();
    all.extend(known);
    all.sort();
    all.dedup();
    all.iter().for_each(|s| read(s));
}

/// `skin` is what that theme is, in the screen and not yet in its file: a color on
/// the move.
pub fn show(slug: &str, skin: Skin) {
    let text = slots().iter().find(|s| s.slug == slug).map(|s| s.text.clone()).unwrap_or_default();
    put(slug, text, Ok(Arc::new(Loaded::new(skin))));
}

/// The same, and in its file.
pub fn save(slug: &str, skin: Skin) -> Result<(), String> {
    let text = skin.to_toml();
    let done = file(slug).map_or(Ok(()), |f| cfg::write_atomic(&f, &text));
    // What could not be written is not what its file says.
    let text = if done.is_ok() { text } else { String::new() };
    put(slug, text, Ok(Arc::new(Loaded::new(skin))));
    done
}

/// What is on the screen of that theme is what its file was told.
pub fn is_saved(slug: &str) -> bool {
    slots().iter().find(|s| s.slug == slug).is_some_and(|s| s.now.as_ref().is_ok_and(|l| l.skin.to_toml() == s.text))
}

/// A file name for a theme called `name`, that no other has.
fn free(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(40);
    let slug = match slug.trim_end_matches('-') {
        "" => "theme",
        s => s,
    };
    let taken = |s: &str| {
        Palette::NAMES.contains(&s) || slots().iter().any(|o| o.slug == s && o.now.is_ok()) || [file(s), bin(s)].into_iter().flatten().any(|f| f.exists())
    };
    std::iter::once(slug.to_owned()).chain((2..).map(|n| format!("{slug}-{n}"))).find(|s| !taken(s)).unwrap_or_default()
}

/// `name`, or with a number after it if there is one called so.
pub fn free_name(name: &str) -> String {
    let taken = |n: &str| Palette::ALL.iter().any(|p| p.label() == n) || list().iter().any(|(_, l)| l.as_ref().is_ok_and(|l| l.skin.name == n));
    std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{name} {n}"))).find(|n| !taken(n)).unwrap_or_default()
}

/// A new one. Its file's name, which is what `notch.palette` says from then on.
pub fn create(mut skin: Skin) -> Result<String, String> {
    if skin.name.is_empty() {
        skin.name = free_name(cfg::tr("Mi tema", "My theme"));
    }
    // Nobody else takes that name between looking for it and having it.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let slug = free(&skin.name);
    save(&slug, skin)?;
    Ok(slug)
}

/// Out of the list, and its file where `restore` finds it.
pub fn remove(slug: &str) -> Result<(), String> {
    if let (Some(from), Some(to)) = (file(slug), bin(slug)) {
        let of = |e: std::io::Error| format!("{}: {e}", from.display());
        std::fs::create_dir_all(to.parent().unwrap_or(&to)).map_err(of)?;
        std::fs::rename(&from, &to).map_err(of)?;
    }
    put(slug, String::new(), Err(Broken { line: 0, why: Why::File(String::new()) }));
    Ok(())
}

/// What `remove` took, back as it was.
pub fn restore(slug: &str, skin: Skin) -> Result<(), String> {
    save(slug, skin)?;
    if let Some(f) = bin(slug) {
        let _ = std::fs::remove_file(f);
    }
    Ok(())
}

/// The theme of that name or of that file's name, one of the shell's too.
pub fn by_name(name: &str) -> Option<(String, Skin)> {
    if let Some(p) = Palette::ALL.iter().find(|p| p.as_str() == name || p.label().eq_ignore_ascii_case(name)) {
        return Some((p.as_str().into(), Skin::of(*p)));
    }
    let all = list();
    let is = |by: &dyn Fn(&'static str, &Loaded) -> bool| all.iter().find_map(|(s, l)| l.as_ref().ok().filter(|l| by(s, l)).map(|l| ((*s).to_owned(), l.skin.clone())));
    is(&|s, _| s == name).or_else(|| is(&|_, l| l.skin.name.to_lowercase() == name.to_lowercase()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::skin::Side;
    use super::*;

    /// A folder of its own for the files of a test, gone after it.
    pub struct Here(PathBuf);
    impl Here {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nosbar-themes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            scoped_dir(Some(dir.clone()));
            Self(dir)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Here {
        fn drop(&mut self) {
            scoped_dir(None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A glass of a person's, as clear as the end of its slider is (a lens with no frost): the one of
    /// the shell with that and nothing else. For as long as the folder is there.
    pub fn lens(name: &str) -> (Here, Palette) {
        let mut is = Skin::of(Palette::Glass).surface;
        is.set_clear(1.0);
        assert_eq!((is.opacity, is.blur), (1.0, 0.0));
        clear(name, 1.0)
    }
    /// The same with the slider there: how clear it is, 0..=1.
    pub fn clear(name: &str, v: f32) -> (Here, Palette) {
        let (here, mut skin) = (Here::new(name), Skin::of(Palette::Glass));
        skin.surface.set_clear(v);
        save(name, skin).unwrap();
        refresh();
        let own = find(name).expect("it was saved");
        (here, own)
    }

    pub fn skin(name: &str, background: u32, accent: u32) -> Skin {
        Skin { name: name.into(), dark: Side { background: Some(background), accents: vec![accent], ..Side::default() }, ..Skin::default() }
    }

    /// The shell starts with it in use: nobody looked at the folder before.
    #[test]
    fn a_theme_nobody_read_is_found_by_its_name() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let here = Here::new("start");
            std::fs::write(here.path().join("at-start.toml"), "[dark]\nbackground = \"#10160f\"").unwrap();
            let found = Palette::parse("at-start").map(|p| p.tones().bg.0);
            let _ = tx.send((found, Palette::parse("nobody-wrote-it")));
        });
        let said = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("it waits for itself");
        assert_eq!(said, (Some(0x10160f), None));
    }

    #[test]
    fn a_theme_goes_to_its_file_and_comes_back() {
        let here = Here::new("go");
        let slug = create(skin("Prueba Ñandú!", 0x10141a, 0x7cc4a1)).unwrap();
        assert_eq!(slug, "prueba-nandu");
        assert!(here.path().join("prueba-nandu.toml").is_file());
        let own = Palette::parse(&slug).unwrap();
        assert_eq!((own.as_str(), own.label(), own.tones().bg.0), ("prueba-nandu", "Prueba Ñandú!".into(), 0x10141a));
        assert_eq!((own.hue("blue").unwrap().color.0, own.hue("blue").unwrap().gnome), (0x7cc4a1, "green"));
        // Another of the same name does not take its file.
        assert_eq!(create(skin("Prueba Ñandú!", 0, 0xff0000)).unwrap(), "prueba-nandu-2");
        // What somebody writes in it counts when the folder is looked at.
        std::fs::write(here.path().join("prueba-nandu.toml"), "[dark]\nbackground = \"#1a1410\"").unwrap();
        refresh();
        assert_eq!((own.tones().bg.0, own.label()), (0x1a1410, "prueba-nandu".into()));
        // A broken one is not a theme, and says where.
        std::fs::write(here.path().join("prueba-nandu.toml"), "[dark]\nbackground = \"#zz\"").unwrap();
        refresh();
        assert_eq!(Palette::parse(&slug), None);
        assert_eq!(own.tones().bg, Palette::Nosbar.tones().bg);
        let wrong = list().into_iter().find(|(s, _)| *s == slug).unwrap().1.err().unwrap();
        assert_eq!(wrong.line, 2);
        // Mended, it is itself again, in its place.
        std::fs::write(here.path().join("prueba-nandu.toml"), "[dark]\nbackground = \"#1a1410\"").unwrap();
        refresh();
        assert_eq!(Palette::parse(&slug), Some(own));
        for s in [slug.as_str(), "prueba-nandu-2"] {
            remove(s).unwrap();
        }
    }

    #[test]
    fn a_deleted_one_can_be_asked_for_again() {
        let here = Here::new("gone");
        let slug = create(skin("Ida y vuelta", 0x101010, 0xff8800)).unwrap();
        let was = loaded(&slug).unwrap().skin.clone();
        remove(&slug).unwrap();
        assert!(Palette::parse(&slug).is_none() && !list().iter().any(|(s, _)| *s == slug));
        assert!(here.path().join(".deleted").join(format!("{slug}.toml")).is_file() && !here.path().join(format!("{slug}.toml")).exists());
        restore(&slug, was.clone()).unwrap();
        assert_eq!(loaded(&slug).unwrap().skin, was);
        assert!(!here.path().join(".deleted").join(format!("{slug}.toml")).exists());
        remove(&slug).unwrap();
    }

    #[test]
    fn a_name_is_only_of_a_file() {
        for bad in ["", "../x", "a/b", "A", "a b", ".x", "ñ"] {
            assert!(!is_slug(bad) && Palette::parse(bad).is_none(), "{bad}");
        }
        assert!(is_slug("mi-tema_2") && find("no-such-theme").is_none());
        assert_eq!(free("¡¡!!"), "theme");
        assert_ne!(free("Midnight"), "midnight");
    }
}
