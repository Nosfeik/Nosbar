//! What people call the app behind a stream, and its icon: the ones of its
//! desktop entry, as in the launcher and the workspaces. Several streams with
//! the same `id` are one app.
//!
//! What a stream says of itself is not always its app: everything made with
//! Electron is "Chromium", and something in Java or Python is the program that
//! runs it. For those the command line says what is being run.

use serde_json::{json, Value};
use std::path::Path;

use super::super::apps;
use super::Stream;

#[derive(Debug, PartialEq)]
struct Face {
    /// Its desktop file, or its name in lowercase without one.
    id: String,
    name: String,
    icon: Option<String>,
}

/// Processes looked at for one that is run by another program.
const DEEP: usize = 6;

/// A program that runs others: its own name says nothing.
fn runs_others(program: &str) -> bool {
    let name = program.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    name.starts_with("wine") || matches!(name, "electron" | "java" | "python" | "node" | "gjs" | "bwrap" | "sh" | "bash")
}

/// "burpsuite" of `/opt/burpsuite.jar`, also with the bars of Windows.
fn stem(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    [".asar", ".jar", ".pyz", ".py", ".js", ".sh", ".exe"].iter().find_map(|x| file.strip_suffix(x)).unwrap_or(file)
}

/// What a command line runs: its program, or what it is told to run.
fn runs(line: &[String]) -> Vec<String> {
    let Some(program) = line.first().map(|p| stem(p)) else { return Vec::new() };
    if !runs_others(program) {
        return vec![program.to_owned()];
    }
    let Some(what) = line[1..].iter().find(|a| !a.starts_with('-')) else { return Vec::new() };
    let folder = Path::new(what).parent().and_then(Path::file_name).map(|f| f.to_string_lossy().into_owned());
    // `/usr/lib/obsidian/app.asar`: the folder says it.
    let own = Some(stem(what).to_owned()).filter(|s| !matches!(s.as_str(), "app" | "main" | "index" | "cli" | "__main__"));
    own.into_iter().chain(folder).collect()
}

/// Names to look for, the surest first. `lines`: the command lines of its
/// process and of the ones over it.
fn names(s: &Stream, lines: impl Iterator<Item = Vec<String>>) -> Vec<String> {
    let mut out = vec![s.app_id.clone()];
    if runs_others(&s.binary) {
        for (i, line) in lines.take(DEEP).enumerate() {
            let more = line.first().is_some_and(|p| runs_others(stem(p)));
            // The terminal it was started from is not it.
            if i > 0 && !more {
                break;
            }
            out.extend(runs(&line));
            if !more {
                break;
            }
        }
    } else {
        out.push(s.binary.clone());
    }
    out.extend([s.app.clone(), s.app.replace(' ', "-"), s.icon.clone()]);
    out.retain(|n| !n.is_empty());
    out
}

/// `find`: the id, the name and the icon of the app called so. `icon`: the
/// file of an icon of the theme.
fn face(s: &Stream, names: &[String], find: impl Fn(&str) -> Option<(String, String, Option<String>)>, icon: impl Fn(&str) -> Option<String>) -> Face {
    let own = || [&s.icon, &s.binary, &s.app].into_iter().filter(|n| !n.is_empty()).find_map(|n| icon(&n.to_lowercase()));
    match names.iter().find_map(|n| find(n)) {
        Some((id, name, file)) => Face { id, name, icon: file.or_else(own) },
        None => Face { id: s.app.to_lowercase(), name: s.app.clone(), icon: own() },
    }
}

fn command_line(pid: u32) -> Option<Vec<String>> {
    let text = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let text = String::from_utf8_lossy(&text);
    let text = text.trim_end_matches('\0');
    // Chromium writes its own over it, with spaces.
    let bar = if text.contains('\0') { '\0' } else { ' ' };
    Some(text.split(bar).map(str::to_owned).collect()).filter(|l: &Vec<String>| !l[0].is_empty())
}

