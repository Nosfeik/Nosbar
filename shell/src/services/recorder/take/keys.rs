//! The keys of a recording. The extension only looks at them while a
//! recording with them goes on (`modulos/grabadora.js`, `_escuchar`), and so
//! does Hyprland (`services/hypr/grabadora.lua`); here they are named, and
//! what the mode does not allow is dropped again.
//!
//! What was pressed is only ever in the recording's own folder: nothing of
//! this may be printed, published on the bus, or kept anywhere else.

use std::path::Path;

use serde_json::{json, Value};

use super::clock::Pauses;

/// `recorder.keys`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    /// What has Ctrl, Alt or Super, and the keys that write nothing.
    Shortcuts,
    All,
}

impl Mode {
    pub const NAMES: &'static [&'static str] = &["off", "shortcuts", "all"];

    /// Anything it does not know is off.
    pub fn parse(s: &str) -> Self {
        match s {
            "shortcuts" => Mode::Shortcuts,
            "all" => Mode::All,
            _ => Mode::Off,
        }
    }

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
}

#[derive(Clone, PartialEq)]
pub enum What {
    /// Its name and the modifiers held, both as the log has them; `rep`: it
    /// is still held.
    Key { name: String, mods: String, rep: bool },
    Text(String),
}

/// Something pressed at `t`, on the machine's clock.
#[derive(Clone, PartialEq)]
pub struct Press {
    pub t: i64,
    pub what: What,
}

/// Not what it says: a `{:?}` somewhere must not write down a password.
impl std::fmt::Debug for Press {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Press({})", self.t)
    }
}

/// X's names of the keys that write nothing, and ours.
const NAMED: &[(u32, &str)] = &[
    (0xff08, "backspace"),
    (0xff09, "tab"),
    (0xfe20, "tab"),
    (0xff0d, "enter"),
    (0xff8d, "enter"),
    (0xff13, "pause"),
    (0xff1b, "esc"),
    (0xff50, "home"),
    (0xff51, "left"),
    (0xff52, "up"),
    (0xff53, "right"),
    (0xff54, "down"),
    (0xff55, "pageup"),
    (0xff56, "pagedown"),
    (0xff57, "end"),
    (0xff61, "print"),
    (0xff63, "insert"),
    (0xff67, "menu"),
    (0xff95, "home"),
    (0xff96, "left"),
    (0xff97, "up"),
    (0xff98, "right"),
    (0xff99, "down"),
    (0xff9a, "pageup"),
    (0xff9b, "pagedown"),
    (0xff9c, "end"),
    (0xff9e, "insert"),
    (0xff9f, "delete"),
    (0xffeb, "super"),
    (0xffec, "super"),
    (0xffff, "delete"),
];

/// The letter a key writes, if it writes one.
fn letter(sym: u32, unicode: u32) -> Option<char> {
    let c = match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        // The numeric keypad.
        0xffaa..=0xffb9 => char::from_u32(sym - 0xff80),
        _ => char::from_u32(unicode),
    };
    c.filter(|c| !c.is_control())
}

const SHIFT: u32 = 1;
const COMBINES: [(u32, &str); 3] = [(4, "ctrl"), (8, "alt"), (64, "super")];

fn name(sym: u32, unicode: u32, mods: u32) -> Option<(String, String)> {
    let mut held: Vec<&str> = COMBINES.iter().filter(|(bit, _)| mods & bit != 0).map(|c| c.1).collect();
    let mut shift = mods & SHIFT != 0;
    let name = if let Some((_, n)) = NAMED.iter().find(|(s, _)| *s == sym) {
        if *n == "super" {
            // Its own bit is not a modifier of it.
            held.retain(|m| *m != "super");
        }
        (*n).to_string()
    } else if (0xffbe..=0xffe0).contains(&sym) {
        format!("f{}", sym - 0xffbd)
    } else {
        let c = letter(sym, unicode)?;
        // Alone it is what someone writes, which is not a shortcut.
        if held.is_empty() {
            return None;
        }
        // "?" already says it took a Shift.
        shift &= c.is_alphabetic();
        if c == ' ' {
            "space".to_string()
        } else {
            c.to_lowercase().collect()
        }
    };
    if shift {
        let at = held.iter().position(|m| *m == "super").unwrap_or(held.len());
        held.insert(at, "shift");
    }
    Some((name, held.join("+")))
}

