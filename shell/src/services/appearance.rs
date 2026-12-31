//! Follow GNOME's `org.gnome.desktop.interface color-scheme` (light/dark).
//!
//! dconf-service announces every write with `ca.desrt.dconf.Writer.Notify`
//! (prefix, changed keys, tag) on the session bus; GSettings clients listen
//! to the same signal. On a change under the interface schema the value is
//! read once with `gsettings get` and published on the `color_scheme` topic:
//! `{"scheme": "dark" | "light" | "default", "seq": N}`. Nothing is
//! published at startup: the bar's own theme wins then (theme-mono applies
//! it to GSettings when the session starts).
//!
//! On GNOME the helper extension tells it instead (`tema`), at startup too:
//! there GNOME's own theme wins, and its accent color comes along. So does
//! `hypr/sesion.rs` on Hyprland, from the same settings.

use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use zbus::blocking::{Connection, MessageIterator};
use zbus::{MatchRule, MessageType};

const FOLDER: &str = "/org/gnome/desktop/interface/";
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Does a dconf Notify (prefix + relative changes) touch color-scheme?
pub fn touches_color_scheme(prefix: &str, changes: &[String]) -> bool {
    touches("color-scheme", prefix, changes)
}

/// The same of any key of the interface, or of any with its whole path.
fn touches(key: &str, prefix: &str, changes: &[String]) -> bool {
    let key = if key.starts_with('/') { key.to_owned() } else { format!("{FOLDER}{key}") };
    if changes.is_empty() {
        return prefix == key || key.starts_with(prefix) && prefix.ends_with('/');
    }
    changes.iter().any(|c| {
        let full = format!("{prefix}{c}");
        full == key || (full.ends_with('/') && key.starts_with(&full))
    })
}

/// `gsettings get` output (`'prefer-dark'`) → dark | light | default.
pub fn parse_scheme(out: &str) -> &'static str {
    match out.trim().trim_matches('\'') {
        "prefer-dark" => "dark",
        "prefer-light" => "light",
        _ => "default",
    }
}

/// The desktop's style now.
pub fn read() -> Option<&'static str> {
    let out = crate::services::util::command("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_scheme(&String::from_utf8_lossy(&out.stdout)))
}

pub fn start() {
    if crate::session::full() {
        return super::gnome::subscribe("tema", |v| {
            crate::bus::publish(
                "color_scheme",
                &json!({
                    "scheme": if v["oscuro"] == true { "dark" } else { "light" },
                    "accent": v["acento"],
                    "seq": SEQ.fetch_add(1, Ordering::Relaxed) + 1,
                }),
            );
        });
    }
    watch();
}

/// The same without the bar's own line to GNOME, which a window that is its
/// own process (the editors) does not have.
pub fn watch() {
    std::thread::Builder::new()
        .name("appearance".into())
        .spawn(|| {
            on_change(&["color-scheme"], || {
                if let Some(scheme) = read() {
                    crate::bus::publish(
                        "color_scheme",
                        &json!({"scheme": scheme, "seq": SEQ.fetch_add(1, Ordering::Relaxed) + 1}),
                    );
                }
            });
        })
        .ok();
}

/// Call `f` every time one of `keys` of the interface is written, from here
/// on. It takes this thread, and returns only without a bus to listen to.
pub fn on_change(keys: &[&str], f: impl Fn()) {
    let Ok(conn) = Connection::session() else {
        return;
    };
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface("ca.desrt.dconf.Writer")
        .and_then(|b| b.member("Notify"))
        .map(|b| b.build());
    let Ok(rule) = rule else { return };
    let Ok(iter) = MessageIterator::for_match_rule(rule, &conn, None) else {
        return;
    };
    for msg in iter.flatten() {
        let Ok((prefix, changes, _tag)) =
            msg.body().deserialize::<(String, Vec<String>, String)>()
        else {
            continue;
        };
        if keys.iter().any(|k| touches(k, &prefix, &changes)) {
            f();
        }
    }
}

/// Set color-scheme directly (when no on-theme hook does it). GSettings
/// lives in the user's dconf whatever XDG dirs a test sets, and the real bar
/// follows every write there: a test (harness bar or `tests/theme_runtime`,
/// NOSBAR_HEADLESS_TEST=1) only logs it.
pub fn set_color_scheme(dark: bool) {
    if crate::session::is_gnome() || super::gnome::serves("tema.poner") {
        // With GNOME's crossfade; nothing happens if it already is.
        return super::gnome::send("tema.poner", json!({"oscuro": dark}));
    }
    let value = if dark { "prefer-dark" } else { "prefer-light" };
    if !super::guard::side_effects_allowed(&format!("gsettings set color-scheme {value}")) {
        return;
    }
    let _ = super::util::spawn(
        "gsettings",
        &["set", "org.gnome.desktop.interface", "color-scheme", value],
    );
}

/// GNOME's accent color, for its apps (`accent-color`'s names).
pub fn set_accent(name: &str) {
    if super::gnome::serves("tema.poner") {
        super::gnome::send("tema.poner", json!({"acento": name}));
    }
}

/// The desktop's theme now, when the other end has said (before the UI
/// starts). Not with nobody having chosen one: the bar's own goes then.
pub fn gnome_dark() -> Option<bool> {
    if crate::session::is_hyprland() {
        super::hypr::sesion::looked();
    }
    super::gnome::last("tema")?["oscuro"].as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_matching_and_values() {
        let key = format!("{FOLDER}color-scheme");
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(touches_color_scheme(&key, &s(&[""])));
        assert!(touches_color_scheme(&key, &[]));
        assert!(touches_color_scheme("/org/gnome/desktop/interface/", &s(&["color-scheme", "gtk-theme"])));
        assert!(touches_color_scheme("/org/gnome/desktop/", &s(&["interface/"])));
        assert!(touches_color_scheme("/", &[]));
        assert!(!touches_color_scheme("/org/gnome/desktop/interface/", &s(&["gtk-theme"])));
        assert!(!touches_color_scheme("/org/gnome/desktop/wm/", &s(&["preferences/"])));
        assert_eq!(parse_scheme("'prefer-dark'\n"), "dark");
        assert_eq!(parse_scheme("'prefer-light'"), "light");
        assert_eq!(parse_scheme("'default'"), "default");
    }
}
