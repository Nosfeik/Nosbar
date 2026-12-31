//! The fonts there are, and bringing one from Google Fonts by its name. It
//! goes to the user's own fonts, where every app sees it.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::services::recorder::render::child;
use crate::services::{guard, util};
use crate::settings::tr;

/// The families of the system, in order.
pub fn installed() -> Vec<String> {
    let out = util::command("fc-list").args([":", "family"]).stdin(Stdio::null()).output();
    let said = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    families(&said)
}

fn families(said: &str) -> Vec<String> {
    // `Name,Name Medium`: the first one is the family.
    let mut v: Vec<String> = said.lines().filter_map(|l| l.split(',').next()).map(|n| n.trim().replace('\\', "")).filter(|n| !n.is_empty() && !n.starts_with('.')).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup();
    v
}

/// As Google writes them: `open  sans` is Open Sans.
pub fn titled(name: &str) -> String {
    let one = |w: &str| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
    };
    name.split_whitespace().map(one).collect::<Vec<_>>().join(" ")
}

fn folder() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    data.unwrap_or_else(|| util::home().join(".local/share")).join("fonts/nosbar")
}

fn get(url: &str, to: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut c = child::command("curl");
    c.args(["-sSfL", "--proto", "=https", "--max-time", "30", "--max-filesize", "20000000"]);
    if let Some(to) = to {
        c.arg("-o").arg(to);
    }
    let out = c.args(["--", url]).stdin(Stdio::null()).output().map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
}

/// The files a style sheet of Google Fonts names, only from its own server.
fn files(css: &str) -> Vec<String> {
    css.split("url(")
        .skip(1)
        .filter_map(|s| s.split(')').next())
        .map(|u| u.trim_matches(['"', '\'']).to_owned())
        .filter(|u| u.starts_with("https://fonts.gstatic.com/") && !u.contains("..") && u.ends_with(".ttf"))
        .collect()
}

/// Bring `name`; its name as the system has it now.
pub fn fetch(name: &str) -> Result<String, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-') {
        return Err(tr("No hay una fuente con ese nombre", "There's no font with that name").into());
    }
    let dir = folder();
    if !guard::may_write(&dir) {
        return Err("not in a test".into());
    }
    // It answers 400 to a name it does not know; anything else is the network.
    let none = |e: String| if e.is_empty() || e.contains(" 400") { tr("No hay una fuente con ese nombre", "There's no font with that name").to_owned() } else { e };
    // With no browser's name it answers with whole TrueType files.
    let family: String = name.split(' ').map(crate::services::weather::urlencode).collect::<Vec<_>>().join("+");
    let url = |w: &str| format!("https://fonts.googleapis.com/css2?family={family}{w}");
    let css = get(&url(":wght@400;700"), None).or_else(|_| get(&url(""), None)).map_err(none)?;
    let found = files(&String::from_utf8_lossy(&css));
    if found.is_empty() {
        return Err(none(String::new()));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let base = name.replace(' ', "");
    for (i, u) in found.iter().take(4).enumerate() {
        let to = dir.join(format!("{base}-{i}.ttf"));
        let part = dir.join(format!(".{base}-{i}.part"));
        get(u, Some(&part))?;
        std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    }
    let _ = util::command("fc-cache").arg(&dir).stdin(Stdio::null()).status();
    let want = name.to_lowercase();
    Ok(installed().into_iter().find(|f| f.to_lowercase() == want).unwrap_or_else(|| name.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_of_its_own_server_are_brought() {
        let css = "@font-face { src: url(https://fonts.gstatic.com/s/lobster/v30/a.ttf) format('truetype'); }\n\
                   @font-face { src: url('https://evil.example/b.ttf'); }\n\
                   @font-face { src: url(https://fonts.gstatic.com/s/x/v1/c.woff2); }";
        assert_eq!(files(css), ["https://fonts.gstatic.com/s/lobster/v30/a.ttf"]);
        assert_eq!(titled(" open  sans"), "Open Sans");
        assert!(fetch("a/../b").is_err() && fetch("").is_err());
    }

    /// Goes out to the network: by hand, with XDG_DATA_HOME somewhere else.
    #[test]
    #[ignore]
    fn a_font_is_brought() {
        assert_eq!(fetch("Pacifico"), Ok("Pacifico".into()));
        let file = std::fs::read(folder().join("Pacifico-0.ttf")).unwrap();
        assert_eq!(file[..4], [0, 1, 0, 0]);
        assert!(fetch("Nada Que Ver Con Esto").is_err());
    }

    #[test]
    fn a_family_is_there_once() {
        assert_eq!(families("Roboto,Roboto Medium\nRoboto\nArial\n.Hidden\nPT\\-Sans\n"), ["Arial", "PT-Sans", "Roboto"]);
    }
}
