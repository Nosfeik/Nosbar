use super::scan::{self, Found, Said};
use super::*;
use crate::settings::{self as cfg, Settings, Val};

fn all() -> Vec<Found> {
    scan::all(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")))
}

#[test]
fn the_choice_wins_and_auto_is_the_system_if_it_is_one_of_the_two() {
    let of = |v: &str| {
        let mut s = Settings::builtin();
        s.set("general.language", Val::Str(v.into())).unwrap();
        s.english()
    };
    assert!(Settings::builtin().english(), "English is the default");
    for spanish in [false, true] {
        PRETEND.set(spanish);
        assert_eq!((of("en"), of("es"), of("auto")), (true, false, !spanish));
    }
    PRETEND.set(false);
    let system = |vars: &[(&str, &str)]| spanish_in(&locales(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_owned())));
    assert!(system(&[("LANG", "es_MX.UTF-8")]) && system(&[("LANG", "es")]) && system(&[("LC_ALL", "es_ES@euro"), ("LANG", "en_US")]));
    // The first one that is one of the two; none of them is, English.
    assert!(system(&[("LANG", "ca_ES.UTF-8"), ("LANGUAGE", "ca:es:en")]));
    assert!(!system(&[("LANG", "es_MX.UTF-8"), ("LANGUAGE", "en_US:es")]));
    for other in ["en_GB.UTF-8", "fr_FR.UTF-8", "et_EE.UTF-8", "C", "C.UTF-8", ""] {
        assert!(!system(&[("LANG", other)]), "{other}");
    }
}

#[test]
fn languages_of_the_session() {
    let of = |vars: &[(&str, &str)]| locales(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_string()));
    assert_eq!(of(&[("LANG", "en_US.UTF-8")]), ["en_US", "en"]);
    assert_eq!(of(&[("LANG", "es_MX.UTF-8"), ("LANGUAGE", "es_MX:es:en")]), ["es_MX", "es", "en"]);
    assert_eq!(of(&[("LANG", "sr_RS@latin"), ("LC_ALL", "")]), ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]);
    assert!(of(&[("LANG", "C"), ("LANGUAGE", "es")]).is_empty());
}

fn speak(lang: &str) {
    let mut s = Settings::builtin();
    s.set("general.language", Val::Str(lang.into())).unwrap();
    cfg::install(s);
}

#[test]
fn numbers_days_and_months_as_each_one_writes_them() {
    let d = chrono::NaiveDate::from_ymd_opt(2026, 9, 2).unwrap();
    let at = d.and_hms_opt(15, 5, 0).unwrap().and_utc();
    let said = |f: &str| cfg::format_clock(f, &at).unwrap();
    speak("es");
    assert_eq!((day_of_month(d, english()), said(short_date()), said(short_date_and_year())), ("2 de septiembre".into(), "2 sep".into(), "2 sep 2026".into()));
    assert_eq!((said("%A"), start(day(chrono::Weekday::Wed), 2), capital(day(chrono::Weekday::Sat))), ("miércoles".into(), "mi", "Sábado".into()));
    assert_eq!((percent(79.6), count(1, ("ventana", "ventanas"), ("window", "windows"))), ("80 %".into(), "1 ventana".into()));
    speak("en");
    assert_eq!((day_of_month(d, english()), said(short_date()), said(short_date_and_year())), ("September 2".into(), "Sep 2".into(), "Sep 2, 2026".into()));
    assert_eq!((said("%A"), start(day(chrono::Weekday::Wed), 2), month(8)), ("Wednesday".into(), "We", "September"));
    assert_eq!((percent(79.6), count(3, ("ventana", "ventanas"), ("window", "windows"))), ("80%".into(), "3 windows".into()));
    assert_eq!((count(0, ("a", "b"), ("window", "windows")), with("{} left", &"2 h")), ("0 windows".into(), "2 h left".into()));
}

// ---------------------------------------------------------------- the code itself

