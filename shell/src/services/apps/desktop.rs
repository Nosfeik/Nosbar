//! Reading `.desktop` files (Desktop Entry Specification 1.5).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// `[Desktop Action id]`: "New Window", "New Private Window"...
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub exec: String,
}

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// Desktop file id, `org.gnome.Nautilus.desktop`.
    pub id: String,
    pub file: PathBuf,
    pub name: String,
    pub generic: String,
    pub comment: String,
    pub icon: String,
    pub exec: String,
    /// Working directory.
    pub path: String,
    pub terminal: bool,
    /// `StartupWMClass`: the WM_CLASS its windows use (workspace icons).
    pub wm_class: String,
    pub actions: Vec<Action>,
    /// Name and GenericName, then Keywords, in English and in the languages
    /// of `Reader::search`: what they type may be in any of them.
    pub other_names: Vec<String>,
    pub keywords: Vec<String>,
}

/// Who reads: desktop names (`XDG_CURRENT_DESKTOP`), languages to show and
/// languages that are only searched.
pub struct Reader {
    pub desktops: Vec<String>,
    pub locales: Vec<String>,
    pub search: Vec<String>,
}

type Group = HashMap<String, String>;

impl Reader {
    pub fn from_env() -> Self {
        Self {
            desktops: std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_else(|_| "i3".into())
                .split(':')
                .map(str::to_lowercase)
                .collect(),
            locales: match locales(|k| std::env::var(k).ok()) {
                // The dock's menu has ours beside theirs. GNOME's own menus
                // have the session's language.
                l if crate::session::is_hyprland() => in_ours(l, crate::services::prefs::get().english),
                l => l,
            },
            search: vec!["es".into(), "es_MX".into()],
        }
    }

    fn localized(&self, g: &Group, key: &str) -> String {
        self.locales
            .iter()
            .find_map(|l| g.get(&format!("{key}[{l}]")))
            .or_else(|| g.get(key))
            .map(|v| unescape(v))
            .unwrap_or_default()
    }

    /// The value in English and in every language to search in.
    fn all(&self, g: &Group, key: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let keys = std::iter::once(key.to_string()).chain(self.search.iter().map(|l| format!("{key}[{l}]")));
        for v in keys.filter_map(|k| g.get(&k)).map(|v| unescape(v)) {
            if !v.is_empty() && !out.contains(&v) {
                out.push(v);
            }
        }
        out
    }

    pub fn parse(&self, text: &str, id: String, file: PathBuf) -> Option<Entry> {
        let groups = groups(text);
        let g = groups.get("Desktop Entry")?;
        let get = |k: &str| g.get(k).map(String::as_str).unwrap_or("");
        let flag = |k: &str| get(k) == "true";
        if get("Type") != "Application" || flag("NoDisplay") || flag("Hidden") {
            return None;
        }
        let listed = |k: &str| {
            g.get(k).map(|v| list(v).any(|d| self.desktops.contains(&d.to_lowercase())))
        };
        if listed("OnlyShowIn") == Some(false) || listed("NotShowIn") == Some(true) {
            return None;
        }
        if g.get("TryExec").is_some_and(|p| !installed(p)) {
            return None;
        }
        let name = self.localized(g, "Name");
        let exec = unescape(get("Exec"));
        let dbus = flag("DBusActivatable");
        if name.is_empty() || (exec.is_empty() && !dbus) {
            return None;
        }
        let actions = list(get("Actions"))
            .filter_map(|a| {
                let g = groups.get(&format!("Desktop Action {a}"))?;
                let name = self.localized(g, "Name");
                let exec = g.get("Exec").map(|e| unescape(e)).unwrap_or_default();
                (!name.is_empty() && (dbus || !exec.is_empty())).then(|| Action { id: a.into(), name, exec })
            })
            .collect();
        let generic = self.localized(g, "GenericName");
        let mut other_names = self.all(g, "Name");
        other_names.extend(self.all(g, "GenericName"));
        other_names.push(generic.clone());
        other_names.retain(|n| *n != name && !n.is_empty());
        other_names.dedup();
        let mut keywords: Vec<String> =
            self.all(g, "Keywords").iter().flat_map(|v| list(v).map(str::to_owned).collect::<Vec<_>>()).collect();
        keywords.extend(list(&self.localized(g, "Keywords")).map(str::to_owned));
        let mut seen = HashSet::new();
        keywords.retain(|k| seen.insert(k.to_lowercase()));
        Some(Entry {
            id,
            file,
            name,
            generic,
            comment: self.localized(g, "Comment"),
            icon: unescape(get("Icon")),
            exec,
            path: unescape(get("Path")),
            terminal: flag("Terminal"),
            wm_class: unescape(get("StartupWMClass")),
            actions,
            other_names,
            keywords,
        })
    }

