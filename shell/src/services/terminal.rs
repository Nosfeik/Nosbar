//! Run a program in the user's terminal: the one in Ajustes
//! (`other.terminal`), `$TERMINAL`, or the first one installed.

use super::{defaults, machine::installed};

/// In order, and what goes before the command to run.
const KNOWN: &[(&str, &[&str])] = &[
    ("kitty", &["-e"]),
    ("foot", &["-e"]),
    ("ptyxis", &["--new-window", "--"]),
    ("ghostty", &["-e"]),
    ("alacritty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
    ("tilix", &["-e"]),
    ("terminator", &["-x"]),
    ("cosmic-term", &["-e"]),
    ("lxterminal", &["-e"]),
    ("st", &["-e"]),
    ("urxvt", &["-e"]),
    ("xterm", &["-e"]),
];


/// The terminal that would open: what the user chose, if it is there.
pub fn name() -> Option<String> {
    // Not `settings`: it is asked from the threads of the services.
    let set = super::prefs::get().terminal;
    let env = std::env::var("TERMINAL").unwrap_or_default();
    pick(&[&set, &env, &listed()], installed)
}

/// The first of the session's list of terminals, if it has one.
fn listed() -> String {
    defaults::terminal().map(|(_, program)| program).unwrap_or_default()
}

/// The one without a setting, looked for once (Ajustes shows it).
pub fn found() -> String {
    static FOUND: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| pick(&[&std::env::var("TERMINAL").unwrap_or_default(), &listed()], installed).unwrap_or_default()).clone()
}

fn pick(wanted: &[&str], installed: impl Fn(&str) -> bool) -> Option<String> {
    let known = KNOWN.iter().map(|k| k.0);
    let mut all = wanted.iter().copied().map(str::trim).chain(known);
    all.find(|t| t.split_whitespace().next().is_some_and(&installed)).map(str::to_owned)
}

/// `terminal` may bring its own options ("kitty --single-instance").
fn argv(terminal: &str, program: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = terminal.split_whitespace().map(str::to_owned).collect();
    let base = out.first().and_then(|p| p.rsplit('/').next()).unwrap_or_default();
    let before = KNOWN.iter().find(|k| k.0 == base).map_or(&["-e"][..], |k| k.1);
    out.extend(before.iter().chain(program).map(|s| (*s).to_owned()));
    out
}

/// How the window says which app it is for, where there is an option for it.
fn classed(terminal: &str, class: &str) -> String {
    let base = terminal.split_whitespace().next().and_then(|p| p.rsplit('/').next()).unwrap_or_default();
    match base {
        "kitty" | "alacritty" => format!("{terminal} --class {class}"),
        "foot" => format!("{terminal} --app-id {class}"),
        _ => terminal.to_owned(),
    }
}

/// What opens the terminal on `program`, as the window of `class`.
pub fn command(class: Option<&str>, program: &[&str]) -> Result<Vec<String>, String> {
    let terminal = name().ok_or("no terminal found")?;
    Ok(argv(&class.map_or_else(|| terminal.clone(), |c| classed(&terminal, c)), program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_and_its_arguments() {
        let has = |list: &'static [&'static str]| move |t: &str| list.contains(&t);
        assert_eq!(pick(&["", "foot -N"], has(&["kitty", "foot"])).as_deref(), Some("foot -N"));
        assert_eq!(pick(&["nada", ""], has(&["ptyxis", "foot"])).as_deref(), Some("foot"));
        assert_eq!(pick(&["", ""], has(&[])), None);
        assert_eq!(argv("kitty --single-instance", &["htop", "-t"]), ["kitty", "--single-instance", "-e", "htop", "-t"]);
        assert_eq!(argv("/usr/bin/wezterm", &["htop"]), ["/usr/bin/wezterm", "start", "--", "htop"]);
        assert_eq!(argv("otra", &["htop"]), ["otra", "-e", "htop"]);
        assert_eq!(argv(&classed("/usr/bin/kitty -1", "htop"), &["htop"]), ["/usr/bin/kitty", "-1", "--class", "htop", "-e", "htop"]);
        assert_eq!(classed("ptyxis", "htop"), "ptyxis");
    }
}
