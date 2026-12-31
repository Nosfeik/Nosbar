//! The shortcuts of i3 and Hyprland, which are commands: which of GNOME's
//! does the same (`data::KNOWN` knows it by its id), and a name for the rest.

use crate::services::input_gnome::pretty;

/// i3 writes the names of X11 ("comma", "XF86AudioPlay") and Ajustes some
/// of its own.
pub fn key(name: &str) -> String {
    match name {
        "Impr Pant" => "Print".into(),
        "Prior" => "Page Up".into(),
        "Next" => "Page Down".into(),
        _ => pretty(name),
    }
}

pub fn id(command: &str) -> Option<String> {
    let all: Vec<&str> = command.split_whitespace().collect();
    // "exec nosbar …", or by its path.
    let bar = all.iter().position(|w| matches!(w.rsplit('/').next(), Some("nosbar" | "aylur-shell")));
    if let Some(at) = bar {
        return ours(&all[at + 1..]);
    }
    let words: Vec<String> = all.iter().map(|w| w.trim_end_matches([',', ';']).to_lowercase()).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let side = |w: &str| match w {
        "left" | "l" => Some("izquierda"),
        "right" | "r" => Some("derecha"),
        "up" | "u" => Some("arriba"),
        "down" | "d" => Some("abajo"),
        _ => None,
    };
    let number = |w: &str| w.parse::<u8>().ok().filter(|n| (1..=12).contains(n));
    let to = |what: &str, w: &str| match w {
        "prev" | "prev_on_output" | "e-1" | "m-1" | "r-1" | "-1" => Some(format!("wm/{what}-to-workspace-left")),
        "next" | "next_on_output" | "e+1" | "m+1" | "r+1" | "+1" => Some(format!("wm/{what}-to-workspace-right")),
        w => number(w).map(|n| format!("wm/{what}-to-workspace-{n}")),
    };
    match words.as_slice() {
        ["workspace", "number", w, ..] | ["workspace", w] => to("switch", w),
        ["move", "container", "to", "workspace", "number", w, ..] | ["move", "container", "to", "workspace", w, ..] => to("move", w),
        ["movetoworkspace" | "movetoworkspacesilent", w] => to("move", w),
        ["kill" | "killactive", ..] => Some("wm/close".into()),
        ["fullscreen", "1"] => Some("wm/toggle-maximized".into()),
        ["fullscreen", ..] => Some("wm/toggle-fullscreen".into()),
        ["focus" | "movefocus", w] => side(w).map(|s| format!("nuestros/mosaico-foco-{s}")),
        ["move" | "movewindow" | "swapwindow", w, ..] => side(w).map(|s| format!("nuestros/mosaico-mover-{s}")),
        ["floating", "toggle"] | ["togglefloating", ..] => Some("nuestros/mosaico-soltar".into()),
        ["exit", ..] => Some("medios/logout".into()),
        _ => None,
    }
}

/// `nosbar …`
fn ours(words: &[&str]) -> Option<String> {
    Some(match words {
        ["toggle" | "open", "app_launcher"] | ["notch", "launcher"] => "nuestros/lanzador",
        ["toggle" | "open", "clipboard"] | ["notch", "clipboard"] => "nuestros/portapapeles",
        ["toggle" | "open", "quicksettings"] | ["notch", "dash" | "widgets"] => "nuestros/tablero",
        ["toggle" | "open", "settings"] | ["settings", "toggle"] => "nuestros/ajustes",
        ["toggle" | "open", "wallpapers"] | ["notch", "wallpapers"] => "nuestros/fondos",
        ["toggle" | "open", "powermenu"] | ["notch", "power"] => "nuestros/apagado",
        ["notch", "emoji"] => "nuestros/emoji",
        ["notch", "notes"] => "nuestros/notas",
        ["notch", "tools"] => "nuestros/herramientas",
        ["notch", "keys"] => "nuestros/teclas",
        ["keyboard", "next"] => "wm/switch-input-source",
        ["lock"] => "medios/screensaver",
        ["screenshot", "bar", "video"] => "shell/show-screen-recording-ui",
        ["screenshot", "region"] => "shell/show-screenshot-ui",
        ["screenshot", "window"] => "shell/screenshot-window",
        ["screenshot", "full"] => "shell/screenshot",
        ["screenshot", ..] => "nuestros/captura",
        ["volume", "up"] => "medios/volume-up",
        ["volume", "down"] => "medios/volume-down",
        ["volume", "mute-toggle"] => "medios/volume-mute",
        ["volume", "mic-toggle"] => "medios/mic-mute",
        ["brightness", "up"] => "shell/screen-brightness-up",
        ["brightness", "down"] => "shell/screen-brightness-down",
        ["player", _, "play-pause"] => "medios/play",
        ["player", _, "prev"] => "medios/previous",
        ["player", _, "next"] => "medios/next",
        ["workspace", w] => return id(&format!("workspace {w}")),
        _ => return None,
    }
    .into())
}

/// A command short enough for a row: without its path nor its options.
pub fn name(command: &str) -> String {
    let words = command.split_whitespace().skip_while(|w| matches!(*w, "exec" | "--no-startup-id"));
    let words: Vec<&str> = words.take_while(|w| !w.starts_with('-') && !matches!(*w, ";" | "&&" | "||")).collect();
    let mut out: Vec<String> = words.iter().map(|w| w.rsplit('/').next().unwrap_or(w).trim_end_matches(';').to_owned()).collect();
    if let Some(first) = out.first_mut() {
        let mut c = first.chars();
        *first = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_the_shortcuts_of_gnome_that_do_the_same() {
        let id = |c| super::id(c).unwrap_or_default();
        assert_eq!(id("workspace number 3"), "wm/switch-to-workspace-3");
        assert_eq!(id("aylur-shell workspace 10"), "wm/switch-to-workspace-10");
        assert_eq!(id("move container to workspace number 4, workspace number 4"), "wm/move-to-workspace-4");
        assert_eq!(id("movetoworkspace 2"), "wm/move-to-workspace-2");
        assert_eq!(id("workspace next_on_output"), "wm/switch-to-workspace-right");
        assert_eq!(id("movefocus l"), "nuestros/mosaico-foco-izquierda");
        assert_eq!(id("/home/me/.local/bin/nosbar screenshot region"), "shell/show-screenshot-ui");
        assert_eq!(id("volume 50"), "");
        assert_eq!((name("exec --no-startup-id /usr/bin/kitty --single-instance"), key("comma"), key("Prior")), ("Kitty".into(), ",".into(), "Page Up".into()));
    }
}
