//! Which workspace the windows of an app open on, and whether they float
//! (Ajustes → Ventanas, `nosbar rule`): one line of settings.toml.
//!
//! ```toml
//! [windows]
//! rules = "spotify.desktop=5 stay, org.gnome.Nautilus.desktop|nautilus|thunar=float medium"
//! ```
//!
//! Each rule is who it is for and what it does. Who: the desktop id of the app
//! and the other names its windows may have (`classes_of`), or only names for
//! an app without an entry. They are all kept here, so whoever applies the
//! rules needs nothing else, and an app that comes from another package later
//! is still known by the ones it shares. What: a workspace, `stay` if opening
//! there doesn't take the user along, and `float` with one of `Size`.
//!
//! On Hyprland they are rules of its config (`hypr/reglas.rs`); on GNOME the
//! extension applies them. Both answer `reglas.poner`.

use serde_json::{json, Value};
use std::process::ExitCode;
use std::sync::Mutex;

use super::{apps, gnome};
use crate::i18n::tr;
use crate::settings::{self as cfg, Settings};

pub const KEY: &str = "windows.rules";
/// The workspaces there can be (`workspaces.count`).
pub const SPACES: u8 = 10;
const DESKTOP: &str = ".desktop";

/// How big a floating window opens, by the monitor it opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// The one the app asks for.
    Own,
    Small,
    Medium,
    Large,
}

impl Size {
    pub const ALL: [Self; 4] = [Self::Own, Self::Small, Self::Medium, Self::Large];

