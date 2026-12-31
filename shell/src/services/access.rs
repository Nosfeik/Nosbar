//! What the person asked the whole system for: bigger text, more contrast,
//! less motion. The bar does the same unless its own settings say otherwise
//! (Ajustes → Accesibilidad: `accessibility.text`, `accessibility.contrast` and
//! `animations.reduced`, all "auto" at first).
//!
//! It is in GSettings, on GNOME and in any session with its schemas, and they
//! are only read. Where there are none, what the desktop's portal says, if it
//! is running: it is never started for this (one that comes up before the
//! session knows no screens).

use std::process::Stdio;
#[cfg(not(test))]
use std::sync::Mutex;

use serde_json::{json, Value};

use super::{appearance, util};

pub const TOPIC: &str = "access";

const INTERFACE: &str = "org.gnome.desktop.interface";
const A11Y: &str = "org.gnome.desktop.a11y.interface";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wants {
    /// In percent.
    pub text: u32,
    pub contrast: bool,
    pub still: bool,
}

pub const NOTHING: Wants = Wants { text: 100, contrast: false, still: false };

#[cfg(not(test))]
static NOW: Mutex<Wants> = Mutex::new(NOTHING);
#[cfg(test)]
thread_local! {
    static NOW: std::cell::Cell<Wants> = const { std::cell::Cell::new(NOTHING) };
}

/// The last that was heard.
pub fn now() -> Wants {
    #[cfg(not(test))]
    return *NOW.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(test)]
    NOW.get()
}

pub fn set(wants: Wants) {
    #[cfg(not(test))]
    {
        *NOW.lock().unwrap_or_else(|e| e.into_inner()) = wants;
    }
    #[cfg(test)]
    NOW.set(wants);
}

/// `org.gnome.desktop.interface text-scaling-factor 1.25` and the rest. None:
/// nothing of it is there.
fn parse(all: &str) -> Option<Wants> {
    let get = |schema: &str, key: &str| all.lines().find_map(|l| l.strip_prefix(schema)?.strip_prefix(' ')?.strip_prefix(key)?.strip_prefix(' ')).map(str::trim);
    let text = get(INTERFACE, "text-scaling-factor");
    let animates = get(INTERFACE, "enable-animations");
    text.or(animates)?;
    Some(Wants {
        text: percent(text.and_then(|t| t.parse().ok()).unwrap_or(1.0)),
        contrast: get(A11Y, "high-contrast") == Some("true"),
        still: animates == Some("false") || get(A11Y, "reduced-motion") == Some("'reduce'"),
    })
}

/// Smaller text is not something to follow: the bar's is as small as it gets.
fn percent(factor: f64) -> u32 {
    if factor.is_finite() { (factor.clamp(1.0, 1.5) * 100.0).round() as u32 } else { 100 }
}