/// A batch of the extension, with only what `mode` allows.
pub fn batch(v: &Value, mode: Mode) -> Vec<Press> {
    if mode == Mode::Off {
        return vec![];
    }
    let list = v["teclas"].as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|k| {
            let t = k[0].as_i64()?;
            if let Some(text) = k[1].as_str() {
                return (mode == Mode::All && !text.is_empty()).then(|| Press { t, what: What::Text(text.to_owned()) });
            }
            let n = |i: usize| k[i].as_u64().and_then(|n| u32::try_from(n).ok());
            let (name, mods) = name(n(1)?, n(2)?, n(3)?)?;
            Some(Press { t, what: What::Key { name, mods, rep: k[4] == true } })
        })
        .collect()
}

/// Only what was pressed while it was being recorded.
pub fn recorded(keys: Vec<Press>, written: i64, pauses: &Pauses) -> Vec<Press> {
    keys.into_iter().filter(|k| k.t >= written && pauses.squeeze(k.t).is_some()).collect()
}

/// As the journal keeps them, to be read back by `kept`.
pub fn line(keys: &[Press]) -> Value {
    let one = |k: &Press| match &k.what {
        What::Text(s) => json!([k.t, s]),
        What::Key { name, mods, rep } => json!([k.t, name, mods, rep]),
    };
    json!({"keys": keys.iter().map(one).collect::<Vec<_>>()})
}

pub fn kept(v: &Value) -> Vec<Press> {
    let list = v["keys"].as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|k| {
            let (t, s) = (k[0].as_i64()?, k[1].as_str()?.to_owned());
            let what = match k[2].as_str() {
                Some(mods) => What::Key { name: s, mods: mods.to_owned(), rep: k[3] == true },
                None => What::Text(s),
            };
            Some(Press { t, what })
        })
        .collect()
}