/// Whether the bar says `text`, and not the user's things: it is a half of a
/// pair, or a phrase of one with its hole filled.
pub fn ours() -> impl Fn(&str) -> bool {
    let (mut whole, mut holes) = (std::collections::HashSet::new(), Vec::new());
    for f in all() {
        if let Said::Pair(es, en) = f.said {
            for t in [es, en].into_iter().filter(|t| t.chars().filter(|c| c.is_alphabetic()).count() > 1) {
                match t.split_once("{}") {
                    Some((a, b)) => holes.push((a.to_owned(), b.to_owned())),
                    None => drop(whole.insert(t)),
                }
            }
        }
    }
    move |t| {
        let t = t.trim();
        let filled = |(a, b): &(String, String)| t.len() > a.len() + b.len() && t.starts_with(a.as_str()) && t.ends_with(b.as_str()) && a.len() + b.len() > 3;
        let counted = t.split_once(' ').filter(|(n, _)| n.parse::<u32>().is_ok()).map(|(_, what)| what);
        whole.contains(t) || whole.contains(capital(t).as_str()) || counted.is_some_and(|w| whole.contains(w)) || holes.iter().any(filled)
    }
}

#[test]
fn the_reader_reads() {
    let t = |code: &str| scan::found("x.rs", &scan::shipped(scan::tokens(code)).0);
    let one = |code: &str| t(code).into_iter().map(|f| f.said).collect::<Vec<_>>();
    let pair = |a: &str, b: &str| Said::Pair(a.into(), b.into());
    assert_eq!(one(r#"let x = tr("Abrir", "Open"); // "nada""#), [pair("Abrir", "Open")]);
    assert_eq!(one("f('\"', 'a', r#\"Sin \"red\"\"#, b\"No\")"), [Said::One("Sin \"red\"".into())]);
    assert_eq!(one("#[cfg(test)]\nmod tests { fn a() { say(\"Hola\") } }\nconst A: &str = \"B\\u{e1}\\n\";"), [Said::One("Bá\n".into())]);
    assert_eq!(one("#[test]\nfn a() { b(\"x\") }\n#[derive(Debug)] struct S; f(\"y\")"), [Said::One("y".into())]);
    assert_eq!(scan::shipped(scan::tokens("#[cfg(test)]\nmod shots;\nmod real;")).1, ["shots"]);
    assert_eq!(one("count(n, (\"línea\", \"líneas\"), (\"line\", \"lines\"))"), [pair("línea", "line"), pair("líneas", "lines")]);
    assert_eq!(one("Section { id: \"bar\", es: \"Barra\", en: \"Bar\" }"), [Said::One("bar".into()), pair("Barra", "Bar")]);
    assert_eq!(t("a(\"uno\",\n\"two\"); label(&format!(\"x y\"))")[1].line, 2);
    for es in ["Batería", "Sin red", "¿Borrar?", "Abrir la carpeta", "Quedan {n} por ver", "Barra"] {
        assert!(scan::spanish(es), "{es}");
    }
    for en in ["Error", "Color", "Open the folder", "No results", "In all of them", "usage: x [--y es]", "Dock", "a {de} b"] {
        assert!(!scan::spanish(en) || en.contains("--"), "{en}");
    }
}

/// Every text there is has its two languages: neither half is empty, the
/// Spanish one isn't English nor the other way around, and both have the same
/// holes to fill.
#[test]
fn every_text_is_in_both_languages() {
    let all = all();
    let pairs: Vec<_> = all.iter().filter_map(|f| if let Said::Pair(es, en) = &f.said { Some((f, es, en)) } else { None }).collect();
    assert!(pairs.len() > 2000, "the reader lost them: {}", pairs.len());
    let holes = |s: &str| s.matches("{}").count();
    let mut wrong = Vec::new();
    for (f, es, en) in &pairs {
        let mut say = |what: &str| wrong.push(format!("{}:{} {what}: {es:?} {en:?}", f.file, f.line));
        // The two of a list of programs, keys or names are not a text.
        let said = f.to.ends_with("tr") || scan::spanish(es);
        if said && (es.trim().is_empty() || en.trim().is_empty()) && !(es.is_empty() && en.is_empty()) {
            say("one of them is missing");
        }
        // What a command takes is written the same (`--language es|en`), and so
        // is what a key has on it.
        if f.to.ends_with("tr") && scan::spanish(&en.replace("es|en", "")) && !["Red", "Del", "en"].contains(&en.as_str()) && es != en {
            say("the English one is Spanish");
        }
        if holes(es) != holes(en) {
            say("other holes");
        }
        // A phrase that is the same in both was not translated.
        if f.to.ends_with("tr") && es == en && scan::prose(es) && es.trim().contains(' ') && !SAME.contains(&es.as_str()) {
            say("the same in both");
        }
    }
    assert!(wrong.is_empty(), "{} texts:\n{}", wrong.len(), wrong.join("\n"));
}

/// Phrases that are names, or that both languages write the same.
const SAME: &[&str] = &[];

/// Spanish outside the mechanism: whoever has the bar in English would read it.
/// It is a guess (`scan::spanish`): a letter that English doesn't have, one of a
/// list of common words, or a word that some Spanish half has and no English
/// one. It does not see a single word that is in none of them, Spanish put
/// together from pieces, or what an outside program says.
#[test]
fn no_spanish_outside_of_the_mechanism() {
    use std::collections::HashSet;
    let all = all();
    let words = |s: &str| scan::without_holes(s).split(|c: char| !c.is_alphabetic()).map(str::to_lowercase).filter(|w| w.chars().count() > 3).collect::<Vec<_>>();
    let (mut es, mut en) = (HashSet::new(), HashSet::new());
    for f in &all {
        if let Said::Pair(a, b) = &f.said {
            if f.to.ends_with("tr") || scan::spanish(a) {
                es.extend(words(a));
                en.extend(words(b));
            }
        }
    }
    let ours: HashSet<_> = es.difference(&en).cloned().collect();
    let mut wrong = Vec::new();
    for f in &all {
        let Said::One(s) = &f.said else { continue };
        // The words that Ajustes finds a row by, in both languages.
        if f.to == "e" && f.file == "views/settings.rs" {
            continue;
        }
        let read = scan::prose(s) && (scan::spanish(s) || s.contains(' ') && words(s).iter().any(|w| ours.contains(w)));
        if read && !HEARD.iter().any(|(file, text)| f.file == *file && (text.is_empty() || s == text)) {
            wrong.push(format!("{}:{} {s:?}", f.file, f.line));
        }
    }
    assert!(wrong.is_empty(), "{} texts only in Spanish:\n{}", wrong.len(), wrong.join("\n"));
}

/// Spanish that is not said but heard: what is looked for in the launcher and in
/// Ajustes, what other programs write, and the names of languages.
const HEARD: &[(&str, &str)] = &[
    ("services/calc.rs", "raíz"),
    // What the extension of GNOME calls its methods and says of its errors.
    ("services/hypr/apps.rs", "apps.copiar: texto"),
    ("services/hypr/apps.rs", "apps.abrir: id"),
    ("services/hypr/aspecto.rs", "tema.gtk: expected {claro, oscuro}"),
    ("services/hypr/avisos.rs", "agenda.ver: desde, hasta"),
    ("services/hypr/dock.rs", "apps.fijar: id"),
    ("services/hypr/espacios.rs", ""),
    ("services/hypr/fondo.rs", ""),
    ("services/hypr/grabadora.rs", "sin ventana"),
    ("services/hypr/grabadora.rs", "sin monitor"),
    ("services/hypr/portapapeles.rs", "abrir: uri"),
    ("services/recorder/take/engine.rs", "sin ventana"),
    ("services/recorder/take/engine.rs", "sin monitor"),
    ("services/recorder/take/share.rs", "{PROGRAM}: {method}: {code}: sin ventana"),
    ("services/screenshot/gnome.rs", "GNOME: unexpected answer to captura.abrir"),
    // The gradients have no name in the editor.
    ("editor/frame.rs", "Red Flame"),
    // The code of a shader.
    ("services/hypr/fondo/shaders.rs", ""),
    // Titles of windows, and what GNOME says.
    ("services/hypr/portapapeles.rs", "navegación privada"),
    ("services/hypr/portapapeles.rs", "incógnito"),
    ("services/input_gnome.rs", "Asociación de teclas para "),
    ("services/notify_policy.rs", ""),
    // The label of a layout, a key, the letters a search folds, and each
    // language by its own name.
    ("services/keyboard.rs", "LA"),
    ("studio/keys.rs", "Del"),
    ("services/recorder/voice/tongues.rs", ""),
    // `city_name` has its English.
    ("services/weather.rs", "Ciudad de México"),
    // The other half is in this very file.
    ("i18n/scan.rs", ""),
    ("i18n/errors.rs", ""),
];