fn find(name: &str) -> Option<(String, String, Option<String>)> {
    apps::entry(name, "").or_else(|| {
        let index = apps::index()?;
        let app = index.apps.iter().find(|a| a.entry.name.eq_ignore_ascii_case(name))?;
        Some((app.entry.id.clone(), app.entry.name.clone(), app.icon.clone()))
    })
}

/// Put `id`, `name` and `file` in the apps of the topic, which are `streams`.
/// Waits for the index of applications: never on the UI thread.
pub(super) fn dress(topic: &mut Value, streams: &[Stream]) {
    let Some(list) = topic["apps"].as_array_mut() else { return };
    for (row, s) in list.iter_mut().zip(streams) {
        let up = std::iter::successors(Some(s.pid).filter(|p| *p > 1), |p| super::parent(*p).filter(|p| *p > 1));
        let f = face(s, &names(s, up.map_while(command_line)), find, apps::icon_path);
        (row["id"], row["name"], row["file"]) = (json!(f.id), json!(f.name), json!(f.icon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }
    fn stream(app: &str, binary: &str) -> Stream {
        Stream { app: app.into(), binary: binary.into(), ..Stream::default() }
    }

    #[test]
    fn the_program_says_it_before_the_name() {
        let of = |s: &Stream| names(s, std::iter::empty());
        assert_eq!(of(&stream("Chromium", "pigeon")), ["pigeon", "Chromium", "Chromium"]);
        assert_eq!(of(&stream("Blue Fox", "")), ["Blue Fox", "Blue-Fox"]);
        let flat = Stream { app_id: "org.example.Radio".into(), icon: "radio".into(), ..stream("Radio", "radio") };
        assert_eq!(of(&flat)[0], "org.example.Radio");
    }

    #[test]
    fn one_run_by_another_program_is_what_it_runs() {
        let of = |binary: &str, lines: &[&str]| {
            let s = stream("Chromium", binary);
            let mut all = names(&s, lines.iter().map(|l| line(l)));
            all.truncate(all.len() - 2);
            all
        };
        // The one that plays is a child without the name.
        let app = ["/usr/lib/electron37/electron --type=utility", "/usr/lib/electron37/electron /usr/lib/pigeon/app.asar", "/usr/bin/zsh"];
        assert_eq!(of("electron", &app), ["pigeon"]);
        assert_eq!(of("java", &["/usr/lib/jvm/java -Xmx4g -jar /opt/tapir.jar"]), ["tapir", "opt"]);
        assert_eq!(of("python3.14", &["python3 -m heron"]), ["heron"]);
        assert_eq!(of("wine64-preloader", &["C:\\games\\Otter.exe -w"]), ["Otter"]);
        // Nobody knows, and the terminal it runs in is not it.
        assert!(of("python3", &["python3", "kitty"]).is_empty());
        assert_eq!(of("python3", &["python3 -m heron", "kitty"]), ["heron"]);
        assert!(of("python3", &[]).is_empty());
    }

    #[test]
    fn without_a_desktop_entry_it_is_its_own_name() {
        let find = |n: &str| (n == "pigeon").then(|| ("pigeon.desktop".to_owned(), "Pigeon Post".to_owned(), None));
        let icon = |n: &str| (n == "pigeon" || n == "heron").then(|| format!("/icons/{n}.svg"));
        let of = |s: &Stream| face(s, &names(s, std::iter::empty()), find, icon);
        let known = of(&stream("Chromium", "pigeon"));
        assert_eq!(known, Face { id: "pigeon.desktop".into(), name: "Pigeon Post".into(), icon: Some("/icons/pigeon.svg".into()) });
        assert_eq!(of(&stream("Heron", "x")), Face { id: "heron".into(), name: "Heron".into(), icon: Some("/icons/heron.svg".into()) });
        assert_eq!(of(&stream("Tone", "tone")).icon, None);
    }
}
