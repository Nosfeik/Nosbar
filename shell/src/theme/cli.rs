//! `nosbar theme list|use|export|import`: the themes from a terminal. They are
//! files, so the client reads and writes them by itself, with or without the bar;
//! only the one in use is the bar's to change.

use super::skin::{Broken, Modes, Skin};
use super::{schemes, store, Palette};
use crate::i18n::tr;
use std::path::Path;

pub const VERBS: [&str; 5] = ["list", "use", "export", "import", "delete"];

/// None: it is not one of these (`theme dark`).
pub fn client(args: &[String]) -> Option<Result<Option<String>, String>> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["theme", verb, rest @ ..] = a.as_slice() else { return None };
    if !VERBS.contains(verb) {
        return None;
    }
    // In the language of the bar.
    crate::settings::install(crate::settings::load());
    store::quiet();
    store::refresh();
    Some(match (*verb, rest) {
        ("list", []) => Ok(Some(list(&crate::settings::with(|s| s.s("notch.palette"))))),
        ("use", [name]) => named(name).and_then(|(slug, _)| wear(&slug)).map(|()| None),
        ("export", [name]) => named(name).map(|(_, s)| Some(s.to_toml().trim_end().to_owned())),
        ("export", [name, to]) => named(name).and_then(|(_, s)| export(&s, Path::new(to))).map(|()| None),
        ("import", [from]) => import(Path::new(from)).map(|(slug, _)| Some(slug)),
        // A broken one is deleted too, by the name of its file.
        ("delete", [name]) => match store::list().into_iter().find(|(slug, l)| slug == name && l.is_err()) {
            Some((slug, _)) => delete(slug).map(|()| None),
            None => named(name).and_then(|(slug, _)| delete(&slug)).map(|()| None),
        },
        _ => Err(format!("{}: theme list | use NAME | export NAME [FILE] | import FILE | delete NAME", tr("uso", "usage"))),
    })
}

/// `* slug  Name` of each one, the one in use with its mark; a broken one with what
/// is wrong in it.
fn list(now: &str) -> String {
    let one = |slug: &str, name: String| format!("{} {slug:<20} {name}", if slug == now { '*' } else { ' ' });
    let half = |s: &Skin| match s.modes {
        Modes::Both => "",
        Modes::Dark => tr(" (oscuro)", " (dark)"),
        Modes::Light => tr(" (claro)", " (light)"),
    };
    let shell = Palette::ALL.iter().map(|p| one(p.as_str(), p.label()));
    let own = store::list().into_iter().map(|(slug, l)| match l {
        Ok(l) => one(slug, l.skin.name.clone() + half(&l.skin)),
        Err(e) => one(slug, format!("! {e}")),
    });
    shell.chain(own).collect::<Vec<_>>().join("\n")
}

fn named(name: &str) -> Result<(String, Skin), String> {
    if let Some((_, Err(e))) = store::list().into_iter().find(|(slug, _)| *slug == name) {
        return Err(format!("{name}: {e}"));
    }
    store::by_name(name).ok_or_else(|| format!("{}: {name}", tr("no existe ese tema", "there is no such theme")))
}

fn wear(slug: &str) -> Result<(), String> {
    let ask = |a: &[&str]| crate::ipc::run_client(&a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    // It may have read that file before somebody wrote in it.
    ask(&["theme", "reload"])?;
    ask(&["settings", "set", "notch.palette", slug]).map(drop)
}

pub fn export(skin: &Skin, to: &Path) -> Result<(), String> {
    crate::settings::write_atomic(to, skin.to_toml())
}

/// The theme of a file of ours, or of a scheme, with the file's name if it has none.
pub fn import(from: &Path) -> Result<(String, Skin), String> {
    let said = |e: Broken| format!("{}: {e}", from.display());
    let mut skin = store::text_of(from).and_then(|t| schemes::read(&t)).map_err(said)?;
    if skin.name.is_empty() {
        skin.name = super::skin::clean_name(&from.file_stem().unwrap_or_default().to_string_lossy());
    }
    skin.name = store::free_name(&skin.name);
    Ok((store::create(skin.clone())?, skin))
}

fn delete(slug: &str) -> Result<(), String> {
    if Palette::NAMES.contains(&slug) {
        return Err(tr("los temas de nosbar no se borran", "the themes of nosbar are not deleted").into());
    }
    store::remove(slug)
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{skin, Here};
    use super::*;

    #[test]
    fn a_theme_is_shared_as_a_file() {
        let here = Here::new("cli");
        let slug = store::create(skin("Compartido", 0x10141a, 0x7cc4a1)).unwrap();
        let out = here.path().join("out/mine.toml");
        export(&named("Compartido").unwrap().1, &out).unwrap();
        let (again, _) = import(&out).unwrap();
        assert_ne!(again, slug);
        let (a, b) = (store::loaded(&slug).unwrap().skin.clone(), store::loaded(&again).unwrap().skin.clone());
        assert_eq!((b.name.as_str(), a.dark), ("Compartido 2", b.dark));
        let text = list(&slug);
        assert!(text.contains(&format!("* {slug}")) && text.contains("  nosbar") && text.contains("Compartido 2"), "{text}");
        // One of the shell's goes out as any other.
        export(&named("midnight").unwrap().1, &out).unwrap();
        assert_eq!(import(&out).unwrap().1.dark, Skin::of(Palette::Midnight).dark);
        std::fs::write(&out, "[dark]\nbackground = 3x").unwrap();
        assert!(import(&out).unwrap_err().contains('2'));
        assert!(import(&here.path().join("none")).is_err() && named("nobody").is_err() && delete("nosbar").is_err());
        std::fs::write(here.path().join("roto.toml"), "[dark]\n???").unwrap();
        store::refresh();
        assert!(list("").contains("! ") && named("roto").is_err());
        for (s, _) in store::list().into_iter().filter(|(s, _)| s.starts_with("compartido") || s.starts_with("midnight") || *s == "roto") {
            let _ = store::remove(s);
        }
    }
}