fn settings() -> Option<Wants> {
    let list = |schema: &str| {
        let out = util::command("gsettings").args(["list-recursively", schema]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    parse(&(list(INTERFACE)? + &list(A11Y).unwrap_or_default()))
}

/// The portal's `org.freedesktop.appearance`: 1 is more contrast, or less
/// motion. It has no size of the text.
fn portal() -> Option<Wants> {
    let conn = zbus::blocking::Connection::session().ok()?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&conn).ok()?;
    const NAME: &str = "org.freedesktop.portal.Desktop";
    if !bus.name_has_owner(NAME.try_into().ok()?).ok()? {
        return None;
    }
    let ask = |key: &str| {
        let reply = conn.call_method(Some(NAME), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Settings"), "ReadOne", &("org.freedesktop.appearance", key)).ok()?;
        let body = reply.body();
        let v: zbus::zvariant::Value = body.deserialize().ok()?;
        v.downcast_ref::<u32>().ok()
    };
    let (contrast, motion) = (ask("contrast"), ask("reduced-motion"));
    contrast.or(motion)?;
    Some(Wants { contrast: contrast == Some(1), still: motion == Some(1), ..NOTHING })
}

/// Look now, and remember it: the bar comes up as it is going to be.
pub fn look() -> Wants {
    let wants = settings().or_else(portal).unwrap_or(NOTHING);
    set(wants);
    wants
}

/// The same for a process of its own, which can't be late for this: the lock
/// screen, an editor.
pub fn glance() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        look();
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(std::time::Duration::from_millis(150));
}

fn told(w: Wants) -> Value {
    json!({"text": w.text, "contrast": w.contrast, "still": w.still})
}

/// Follow it, once the bar took the first look.
pub fn start() {
    let _ = std::thread::Builder::new().name("access".into()).stack_size(256 << 10).spawn(|| {
        appearance::on_change(&["text-scaling-factor", "enable-animations", "/org/gnome/desktop/a11y/interface/high-contrast", "/org/gnome/desktop/a11y/interface/reduced-motion"], || {
            let before = now();
            let after = look();
            if before != after {
                crate::bus::publish(TOPIC, &told(after));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_desktop_says() {
        let all = |text: &str, moves: &str, contrast: &str, motion: &str| {
            format!("{INTERFACE} enable-animations {moves}\n{INTERFACE} text-scaling-factor {text}\n{INTERFACE} color-scheme 'default'\n\
                     {A11Y} high-contrast {contrast}\n{A11Y} reduced-motion {motion}\n")
        };
        assert_eq!(parse(&all("1.0", "true", "false", "'no-preference'")), Some(NOTHING));
        assert_eq!(parse(&all("1.25", "true", "true", "'no-preference'")), Some(Wants { text: 125, contrast: true, still: false }));
        assert!(parse(&all("1.0", "false", "false", "'no-preference'")).unwrap().still && parse(&all("1.0", "true", "false", "'reduce'")).unwrap().still);
        // As small as it is, and as big as it gets; what is not a number.
        for (text, want) in [("0.5", 100), ("3.0", 150), ("nan", 100), ("x", 100)] {
            assert_eq!(parse(&all(text, "true", "false", "''")).unwrap().text, want, "{text}");
        }
        // Older schemas have less, and other desktops none.
        assert_eq!(parse(&format!("{INTERFACE} enable-animations true\n")), Some(NOTHING));
        assert_eq!((parse(""), parse("No such schema")), (None, None));
    }

    /// The bar does what the system says until it is told something else, and
    /// does that whatever the system says.
    #[test]
    fn the_bars_own_wins() {
        use crate::settings::{Settings, Val};
        let mut s = Settings::builtin();
        let all = |s: &Settings| (s.text_size(), s.contrast(), s.effects(false).reduced);
        assert_eq!(all(&s), (100, false, false));
        set(Wants { text: 119, contrast: true, still: true });
        assert_eq!(all(&s), (119, true, true));
        s.set_cli("accessibility.text", "100").unwrap();
        s.set_cli("accessibility.contrast", "off").unwrap();
        s.set_cli("animations.reduced", "off").unwrap();
        assert_eq!(all(&s), (100, false, false));
        set(NOTHING);
        s.set_cli("accessibility.text", "150").unwrap();
        s.set_cli("accessibility.contrast", "on").unwrap();
        // As older files and presets have it.
        s.set("animations.reduced", Val::Bool(true)).unwrap();
        assert_eq!(all(&s), (150, true, true));
        assert!(s.to_toml().contains("reduced = true"), "{}", s.to_toml());
        for (k, v) in [("accessibility.text", "130"), ("accessibility.contrast", "maybe"), ("animations.reduced", "")] {
            assert!(s.set_cli(k, v).is_err(), "{k} {v}");
        }
        for k in ["accessibility.text", "accessibility.contrast", "animations.reduced"] {
            s.set_cli(k, "auto").unwrap();
        }
        assert_eq!((all(&s), s.to_toml()), ((100, false, false), Settings::builtin().to_toml()));
    }
}
