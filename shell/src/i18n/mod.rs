//! The language of all that a person reads: English, or Spanish.
//!
//! There is one way to say something: `tr("Abrir", "Open")`, both languages in
//! the place where it is shown, so none can be left without the other. A table
//! has its rows as pairs (`("Azul", "Blue")`) and says them with `tr` when it
//! shows them. A phrase with something inside is one phrase in each language,
//! with its hole: `with(tr("Quedan {}", "{} left"), &time)`; halves put
//! together come out in the wrong order in one of the two. What is counted
//! goes through `count`, and the days and the months are here.
//!
//! `general.language` is `en` (the default), `es`, or `auto`: the system's, if
//! it is one of the two. A change is seen at once: the views are drawn again,
//! and `prefs::update` tells the services that keep something said.
//!
//! `tests` reads the code: no Spanish outside of this, nothing without its pair,
//! and no English half that is Spanish (`scan` is how). What programs read (the
//! log, the names of topics, D-Bus) is in English or is no language at all.

use std::cell::Cell;

pub mod errors;
#[cfg(test)]
pub mod scan;
#[cfg(test)]
pub mod tests;

thread_local! {
    /// The views' own settings say English (`settings::install`).
    static HERE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// The thread of the views has other settings.
pub fn install(english: bool) {
    HERE.set(Some(english));
}

/// On any thread: the views have their settings, the services `prefs`.
pub fn english() -> bool {
    HERE.get().unwrap_or_else(crate::services::prefs::english)
}

/// Spanish or English.
pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    either(english(), es, en)
}

/// The same for what already knows which one, or isn't a plain text.
pub const fn either(english: bool, es: &'static str, en: &'static str) -> &'static str {
    if english {
        en
    } else {
        es
    }
}

/// `phrase` with `what` in its hole, `{}`.
pub fn with(phrase: &str, what: &dyn std::fmt::Display) -> String {
    phrase.replacen("{}", &what.to_string(), 1)
}

/// "1 ventana", "3 windows": (one, many) in each language.
pub fn count(n: usize, es: (&'static str, &'static str), en: (&'static str, &'static str)) -> String {
    format!("{n} {}", if n == 1 { tr(es.0, en.0) } else { tr(es.1, en.1) })
}

// ---------------------------------------------------------------- the system's

/// `es_MX.UTF-8` → `es_MX`, `es`: what the session is in, best first, as
/// gettext reads it.
pub fn locales(env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let get = |k| env(k).filter(|v| !v.is_empty());
    let lang = get("LC_ALL").or_else(|| get("LC_MESSAGES")).or_else(|| get("LANG")).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    // LANGUAGE means nothing in the C locale (gettext).
    let several = if matches!(lang.as_str(), "" | "C" | "POSIX") { None } else { get("LANGUAGE") };
    for l in several.unwrap_or(lang).split(':') {
        let (base, modifier) = l.split_once('@').unwrap_or((l, ""));
        let base = base.split('.').next().unwrap_or("");
        if matches!(base, "" | "C" | "POSIX") {
            continue;
        }
        let short = base.split('_').next().unwrap_or(base);
        for name in [base, short] {
            let with = if modifier.is_empty() { name.to_owned() } else { format!("{name}@{modifier}") };
            for n in [with, name.to_owned()] {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// The first one it is in that is one of ours; if none is, English.
fn spanish_in(locales: &[String]) -> bool {
    let of = |l: &String| l.split(['_', '@']).next().map(str::to_owned).unwrap_or_default();
    locales.iter().map(of).find(|l| l == "es" || l == "en").is_some_and(|l| l == "es")
}

/// The system is in Spanish. It doesn't change while the bar is up.
pub fn system_spanish() -> bool {
    // The one of whoever runs the tests is not theirs.
    #[cfg(test)]
    return PRETEND.get();
    #[cfg(not(test))]
    {
        static ES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ES.get_or_init(|| spanish_in(&locales(|k| std::env::var(k).ok())))
    }
}
#[cfg(test)]
thread_local! {
    /// The system is in Spanish, for a test.
    pub static PRETEND: Cell<bool> = const { Cell::new(false) };
}

/// What `general.language` says.
pub fn says_english(setting: &str) -> bool {
    match setting {
        "es" => false,
        "auto" => !system_spanish(),
        _ => true,
    }
}

// ---------------------------------------------------------------- days and months

/// Monday first, as each language writes them in the middle of a phrase.
const DAYS: [(&str, &str); 7] = [
    ("lunes", "Monday"),
    ("martes", "Tuesday"),
    ("miércoles", "Wednesday"),
    ("jueves", "Thursday"),
    ("viernes", "Friday"),
    ("sábado", "Saturday"),
    ("domingo", "Sunday"),
];
const MONTHS: [(&str, &str); 12] = [
    ("enero", "January"),
    ("febrero", "February"),
    ("marzo", "March"),
    ("abril", "April"),
    ("mayo", "May"),
    ("junio", "June"),
    ("julio", "July"),
    ("agosto", "August"),
    ("septiembre", "September"),
    ("octubre", "October"),
    ("noviembre", "November"),
    ("diciembre", "December"),
];

pub fn day_in(d: chrono::Weekday, english: bool) -> &'static str {
    let (es, en) = DAYS[d.num_days_from_monday() as usize];
    either(english, es, en)
}
/// 0 is January.
pub fn month_in(month0: u32, english: bool) -> &'static str {
    MONTHS.get(month0 as usize).map_or("", |(es, en)| either(english, es, en))
}
pub fn day(d: chrono::Weekday) -> &'static str {
    day_in(d, english())
}
pub fn month(month0: u32) -> &'static str {
    month_in(month0, english())
}

/// The first `n` letters: "mié", "Wed", "Mi", "We". It is how both shorten
/// their days, and their months too.
pub fn start(name: &str, n: usize) -> &str {
    name.char_indices().nth(n).map_or(name, |(at, _)| &name[..at])
}

/// Its first letter in capitals: Spanish writes days and months without one,
/// and a title has it.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// "7 de diciembre", "December 7".
pub fn day_of_month(d: chrono::NaiveDate, english: bool) -> String {
    use chrono::Datelike;
    let month = month_in(d.month0(), english);
    if english {
        format!("{month} {}", d.day())
    } else {
        format!("{} de {month}", d.day())
    }
}

/// How a short date is written (`settings::format_clock`): "7 dic", "Dec 7".
pub fn short_date() -> &'static str {
    tr("%-d %b", "%b %-d")
}
pub fn short_date_and_year() -> &'static str {
    tr("%-d %b %Y", "%b %-d, %Y")
}

/// "80 %" and "80%": each language in its own way.
pub fn percent(n: f64) -> String {
    with(tr("{} %", "{}%"), &n.round())
}