    /// Every application under `roots`, the first root winning: a hidden
    /// entry of the user still hides the system's.
    pub fn scan(&self, roots: &[PathBuf]) -> Vec<Entry> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for root in roots {
            for dir in folders(root) {
                let Ok(entries) = fs::read_dir(&dir) else { continue };
                for path in entries.flatten().map(|e| e.path()) {
                    if path.extension().and_then(|x| x.to_str()) != Some("desktop") || path.is_dir() {
                        continue;
                    }
                    let id = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('/', "-");
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    let Ok(bytes) = fs::read(&path) else { continue };
                    out.extend(self.parse(&String::from_utf8_lossy(&bytes), id, path));
                }
            }
        }
        out.sort_by_cached_key(|e| e.name.to_lowercase());
        out
    }
}

/// `root` and every folder below it, each one once (links may loop).
pub fn folders(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(real) = fs::canonicalize(&dir) else { continue };
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        if !visited.insert(real) {
            continue;
        }
        for e in entries.flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && path.is_dir())) {
                stack.push(path);
            }
        }
        out.push(dir);
    }
    out
}

fn groups(text: &str) -> HashMap<String, Group> {
    let mut out: HashMap<String, Group> = HashMap::new();
    let mut now = String::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            now = name.into();
        } else if let Some((k, v)) = line.split_once('=') {
            out.entry(now.clone()).or_default().entry(k.trim_end().into()).or_insert_with(|| v.trim_start().into());
        }
    }
    out
}

/// `a;b;` without the empty ones.
fn list(v: &str) -> impl Iterator<Item = &str> {
    v.split(';').map(str::trim).filter(|s| !s.is_empty())
}

/// The escapes of a string value; `\;` and Exec's own quoting stay.
fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

/// `TryExec`: an executable file, by path or in PATH.
pub use crate::services::machine::installed;

/// `es_MX.UTF-8` → `es_MX`, `es`, in the order the session prefers them.
/// The languages of the session, or nosbar's if it is another.
fn in_ours(session: Vec<String>, english: bool) -> Vec<String> {
    let ours = if english { "en" } else { "es" };
    match session.iter().any(|l| l.starts_with(ours)) {
        true => session,
        false if english => vec!["en_US".into(), "en".into()],
        false => vec!["es_MX".into(), "es".into(), "es_ES".into()],
    }
}

use crate::i18n::locales;

/// Exec without its field codes (nothing is opened with the app): `%i` and
/// `%c` become the icon and the name, `%k` the file.
pub fn command_line(exec: &str, e: &Entry) -> String {
    command_line_for(exec, e, None)
}

