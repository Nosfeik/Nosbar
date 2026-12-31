//! Which monitor gets what. The bar and the dock are on every monitor or only
//! on the main one (`bar.outputs`, `dock.outputs`); everything else opens in
//! one place, where the user is (`ui::wayland`, `user_output`).
//!
//! The main one is GNOME's on GNOME. Hyprland has none: it is the one chosen
//! in Ajustes (`display.main`) while it is connected, else the laptop's panel,
//! else the first by name, so that everybody who asks gets the same answer
//! whatever the order the compositor tells them in.

use std::cell::RefCell;
use std::sync::Mutex;

use super::outputs::is_internal;

/// `display.main`: every thread asks for it.
static WANTED: Mutex<String> = Mutex::new(String::new());

/// The user chose it ("": nobody did). True: it is another one.
pub fn want(name: &str) -> bool {
    let mut w = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    let new = *w != name;
    name.clone_into(&mut w);
    new
}

pub fn wanted() -> String {
    WANTED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The main one of these.
pub fn main_of<'a>(names: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    pick(names, &wanted())
}

fn pick<'a>(names: impl Iterator<Item = &'a str> + Clone, wanted: &str) -> Option<&'a str> {
    let named = || names.clone().filter(|n| !n.is_empty());
    named().find(|n| *n == wanted).or_else(|| named().filter(|n| is_internal(n)).min()).or_else(|| named().min())
}

/// The main one and the one beside it: with several, the first by name.
pub fn pair<'a>(names: impl Iterator<Item = &'a str> + Clone) -> Option<(&'a str, &'a str)> {
    let main = main_of(names.clone())?;
    Some((main, names.filter(|n| !n.is_empty() && *n != main).min()?))
}

/// The monitors there are, as the windows of the UI have them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Now {
    all: Vec<String>,
    main: String,
}

thread_local! {
    /// The UI thread's.
    static NOW: RefCell<Now> = RefCell::default();
}

/// The engine says which ones there are. True: they are others.
pub fn tell(all: Vec<String>, main: &str) -> bool {
    let now = Now { all, main: main.to_owned() };
    NOW.with_borrow_mut(|n| std::mem::replace(n, now.clone()) != now)
}

/// "" while nobody has said.
pub fn main() -> String {
    NOW.with_borrow(|n| n.main.clone())
}

/// There is more than one.
pub fn several() -> bool {
    NOW.with_borrow(|n| n.all.len() > 1)
}

/// What is `everywhere`, or else on the main one, is on `output`. A monitor
/// that nobody has told of yet, or without a name (X11, the tests), has it.
fn has(everywhere: bool, output: &str) -> bool {
    everywhere || output.is_empty() || NOW.with_borrow(|n| n.main.is_empty() || n.main == output)
}

/// There is a bar on it.
pub fn bar(output: &str) -> bool {
    has(crate::settings::with(|s| s.s("bar.outputs") != "main"), output)
}

/// And the dock, ours.
pub fn dock(output: &str) -> bool {
    has(crate::settings::with(|s| s.b("dock.outputs")), output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings};

    fn main_with(names: &[&str], wanted: &str) -> Option<String> {
        pick(names.iter().copied(), wanted).map(str::to_owned)
    }

    #[test]
    fn the_main_one_does_not_depend_on_who_asks() {
        let is = |names: &[&str], wanted: &str, main: &str| {
            let mut back = names.to_vec();
            back.reverse();
            assert_eq!((main_with(names, wanted).as_deref(), main_with(&back, wanted).as_deref()), (Some(main), Some(main)), "{names:?} {wanted}");
        };
        is(&["HDMI-A-1", "eDP-1"], "", "eDP-1");
        is(&["HDMI-A-1", "eDP-1"], "HDMI-A-1", "HDMI-A-1");
        // The chosen one is not here today.
        is(&["DP-3", "eDP-1"], "HDMI-A-1", "eDP-1");
        // A desktop PC.
        is(&["HDMI-A-1", "DP-1", "DP-2"], "", "DP-1");
        // One that has not said its name yet is nobody's.
        is(&["", "HDMI-A-1"], "", "HDMI-A-1");
        assert_eq!(main_with(&[], "eDP-1"), None);
        assert_eq!(pair(["eDP-1", "HDMI-A-1", "DP-2"].into_iter()), Some(("eDP-1", "DP-2")));
        assert_eq!(pair(["eDP-1"].into_iter()), None);
    }

    fn set(bar: &str, dock: &str) {
        let mut s = Settings::builtin();
        s.set_cli("bar.outputs", bar).unwrap();
        s.set_cli("dock.outputs", dock).unwrap();
        cfg::install(s);
    }

    /// Who has what, by name.
    fn who(names: &[&str]) -> (Vec<String>, Vec<String>) {
        let of = |f: fn(&str) -> bool| names.iter().filter(|n| f(n)).map(|n| (*n).to_owned()).collect();
        (of(bar), of(dock))
    }

    #[test]
    fn each_setting_says_which_ones_have_it() {
        let all = ["DP-2", "HDMI-A-1", "eDP-1"];
        let names = || all.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        tell(names(), "eDP-1");
        for (bars, docks, want) in [
            ("all", "on", (names(), names())),
            ("main", "on", (vec!["eDP-1".into()], names())),
            ("all", "off", (names(), vec!["eDP-1".into()])),
            ("main", "off", (vec!["eDP-1".into()], vec!["eDP-1".into()])),
        ] {
            set(bars, docks);
            assert_eq!(who(&all), want, "{bars} {docks}");
            // Without a name, as on X11: everything is there.
            assert!(bar("") && dock(""));
        }
        tell(Vec::new(), "");
        cfg::install(Settings::builtin());
    }

    /// Monitors come and go, and the main one with them: there is never none
    /// with a bar, nor one left on a monitor that is not the main one now.
    #[test]
    fn it_follows_the_monitors() {
        set("main", "off");
        let tells = |names: &[&str], wanted: &str| {
            let main = main_with(names, wanted).unwrap_or_default();
            let new = tell(names.iter().map(|n| (*n).to_owned()).collect(), &main);
            (new, who(names).0, several())
        };
        let one = |n: &str| vec![n.to_owned()];
        assert_eq!(tells(&["eDP-1"], ""), (true, one("eDP-1"), false));
        assert_eq!(tells(&["eDP-1"], ""), (false, one("eDP-1"), false));
        assert_eq!(tells(&["eDP-1", "HDMI-A-1"], ""), (true, one("eDP-1"), true));
        // Chosen in Ajustes, with the same monitors.
        assert_eq!(tells(&["eDP-1", "HDMI-A-1"], "HDMI-A-1"), (true, one("HDMI-A-1"), true));
        // Unplugged, and plugged again under another name.
        assert_eq!(tells(&["eDP-1"], "HDMI-A-1"), (true, one("eDP-1"), false));
        assert_eq!(tells(&["eDP-1", "HDMI-A-2"], "HDMI-A-1"), (true, one("eDP-1"), true));
        // The lid is closed: the panel goes away.
        assert_eq!(tells(&["HDMI-A-1"], ""), (true, one("HDMI-A-1"), false));
        // All of them, for a moment: whoever comes first has it.
        tell(Vec::new(), "");
        assert!(bar("DP-1"));
        cfg::install(Settings::builtin());
    }
}