    pub fn word(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == word)
    }
    /// Of the monitor.
    pub fn part(self) -> Option<(f64, f64)> {
        match self {
            Self::Own => None,
            Self::Small => Some((0.50, 0.60)),
            Self::Medium => Some((0.68, 0.72)),
            Self::Large => Some((0.78, 0.80)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    /// The app first: its desktop id, or the class of its windows. Then the
    /// other names they may have.
    pub who: Vec<String>,
    /// 0: wherever it is opened.
    pub space: u8,
    /// It opens there without taking the user along.
    pub stay: bool,
    pub float: Option<Size>,
}

impl Rule {
    pub fn app(&self) -> &str {
        self.who.first().map_or("", String::as_str)
    }

    /// What the windows it is for may be called, each once, in any case.
    pub fn classes(&self) -> Vec<&str> {
        let mut all: Vec<&str> = Vec::new();
        for name in &self.who {
            let name = name.strip_suffix(DESKTOP).unwrap_or(name);
            if !name.is_empty() && !all.iter().any(|a| a.eq_ignore_ascii_case(name)) {
                all.push(name);
            }
        }
        all
    }

    pub fn is_for(&self, class: &str) -> bool {
        self.classes().iter().any(|c| c.eq_ignore_ascii_case(class))
    }

    fn parse(text: &str) -> Option<Self> {
        let (who, what) = text.split_once('=').unwrap_or((text, ""));
        let who: Vec<String> = who.split('|').map(|w| plain(w.trim())).filter(|w| !w.is_empty()).collect();
        let mut rule = Self { who, ..Self::default() };
        let mut words = what.split_whitespace().peekable();
        while let Some(word) = words.next() {
            match word {
                "stay" => rule.stay = true,
                "float" => {
                    let size = words.peek().and_then(|w| Size::parse(w));
                    if size.is_some() {
                        words.next();
                    }
                    rule.float = Some(size.unwrap_or(Size::Own));
                }
                // What another version wrote is skipped.
                _ => rule.space = word.parse().ok().filter(|n| *n <= SPACES).unwrap_or(rule.space),
            }
        }
        (!rule.who.is_empty()).then_some(rule)
    }

    fn does(&self) -> String {
        let mut words = Vec::new();
        if self.space > 0 {
            words.push(self.space.to_string());
        }
        if self.space > 0 && self.stay {
            words.push("stay".into());
        }
        if let Some(size) = self.float {
            words.push("float".into());
            if size != Size::Own {
                words.push(size.word().into());
            }
        }
        words.join(" ")
    }
}

/// The signs of the line, and what stands for them in a name.
const SIGNS: [(char, &str); 5] = [('%', "%25"), (',', "%2C"), ('=', "%3D"), ('|', "%7C"), ('\n', "%0A")];

fn escaped(name: &str) -> String {
    name.chars().map(|c| SIGNS.iter().find(|s| s.0 == c).map_or(c.to_string(), |s| s.1.to_owned())).collect()
}
fn plain(name: &str) -> String {
    // `%` last: an escaped one is not the start of another.
    SIGNS.iter().rev().fold(name.to_owned(), |n, (c, code)| n.replace(code, &c.to_string()))
}

pub fn parse(text: &str) -> Vec<Rule> {
    text.split(',').filter_map(Rule::parse).collect()
}

pub fn write(rules: &[Rule]) -> String {
    let one = |r: &Rule| format!("{}={}", r.who.iter().map(|w| escaped(w)).collect::<Vec<_>>().join("|"), r.does());
    rules.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// The rules of the settings, the last one that was added first.
pub fn of(s: &Settings) -> Vec<Rule> {
    parse(&s.s(KEY))
}

/// Another rule on top, with every name the windows of `app` may have, and
/// `seen`, the ones of the ones that are open.
pub fn added(mut rules: Vec<Rule>, app: &str, seen: &[String]) -> Vec<Rule> {
    if rules.iter().all(|r| r.app() != app) {
        rules.insert(0, Rule { who: who(app, seen), ..Rule::default() });
    }
    rules
}

fn who(app: &str, seen: &[String]) -> Vec<String> {
    let mut rule = Rule { who: vec![app.to_owned()], ..Rule::default() };
    let known = apps::index().map(|i| apps::classes_of(&i, app)).unwrap_or_default();
    for class in known.iter().chain(seen) {
        if !class.is_empty() && !rule.is_for(class) {
            rule.who.push(class.clone());
        }
    }
    rule.who
}

// ---------------------------------------------------------------- applied

/// What the rules were, to tell what changed.
static LAST: Mutex<Option<Vec<Rule>>> = Mutex::new(None);

/// They are somebody's here, and Ajustes shows them. On GNOME it is the
/// extension that says so: the one from before the last update doesn't.
pub fn kept() -> bool {
    super::hypr::has("reglas.poner") || gnome::last("reglas").is_some()
}

/// At start, and when they change. The windows that are open: see `told`.
pub fn apply(s: &Settings) {
    let now = of(s);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let was = last.replace(now.clone());
    if was.as_ref() != Some(&now) && kept() {
        gnome::send("reglas.poner", told(was.as_deref(), &now));
    }
}

/// GNOME's extension says it is there a little after we are, and again if it
/// is another one.
pub fn start() {
    if !crate::session::is_gnome() {
        return;
    }
    gnome::subscribe("reglas", |_| {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(now) = last.as_ref() {
            gnome::send("reglas.poner", told(None, now));
        }
    });
}

/// The rules for who applies them. `mueve` and `flota_ya`: that part is new,
/// and if the app has one window it does it now too. With several they stay
/// where the user has them. Nothing is new at the start (`was` is None).
fn told(was: Option<&[Rule]>, now: &[Rule]) -> Value {
    let one = |r: &Rule| {
        let before = was.map(|all| all.iter().find(|b| b.app() == r.app()).cloned().unwrap_or_default());
        let (part, size) = (r.float.and_then(Size::part), r.float.is_some());
        json!({
            "clases": r.classes().iter().map(|c| c.to_lowercase()).collect::<Vec<_>>(),
            "espacio": r.space,
            "queda": r.stay,
            "flota": size,
            "ancho": part.map(|p| p.0),
            "alto": part.map(|p| p.1),
            "mueve": r.space > 0 && before.as_ref().is_some_and(|b| b.space != r.space),
            "flota_ya": before.as_ref().is_some_and(|b| b.float != r.float),
        })
    };
    json!({"reglas": now.iter().map(one).collect::<Vec<_>>()})
}

// ---------------------------------------------------------------- the terminal

fn usage() -> &'static str {
    tr(
        "uso: rule [list] | rule APP [WORKSPACE|any] [stay|follow] [float [own|small|medium|large] | tile] [also CLASE]... | rule remove APP\n\
APP: su nombre, su id de escritorio o la clase de sus ventanas",
        "usage: rule [list] | rule APP [WORKSPACE|any] [stay|follow] [float [own|small|medium|large] | tile] [also CLASS]... | rule remove APP\n\
APP: its name, its desktop id or the class of its windows",
    )
}

/// `nosbar rule …`, in the process of who asks: only the change goes to the bar.
pub fn main(args: &[String]) -> ExitCode {
    match command(args) {
        Ok(said) => {
            if !said.is_empty() {
                println!("{said}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("nosbar: {}", crate::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    }
}

fn command(args: &[String]) -> Result<String, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let rules = of(&cfg::load());
    let index = apps::index_now();
    let name = |r: &Rule| apps::known_as(&index, &r.who).map_or_else(|| r.app().to_owned(), |a| a.entry.name.clone());
    let line = |r: &Rule| format!("{}\t{}\t{}", name(r), r.does(), r.who.join(" "));
    let new = match words.as_slice() {
        [] | ["list"] => return Ok(rules.iter().map(line).collect::<Vec<_>>().join("\n")),
        ["-h" | "--help" | "help"] => return Ok(usage().into()),
        ["remove", app] => {
            let who = found(&index, app);
            let left: Vec<Rule> = rules.iter().filter(|r| r.app() != who && r.app() != *app).cloned().collect();
            if left.len() == rules.len() {
                return Err(format!("rule: none for {app}"));
            }
            left
        }
        ["remove", ..] | [_] => return Err(usage().into()),
        [app, what @ ..] => {
            let who = found(&index, app);
            if !who.ends_with(DESKTOP) {
                eprintln!("nosbar: no app is called {who}: the rule is for the windows of that class");
            }
            with(rules, &who, what)?
        }
    };
    crate::ipc::run_client(&["settings", "set", KEY, &write(&new)].map(str::to_owned))?;
    // Who it turned out to be for.
    let app = found(&index, words[0]);
    Ok(new.iter().find(|r| r.app() == app).map(line).unwrap_or_default())
}

/// The desktop id of what somebody typed, or it is the class of a window.
fn found(index: &apps::Index, said: &str) -> String {
    let id = |a: &apps::App| a.entry.id.clone();
    let same = |a: &&apps::App| a.entry.id == said || a.entry.id.strip_suffix(DESKTOP) == Some(said);
    // By its name in any language.
    let called = |a: &&apps::App| a.entry.other_names.iter().chain([&a.entry.name]).any(|n| apps::fold(n) == apps::fold(said));
    let known = index.apps.iter().find(same).or_else(|| index.apps.iter().find(called));
    known.map(id).or_else(|| apps::known_as(index, &[said.to_owned()]).map(id)).unwrap_or_else(|| said.to_owned())
}

fn with(rules: Vec<Rule>, app: &str, what: &[&str]) -> Result<Vec<Rule>, String> {
    let mut rules = added(rules, app, &[]);
    let rule = rules.iter_mut().find(|r| r.app() == app).ok_or_else(usage)?;
    let mut words = what.iter().peekable();
    while let Some(word) = words.next() {
        match *word {
            "any" => rule.space = 0,
            "stay" => rule.stay = true,
            "follow" => rule.stay = false,
            "tile" => rule.float = None,
            "float" => {
                let size = words.peek().and_then(|w| Size::parse(w));
                if size.is_some() {
                    words.next();
                }
                rule.float = Some(size.unwrap_or(Size::Own));
            }
            "also" => {
                let class = words.next().ok_or_else(usage)?;
                if !rule.is_for(class) {
                    rule.who.push((*class).to_owned());
                }
            }
            n => rule.space = n.parse().ok().filter(|n| (1..=SPACES).contains(n)).ok_or_else(|| format!("rule: {n}?\n{}", usage()))?,
        }
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(who: &[&str], space: u8, stay: bool, float: Option<Size>) -> Rule {
        Rule { who: who.iter().map(|w| (*w).to_owned()).collect(), space, stay, float }
    }

    #[test]
    fn a_line_and_back() {
        let all = [
            rule(&["spotify.desktop"], 5, true, None),
            rule(&["org.gnome.Nautilus.desktop", "nautilus", "thunar"], 0, false, Some(Size::Medium)),
            rule(&["org.gnome.Calculator.desktop"], 0, false, Some(Size::Own)),
            rule(&["just.added.desktop"], 0, false, None),
            // A window may be called anything.
            rule(&["Odd, a=b|c 100%2C"], 10, false, Some(Size::Large)),
        ];
        let line = write(&all);
        assert!(line.starts_with("spotify.desktop=5 stay, org.gnome.Nautilus.desktop|nautilus|thunar=float medium, org.gnome.Calculator.desktop=float, "), "{line}");
        assert_eq!(parse(&line), all);
        // The settings take it, and give it back from their file.
        let mut s = Settings::builtin();
        s.set_cli(KEY, &line).unwrap();
        let mut back = Settings::builtin();
        back.apply_user(&s.to_toml(), &mut Vec::new());
        assert_eq!(of(&back), all);
        assert!(parse("").is_empty() && parse(" , =5, |=float").is_empty());
        // What is not known is left out, and so is a workspace there can't be.
        assert_eq!(parse("a=3 pin float huge, b=99"), [rule(&["a"], 3, false, Some(Size::Own)), rule(&["b"], 0, false, None)]);
    }

    #[test]
    fn a_class_is_said_once_in_any_case() {
        let r = rule(&["org.telegram.desktop.desktop", "TelegramDesktop", "telegram-desktop", "telegramdesktop"], 7, true, None);
        assert_eq!(r.classes(), ["org.telegram.desktop", "TelegramDesktop", "telegram-desktop"]);
        assert!(r.is_for("telegramDesktop") && !r.is_for("telegram"));
    }

    #[test]
    fn who_applies_them_is_told_what_is_new() {
        let was = [rule(&["spotify.desktop"], 5, false, None), rule(&["calc"], 0, false, Some(Size::Own))];
        let start = told(None, &was);
        assert_eq!(start["reglas"][0]["clases"], json!(["spotify"]));
        assert_eq!((&start["reglas"][0]["espacio"], &start["reglas"][1]["flota"], &start["reglas"][1]["ancho"]), (&json!(5), &json!(true), &Value::Null));
        // At the start the windows that are there stay as they are.
        let new = |v: &Value, i: usize| (v["reglas"][i]["mueve"] == true, v["reglas"][i]["flota_ya"] == true);
        assert_eq!((new(&start, 0), new(&start, 1)), ((false, false), (false, false)));
        let now = [rule(&["spotify.desktop"], 6, true, Some(Size::Large)), was[1].clone(), rule(&["kitty.desktop"], 1, false, None)];
        let now = told(Some(&was), &now);
        assert_eq!((new(&now, 0), new(&now, 1), new(&now, 2)), ((true, true), (false, false), (true, false)));
        assert_eq!((&now["reglas"][0]["queda"], &now["reglas"][0]["ancho"]), (&json!(true), &json!(0.78)));
        // To open anywhere takes nothing from where it is.
        let free = told(Some(&was), &[rule(&["spotify.desktop"], 0, false, None)]);
        assert_eq!(new(&free, 0), (false, false));
        assert_eq!(told(Some(&was), &[])["reglas"], json!([]));
    }

    #[test]
    fn a_rule_is_typed_and_taken_away() {
        let one = with(Vec::new(), "spotify.desktop", &["5", "stay"]).unwrap();
        assert_eq!(one, [rule(&["spotify.desktop"], 5, true, None)]);
        // The rest of it stays.
        let one = with(one, "spotify.desktop", &["float", "large", "also", "Spotify", "also", "spotifast", "follow"]).unwrap();
        assert_eq!(one, [rule(&["spotify.desktop", "spotifast"], 5, false, Some(Size::Large))]);
        let two = with(one, "calc", &["float"]).unwrap();
        assert_eq!((two[0].app(), two[0].float, two.len()), ("calc", Some(Size::Own), 2), "the new one first");
        assert_eq!(with(two.clone(), "calc", &["any", "tile"]).unwrap()[0].float, None);
        assert!(with(two.clone(), "calc", &["11"]).is_err() && with(two.clone(), "calc", &["0"]).is_err() && with(two, "calc", &["also"]).is_err());
    }
}
