//! The applications this person has for things: the ones they or their desktop
//! chose (`mimeapps.list`, `xdg-terminals.list`), never a list of ours first.
//! Read from the files, as `xdg-mime` does, so it needs no program.

use std::path::{Path, PathBuf};

pub const FOLDER: &str = "inode/directory";
pub const WEB: &str = "x-scheme-handler/https";
pub const TEXT: &str = "text/plain";
pub const MUSIC: &str = "audio/mpeg";

/// Where to look, the first ones first.
struct Dirs {
    config: Vec<PathBuf>,
    data: Vec<PathBuf>,
    /// `$XDG_CURRENT_DESKTOP`, lowercase.
    desktops: Vec<String>,
}

fn list(var: &str, or: &str) -> Vec<PathBuf> {
    let v = std::env::var_os(var).filter(|v| !v.is_empty()).unwrap_or_else(|| or.into());
    std::env::split_paths(&v).filter(|p| p.is_absolute()).collect()
}

impl Dirs {
    fn here() -> Self {
        let home = super::util::home();
        let one = |var: &str, rest: &str| list(var, "").into_iter().next().unwrap_or_else(|| home.join(rest));
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Self {
            config: std::iter::once(one("XDG_CONFIG_HOME", ".config")).chain(list("XDG_CONFIG_DIRS", "/etc/xdg")).collect(),
            data: std::iter::once(one("XDG_DATA_HOME", ".local/share")).chain(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share")).collect(),
            desktops: desktops.split(':').filter(|d| !d.is_empty()).map(str::to_lowercase).collect(),
        }
    }

    /// `name` in each folder, after the one of this desktop.
    fn files(&self, name: &str, applications: bool) -> impl Iterator<Item = PathBuf> + '_ {
        let folders = self.config.iter().cloned().chain(self.data.iter().filter(move |_| applications).map(|d| d.join("applications")));
        let names: Vec<String> = self.desktops.iter().map(|d| format!("{d}-{name}")).chain([name.to_owned()]).collect();
        folders.flat_map(move |f| names.iter().map(|n| f.join(n)).collect::<Vec<_>>())
    }

    fn entry(&self, id: &str) -> Option<PathBuf> {
        let id = Some(id.trim()).filter(|id| id.ends_with(".desktop") && !id.contains('/'))?;
        self.data.iter().map(|d| d.join("applications").join(id)).find(|p| p.is_file())
    }

    fn app(&self, kind: &str) -> Option<String> {
        self.files("mimeapps.list", true).find_map(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            let all = chosen(&text, kind)?;
            all.split(';').map(str::trim).find(|id| self.entry(id).is_some()).map(str::to_owned)
        })
    }

    fn terminal(&self) -> Option<String> {
        self.files("xdg-terminals.list", false).find_map(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            // `id.desktop:action`, and lines that are not one.
            let ids = text.lines().map(|l| l.split(':').next().unwrap_or("").trim());
            ids.filter(|l| !l.starts_with(['#', '-', '+', '/'])).find(|id| self.entry(id).is_some()).map(str::to_owned)
        })
    }
}

/// What `[Default Applications]` has for `kind`.
fn chosen<'a>(text: &'a str, kind: &str) -> Option<&'a str> {
    let mut inside = false;
    text.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l == "[Default Applications]";
            return None;
        }
        let (k, v) = l.split_once('=').filter(|_| inside)?;
        (k.trim() == kind).then(|| v.trim())
    })
}

/// The program of an entry's `Exec`.
fn program(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").find_map(|l| l.strip_prefix("Exec=").or_else(|| l.strip_prefix("Exec =")))?;
    let word = line.split_whitespace().next()?.trim_matches('"');
    (!word.is_empty()).then(|| word.to_owned())
}

/// The id of the application that opens `kind`, if somebody chose one and it
/// is installed.
pub fn app(kind: &str) -> Option<String> {
    Dirs::here().app(kind)
}

/// The terminal of `xdg-terminal-exec`'s list: its id, and its program.
pub fn terminal() -> Option<(String, String)> {
    let dirs = Dirs::here();
    let id = dirs.terminal()?;
    let program = program(&dirs.entry(&id)?)?;
    Some((id, program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_that_is_installed_of_who_chose_last() {
        let root = std::env::temp_dir().join(format!("nosbar-defaults-{}", std::process::id()));
        let put = |p: &str, v: &str| {
            let at = root.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, v).unwrap();
        };
        let dirs = Dirs { config: vec![root.join("config"), root.join("etc")], data: vec![root.join("data"), root.join("usr")], desktops: vec!["gnome".into()] };
        assert_eq!((dirs.app(WEB), dirs.terminal()), (None, None), "nobody chose anything");

        for id in ["files", "web", "other", "konsole"] {
            put(&format!("usr/applications/{id}.desktop"), &format!("[Desktop Action new]\nExec=no\n[Desktop Entry]\nName={id}\nExec=\"/opt/{id}\" --new %U\n"));
        }
        // The desktop's own, under the user's.
        put("usr/applications/gnome-mimeapps.list", "[Added Associations]\ninode/directory=other.desktop\n[Default Applications]\ninode/directory=files.desktop\nx-scheme-handler/https=other.desktop;\n");
        put("usr/applications/mimeapps.list", "[Default Applications]\ninode/directory=other.desktop\n");
        put("config/mimeapps.list", "[Default Applications]\nx-scheme-handler/https = gone.desktop;web.desktop;\n");
        assert_eq!(dirs.app(FOLDER).as_deref(), Some("files.desktop"));
        assert_eq!(dirs.app(WEB).as_deref(), Some("web.desktop"));
        assert_eq!(dirs.app(MUSIC), None);

        put("etc/xdg-terminals.list", "# mine\n-other.desktop\ngone.desktop\nkonsole.desktop:new\n");
        assert_eq!(dirs.terminal().as_deref(), Some("konsole.desktop"));
        assert_eq!(program(&dirs.entry("konsole.desktop").unwrap()).as_deref(), Some("/opt/konsole"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_id_is_no_path() {
        let dirs = Dirs { config: vec![], data: vec!["/".into()], desktops: vec![] };
        assert!(dirs.entry("../../etc/passwd").is_none() && dirs.entry("").is_none());
    }
}