/// Its line in `cursor.jsonl`, at `ms` of the video.
pub fn entry(ms: i64, what: &What) -> String {
    match what {
        What::Text(s) => format!(r#"{{"t":{ms},"text":{}}}"#, json!(s)),
        What::Key { name, mods, rep } => {
            let mods = if mods.is_empty() { String::new() } else { format!(r#","mods":"{mods}""#) };
            let rep = if *rep { r#","rep":true"# } else { "" };
            format!(r#"{{"t":{ms},"key":{}{mods}{rep}}}"#, json!(name))
        }
    }
}

/// Take out of the log in `dir`, for good, the keys pressed at the times
/// (ms) that `gone` says. False: there was none.
pub fn forget(dir: &Path, gone: impl Fn(u64) -> bool) -> Result<bool, String> {
    let file = dir.join(super::finish::POINTER);
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    let log = match std::fs::read_to_string(&file) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(fail(e)),
    };
    let Some(left) = stripped(&log, gone) else { return Ok(false) };
    if !crate::services::guard::may_write(&file) {
        return Err(format!("{}: not in test mode", file.display()));
    }
    // Whole or not at all: it has the pointer too.
    let new = file.with_extension("jsonl.new");
    std::fs::write(&new, left).and_then(|()| std::fs::rename(&new, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        fail(e)
    })?;
    Ok(true)
}

/// A log without those keys. None: it had none.
fn stripped(log: &str, gone: impl Fn(u64) -> bool) -> Option<String> {
    let of_keys = |l: &str| {
        let Ok(v) = serde_json::from_str::<Value>(l) else { return false };
        (!v["key"].is_null() || !v["text"].is_null()) && gone(v["t"].as_u64().unwrap_or(0))
    };
    let left: Vec<&str> = log.lines().filter(|l| !of_keys(l)).collect();
    (left.len() < log.lines().count()).then(|| left.iter().map(|l| format!("{l}\n")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(sym: u32, mods: u32) -> Option<(String, String)> {
        name(sym, 0, mods)
    }

    fn is(sym: u32, mods: u32, key: &str, held: &str) {
        assert_eq!(named(sym, mods), Some((key.to_string(), held.to_string())), "{sym:x}/{mods}");
    }

    #[test]
    fn names_of_the_keys() {
        is('P' as u32, 5, "p", "ctrl+shift");
        is('c' as u32, 4, "c", "ctrl");
        is('?' as u32, 5, "?", "ctrl");
        is(' ' as u32, 64, "space", "super");
        is(0xff51, 0, "left", "");
        is(0xff51, 64 + 1, "left", "shift+super");
        is(0xfe20, 1, "tab", "shift");
        is(0xffbe, 0, "f1", "");
        is(0xffc9, 8, "f12", "alt");
        is(0xffeb, 0, "super", "");
        is(0xffec, 64, "super", "");
        is(0xffb1, 4, "1", "ctrl");
        // Num Lock and Caps Lock are not held.
        is(0xffff, 16 + 2, "delete", "");
        // What someone writes is not a shortcut, neither with Shift nor AltGr.
        for (sym, mods) in [('a' as u32, 0), ('A' as u32, 1), ('@' as u32, 128), (0xf1, 0), (0x0100_4f60, 0), (0xffb1, 16), (0xfe51, 0), (0xffe1, 0)] {
            assert_eq!(named(sym, mods), None, "{sym:x}/{mods}");
        }
    }

    /// Whatever the extension says, the mode is kept here too.
    #[test]
    fn the_mode_decides() {
        let v = json!({"teclas": [[1, "s"], [2, 0x61, 97, 0, false], [3, 0x63, 99, 4, false], [4, 0xff0d, 13, 0, true], ["x"], [5]]});
        assert!(batch(&v, Mode::Off).is_empty());
        let short = batch(&v, Mode::Shortcuts);
        assert_eq!(short.iter().map(|k| k.t).collect::<Vec<_>>(), [3, 4]);
        assert!(short[1].what == What::Key { name: "enter".into(), mods: String::new(), rep: true });
        assert_eq!(batch(&v, Mode::All).iter().map(|k| k.t).collect::<Vec<_>>(), [1, 3, 4]);
        for m in [Mode::Off, Mode::Shortcuts, Mode::All] {
            assert_eq!(Mode::parse(m.name()), m);
        }
        assert_eq!(Mode::parse("everything"), Mode::Off);
        assert_eq!(format!("{:?}", batch(&v, Mode::All)[0]), "Press(1)");
    }

    #[test]
    fn nothing_from_before_it_or_from_a_pause() {
        let mut p = Pauses::default();
        p.set(true, 200);
        p.set(false, 300);
        let v = json!({"teclas": [[50, 0xff0d, 0, 0], [150, 0xff0d, 0, 0], [250, 0xff0d, 0, 0], [350, 0xff0d, 0, 0]]});
        let at = |p: &Pauses| recorded(batch(&v, Mode::All), 100, p).iter().map(|k| k.t).collect::<Vec<_>>();
        assert_eq!(at(&p), [150, 350]);
        p.set(true, 340);
        assert_eq!(at(&p), [150]);
    }

    #[test]
    fn the_journal_gives_them_back() {
        let v = json!({"teclas": [[1, "ñ"], [2, 0x63, 99, 5, false], [3, 0xff51, 0, 0, true]]});
        let keys = batch(&v, Mode::All);
        assert!(kept(&line(&keys)) == keys);
        assert!(kept(&json!({"puntos": []})).is_empty());
    }

    #[test]
    fn in_the_log_and_out_of_it() {
        let key = |mods: &str, rep| What::Key { name: "p".into(), mods: mods.into(), rep };
        assert_eq!(entry(5, &key("ctrl+shift", false)), r#"{"t":5,"key":"p","mods":"ctrl+shift"}"#);
        assert_eq!(entry(5, &key("", true)), r#"{"t":5,"key":"p","rep":true}"#);
        assert_eq!(entry(5, &What::Text("\"".into())), r#"{"t":5,"text":"\""}"#);
        let log = "{\"t\":0,\"x\":0.1,\"y\":0.1}\n{\"t\":1,\"key\":\"p\"}\n{\"t\":1,\"text\":\"a\"}\n{\"t\":2,\"mark\":1}\n{\"half";
        assert_eq!(stripped(log, |_| true).unwrap(), "{\"t\":0,\"x\":0.1,\"y\":0.1}\n{\"t\":2,\"mark\":1}\n{\"half\n");
        assert_eq!(stripped("{\"t\":0,\"x\":0.1,\"y\":0.1}\n", |_| true), None);
        assert_eq!(stripped(log, |t| t > 1), None);
    }

    #[test]
    fn forgotten_for_good() {
        let dir = std::env::temp_dir().join(format!("nosbar-forget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(forget(&dir, |_| true), Ok(false));
        let file = dir.join("cursor.jsonl");
        std::fs::write(&file, "{\"t\":0,\"x\":0.1,\"y\":0.1}\n{\"t\":1,\"text\":\"a\"}\n{\"t\":9,\"key\":\"p\"}\n").unwrap();
        assert_eq!(forget(&dir, |t| t < 5), Ok(true));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"t\":0,\"x\":0.1,\"y\":0.1}\n{\"t\":9,\"key\":\"p\"}\n");
        assert_eq!((forget(&dir, |_| true), forget(&dir, |_| true)), (Ok(true), Ok(false)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing is left beside it");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