/// The same with something to open: `uri`, given as a path to who asks for
/// one, and at the end when it asks for nothing.
pub fn command_line_for(exec: &str, e: &Entry, uri: Option<&str>) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let path = uri.map(|u| crate::services::util::file_uri_to_path(u).unwrap_or_else(|| u.to_owned()));
    let mut placed = uri.is_none();
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('i') if !e.icon.is_empty() => out.push_str(&format!("--icon {}", quote(&e.icon))),
            Some('c') => out.push_str(&quote(&e.name)),
            Some('k') => out.push_str(&quote(&e.file.to_string_lossy())),
            Some(kind @ ('u' | 'U' | 'f' | 'F')) => {
                let what = if kind.eq_ignore_ascii_case(&'u') { uri } else { path.as_deref() };
                if let Some(what) = what.filter(|_| !placed) {
                    out.push_str(&quote(what));
                    placed = true;
                }
            }
            _ => {}
        }
    }
    if let Some(path) = path.filter(|_| !placed) {
        out = format!("{} {}", out.trim_end(), quote(&path));
    }
    out.trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(locales: &[&str]) -> Reader {
        Reader {
            desktops: vec!["gnome".into()],
            locales: locales.iter().map(|s| (*s).into()).collect(),
            search: vec!["es".into(), "es_MX".into()],
        }
    }
    fn parse(text: &str) -> Option<Entry> {
        reader(&["en_US", "en"]).parse(text, "x.desktop".into(), "/x.desktop".into())
    }
    fn with(lines: &str) -> Option<Entry> {
        parse(&format!("[Desktop Entry]\nType=Application\nName=X\nExec=x\n{lines}"))
    }

    #[test]
    fn a_whole_entry() {
        let text = "# comment\n[Desktop Entry]\nType=Application\nName=Files\nName[es]=Archivos\nGenericName=File Manager\n\
            Comment=Access\\sand organize\nExec=nautilus --new-window %U\nIcon=org.gnome.Nautilus\nTerminal=false\n\
            Keywords=folder;manager;explore;\nKeywords[es]=carpeta;gestor;\nPath=/tmp\nActions=new-window;gone;\n\
            Name=Ignored\n\n[Desktop Action new-window]\nName=New Window\nName[es]=Ventana nueva\nExec=nautilus --new-window\n";
        let e = parse(text).unwrap();
        assert_eq!((e.name.as_str(), e.generic.as_str()), ("Files", "File Manager"));
        assert_eq!(e.comment, "Access and organize");
        assert_eq!(e.other_names, ["Archivos", "File Manager"]);
        assert_eq!(e.keywords, ["folder", "manager", "explore", "carpeta", "gestor"]);
        assert_eq!(e.path, "/tmp");
        let action = Action { id: "new-window".into(), name: "New Window".into(), exec: "nautilus --new-window".into() };
        assert_eq!(e.actions, [action], "an action without its group is not one");
        let e = reader(&["es_MX", "es"]).parse(text, "x".into(), "/x".into()).unwrap();
        assert_eq!((e.name.as_str(), e.actions[0].name.as_str()), ("Archivos", "Ventana nueva"));
        assert_eq!(e.other_names, ["Files", "File Manager"], "still found by its English name");
    }

    #[test]
    fn the_language_is_the_one_of_the_bar() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(in_ours(l(&["es_MX", "es"]), false), ["es_MX", "es"]);
        assert_eq!(in_ours(l(&["es_MX", "es"]), true), ["en_US", "en"]);
        assert_eq!(in_ours(l(&["en_US", "en"]), false)[0], "es_MX");
        assert_eq!(in_ours(l(&["en_GB", "en"]), true)[0], "en_GB");
    }

    #[test]
    fn what_is_opened_goes_where_the_entry_says() {
        let e = Entry::default();
        let line = |exec: &str, uri: &str| command_line_for(exec, &e, Some(uri));
        assert_eq!(line("eog %U", "file:///a%20b.png"), "eog 'file:///a%20b.png'");
        assert_eq!(line("nvim %F", "file:///a%20b.txt"), "nvim '/a b.txt'");
        assert_eq!(line("x --open %f --quiet", "/a'b"), "x --open '/a'\\''b' --quiet");
        assert_eq!(line("firefox", "https://a.b"), "firefox 'https://a.b'");
        assert_eq!(command_line("eog %U", &e), "eog");
    }

    #[test]
    fn who_is_shown() {
        assert!(with("").is_some());
        for hidden in ["NoDisplay=true", "Hidden=true", "OnlyShowIn=KDE;", "NotShowIn=XFCE;GNOME;", "TryExec=/nowhere/x"] {
            assert!(with(hidden).is_none(), "{hidden}");
        }
        for shown in ["OnlyShowIn=GNOME;Unity;", "NotShowIn=KDE;", "TryExec=sh", "NoDisplay=false"] {
            assert!(with(shown).is_some(), "{shown}");
        }
        assert!(parse("[Desktop Entry]\nType=Link\nName=X\nExec=x\n").is_none());
        assert!(parse("[Desktop Entry]\nType=Application\nName=X\n").is_none());
        assert!(parse("[Desktop Entry]\nType=Application\nName=X\nDBusActivatable=true\n").is_some());
    }

    #[test]
    fn field_codes() {
        let e = Entry { name: "It's".into(), icon: "ico".into(), file: "/a b.desktop".into(), ..Entry::default() };
        let line = |x| command_line(x, &e);
        assert_eq!(line("app %U"), "app");
        assert_eq!(line("\"/opt/My App/x\" --flag %f"), "\"/opt/My App/x\" --flag");
        assert_eq!(line("x --title %c %i"), "x --title 'It'\\''s' --icon 'ico'");
        assert_eq!(line("x %k 100%%"), "x '/a b.desktop' 100%");
        assert_eq!(line("flatpak run --file-forwarding org.x @@u %U @@"), "flatpak run --file-forwarding org.x @@u  @@");
    }

    #[test]
    fn languages_of_the_session() {
        let of = |vars: &[(&str, &str)]| locales(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_string()));
        assert_eq!(of(&[("LANG", "en_US.UTF-8")]), ["en_US", "en"]);
        assert_eq!(of(&[("LANG", "es_MX.UTF-8"), ("LANGUAGE", "es_MX:es:en")]), ["es_MX", "es", "en"]);
        assert_eq!(of(&[("LANG", "sr_RS@latin"), ("LC_ALL", "")]), ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]);
        assert!(of(&[("LANG", "C"), ("LANGUAGE", "es")]).is_empty());
    }

    #[test]
    fn the_first_root_wins_and_folders_are_part_of_the_id() {
        let temp = std::env::temp_dir().join(format!("nosbar-desktop-{}", std::process::id()));
        let (user, system) = (temp.join("user"), temp.join("system"));
        fs::create_dir_all(user.join("kde")).unwrap();
        fs::create_dir_all(&system).unwrap();
        let entry = |name: &str, more: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n{more}");
        fs::write(user.join("a.desktop"), entry("Mine", "")).unwrap();
        fs::write(system.join("a.desktop"), entry("Theirs", "")).unwrap();
        fs::write(user.join("b.desktop"), entry("Hidden", "NoDisplay=true\n")).unwrap();
        fs::write(system.join("b.desktop"), entry("B", "")).unwrap();
        fs::write(user.join("kde/c.desktop"), entry("C", "")).unwrap();
        // A link back to the root must not loop.
        std::os::unix::fs::symlink(&user, user.join("kde/loop")).unwrap();
        let found: Vec<_> = reader(&[]).scan(&[user, system]).into_iter().map(|e| (e.id, e.name)).collect();
        assert_eq!(found, [("kde-c.desktop".to_string(), "C".to_string()), ("a.desktop".into(), "Mine".into())]);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn garbage_entries_do_no_harm() {
        let sample = "[Desktop Entry]\nType=Application\nName=Files\nName[es]=Archivos\\s\\\nExec=nautilus %U %i %c %k %% %\nIcon=x\n\
            Keywords=a;b;\nActions=new;gone;\n\n[Desktop Action new]\nName=New\nExec=\"a b\" %f\n";
        for text in crate::garbage::texts_like(sample, 600) {
            let _ = locales(|_| Some(text.clone()));
            if let Some(e) = parse(&text).or_else(|| with(&text)) {
                command_line(&e.exec, &e);
            }
        }
    }
}
