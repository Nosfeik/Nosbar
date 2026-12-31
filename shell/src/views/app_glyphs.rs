//! One glyph for each app, by what its windows call themselves: a Nerd Font
//! one and, where that font isn't installed, Phosphor's. The workspaces of
//! every bar show them (Ajustes → Workspaces).

use super::Msg;
use crate::ui::{self, Align, Element, Font};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    nerd: &'static str,
    line: &'static str,
}

/// An app none of these is: a window.
const GENERIC: Glyph = Glyph { nerd: "\u{f0614}", line: "\u{e5da}" };

/// Each is looked for in the class, then in the instance (lowercase; on GNOME
/// the class is the desktop id). `=name` is all of it, `~name` one of its
/// words, anything else a part of it. The first that matches wins, so the
/// browsers go last: a web app says the browser it runs in too.
const APPS: &[(&[&str], &str, &str)] = &[
    // Documents.
    (&["libreoffice-writer", "wordcraft"], "\u{f37c}", "\u{eb1e}"),
    (&["libreoffice-calc", "gridcraft", "gnumeric"], "\u{f378}", "\u{eb22}"),
    (&["libreoffice-impress", "deckcraft"], "\u{f37a}", "\u{eb20}"),
    (&["libreoffice", "soffice"], "\u{f376}", "\u{e23a}"),
    (&["onlyoffice", "wps-office", "abiword", "calligra"], "\u{f0219}", "\u{e23a}"),
    (&["evince", "~papers", "okular", "zathura", "~sioyek", "xpdf", "pdf"], "\u{f0226}", "\u{e702}"),
    // Assistants.
    (&["claude"], "\u{ec82}", "\u{e6a2}"),
    (&["chatgpt", "openai", "~codex"], "\u{ec81}", "\u{e6a2}"),
    (&["ollama", "lm-studio", "lmstudio", "~alpaca", "~jan"], "\u{f06a9}", "\u{e762}"),
    // Messages.
    (&["discord", "vesktop", "webcord", "rustcord", "legcord", "armcord", "~dissent"], "\u{f066f}", "\u{e61a}"),
    (&["telegram", "ayugram", "64gram", "materialgram"], "\u{f2c6}", "\u{e5bc}"),
    (&["whatsapp", "zapfast", "zapzap", "elecwhat", "whatsie", "wasistlos", "altus", "karere"], "\u{f232}", "\u{e5d0}"),
    (&["slack"], "\u{f04b1}", "\u{e5a8}"),
    (&["teams"], "\u{f02bb}", "\u{eb66}"),
    (&["~signal"], "\u{f060a}", "\u{e168}"),
    (&["~element", "fractal", "nheko", "cinny", "neochat"], "\u{f0628}", "\u{e168}"),
    (&["mattermost", "zulip", "messenger", "~polari", "hexchat", "pidgin", "~caprine", "rocket.chat"], "\u{f0b79}", "\u{e17c}"),
    (&["~zoom", "jitsi", "skype", "webex", "meet.google"], "\u{f0567}", "\u{e4da}"),
    (&["thunderbird"], "\u{f370}", "\u{e214}"),
    (&["geary", "evolution", "mailspring", "mailcraft", "proton-mail", "protonmail", "gmail", "outlook", "kmail", "~mail"], "\u{f01ee}", "\u{e214}"),
    // Music and video.
    (&["spotif"], "\u{f04c7}", "\u{e66e}"),
    (&["youtube", "freetube", "rusttube", "minitube"], "\u{f05c3}", "\u{e4fc}"),
    (&["twitch", "chatterino"], "\u{f0543}", "\u{e5ce}"),
    (&["netflix"], "\u{f0746}", "\u{e792}"),
    (
        &[
            "~music", "rhythmbox", "amberol", "lollypop", "audacious", "strawberry", "clementine", "~cider", "~tidal", "deezer", "~elisa", "decibels",
            "fooyin", "audacity", "tenacity", "ardour", "reaper", "~lmms",
        ],
        "\u{f075a}",
        "\u{e340}",
    ),
    (&["obsproject", "=obs", "recordly", "simplescreenrecorder", "kooha", "nvbroadcast"], "\u{f0567}", "\u{e4da}"),
    (&["kdenlive"], "\u{f33c}", "\u{e792}"),
    (&["shotcut", "openshot", "resolve", "pitivi", "cutlass", "~flowblade", "handbrake"], "\u{f0fce}", "\u{e792}"),
    (&["vlc"], "\u{f057c}", "\u{e3d2}"),
    (&["mpv"], "\u{f36e}", "\u{e3d2}"),
    (&["celluloid", "totem", "showtime", "haruna", "smplayer", "clapper", "~video", "~videos", "stremio", "jellyfin", "~plex", "~kodi"], "\u{f040c}", "\u{e3d2}"),
    // Code.
    (&["android-studio", "android studio"], "\u{f0034}", "\u{e008}"),
    (&["~code", "code-oss", "codium", "vscode"], "\u{f0a1e}", "\u{e1bc}"),
    (&["neovide", "neovim", "nvim"], "\u{f36f}", "\u{e1bc}"),
    (&["~vim", "~gvim"], "\u{e62b}", "\u{e1bc}"),
    (&["emacs"], "\u{e632}", "\u{e1bc}"),
    (
        &[
            "jetbrains", "~idea", "intellij", "pycharm", "webstorm", "clion", "goland", "rider", "rustrover", "phpstorm", "~zed", "sublime", "~helix",
            "lapce", "eclipse", "~kate", "kdevelop", "gnome.builder", "~cursor", "windsurf", "antigravity", "netbeans", "~geany", "qtcreator", "stably-orca",
        ],
        "\u{f0169}",
        "\u{e1bc}",
    ),
    (&["postman", "insomnia", "~bruno", "hoppscotch", "httpie", "~yaak"], "\u{f109b}", "\u{e1bc}"),
    (&["dbeaver", "datagrip", "pgadmin", "sqlitebrowser", "beekeeper", "mongodb"], "\u{f01bc}", "\u{e1de}"),
    (&["docker", "podman"], "\u{f0868}", "\u{e1da}"),
    (&["github"], "\u{f02a4}", "\u{e576}"),
    (&["gitkraken", "~gitg", "sourcetree", "gittyup", "git-cola", "sublime_merge", "~smerge", "gitlab"], "\u{f02a2}", "\u{e278}"),
    // Security.
    (&["burp", "zaproxy", "~zap", "caido", "mitmproxy", "~ettercap"], "\u{f00e4}", "\u{e5f6}"),
    (&["wireshark"], "\u{e6ba}", "\u{e728}"),
    (&["ghidra", "~cutter", "~jadx", "~ida", "~ida64", "jd-gui", "radare", "hopper", "binaryninja", "imhex", "~bless"], "\u{f061a}", "\u{e610}"),
    (&["bloodhound", "maltego", "zenmap", "angryip"], "\u{f0437}", "\u{e1d6}"),
    (&["keepass", "bitwarden", "1password", "seahorse", "enpass", "proton-pass", "~secrets"], "\u{f0306}", "\u{e2d6}"),
    (&["wireguard", "openvpn", "protonvpn", "mullvad-vpn", "tailscale", "nordvpn", "~trayscale"], "\u{f0582}", "\u{e40c}"),
    // Other machines.
    (&["win11", "win10", "winapps", "~windows"], "\u{f05b3}", "\u{e692}"),
    (&["vmware", "virtualbox", "virt-manager", "virt-viewer", "remote-viewer", "qemu", "~boxes", "quickemu", "looking-glass"], "\u{f048b}", "\u{e562}"),
    (&["remmina", "anydesk", "rustdesk", "teamviewer", "gnome.connections", "parsec", "moonlight", "freerdp", "~vnc", "~vncviewer"], "\u{f08b9}", "\u{e32e}"),
    (&["scrcpy", "gsconnect", "kdeconnect", "localsend", "waydroid", "~genymotion"], "\u{f011c}", "\u{e1e0}"),
    // Terminals, and what goes in one.
    (&["~htop", "~nvtop", "~btop", "missioncenter", "systemmonitor", "system-monitor", "resources", "stacer"], "\u{f029a}", "\u{e628}"),
    (
        &[
            "kitty", "alacritty", "terminal", "konsole", "xterm", "rxvt", "wezterm", "=foot", "footclient", "terminator", "tilix", "ghostty", "=st",
            "st-256color", "ptyxis", "gnome.console", "~kgx", "blackbox", "~tabby", "~warp", "~rio", "terminology", "guake", "yakuake", "~tilda",
            "cool-retro-term",
        ],
        "\u{f018d}",
        "\u{eae8}",
    ),
    // Notes and plain text.
    (&["obsidian"], "\u{e6bb}", "\u{e1ec}"),
    (&["notion"], "\u{e848}", "\u{e9a0}"),
    (&["logseq", "joplin", "quietmd", "standardnotes", "simplenote", "~notes", "~notas", "zettlr", "typora", "marktext", "apostrophe", "~iotas", "~anki", "xournal", "rnote"], "\u{f082e}", "\u{e34e}"),
    (&["texteditor", "text-editor", "gedit", "mousepad", "leafpad", "featherpad", "~xed", "kwrite", "notepad"], "\u{f03eb}", "\u{e3b4}"),
    // Files.
    (&["file-roller", "fileroller", "~ark", "peazip", "xarchiver"], "\u{f003c}", "\u{e00c}"),
    (&["torrent", "transmission", "deluge", "jdownloader", "motrix", "~fdm"], "\u{f01da}", "\u{e20c}"),
    (&["baobab", "diskutility", "disk-utility", "gparted", "filelight"], "\u{f02ca}", "\u{e29e}"),
    (&["icloud", "dropbox", "nextcloud", "owncloud", "onedrive", "google-drive", "insync", "~drive"], "\u{f015f}", "\u{e1aa}"),
    (&["dolphin-emu"], "\u{f0297}", "\u{e26e}"),
    (&["nautilus", "thunar", "dolphin", "pcmanfm", "~nemo", "~files", "~caja", "krusader", "doublecmd", "~yazi", "~ranger"], "\u{f024b}", "\u{e24a}"),
    // Pictures.
    (&["gimp"], "\u{f338}", "\u{e6f0}"),
    (&["krita"], "\u{f33d}", "\u{e6f0}"),
    (&["inkscape"], "\u{f33b}", "\u{e6f0}"),
    (&["blender"], "\u{f00ab}", "\u{e1da}"),
    (&["figma"], "\u{ef47}", "\u{e22e}"),
    (&["freecad", "cadcraft", "openscad", "~cura", "prusaslicer", "orcaslicer"], "\u{f01a7}", "\u{e1da}"),
    (&["penpot", "drawio", "excalidraw", "darktable", "rawtherapee", "~pinta", "photoshop", "affinity", "artcraft", "texturecraft", "gradia", "colorpicker", "~drawing"], "\u{f03d8}", "\u{e6c8}"),
    (&["instagram"], "\u{f02fe}", "\u{e2d0}"),
    (&["loupe", "~eog", "~feh", "~imv", "gwenview", "nomacs", "~qimgv", "shotwell", "digikam", "~photos"], "\u{f02e9}", "\u{e2ca}"),
    (&["snapshot", "~cheese", "qv4l2", "guvcview"], "\u{f0100}", "\u{e10e}"),
    // Games.
    (&["steam_app"], "\u{f0297}", "\u{e26e}"),
    (&["steam"], "\u{f04d3}", "\u{ead4}"),
    (&["lutris", "heroic", "bottles", "prismlauncher", "minecraft", "retroarch", "gamescope", "vodka-launcher", "ryujinx", "pcsx2", "~game", "~games", "ultima-oleada"], "\u{f0297}", "\u{e26e}"),
    // The desktop's own.
    (&["gnome.calculator", "~calculator", "~kcalc", "qalculate", "galculator"], "\u{f00ec}", "\u{e538}"),
    (&["~calendar", "korganizer"], "\u{f00ed}", "\u{e10a}"),
    (&["~clocks", "~kclock"], "\u{f0954}", "\u{e19a}"),
    (&["~weather"], "\u{f0595}", "\u{e540}"),
    (&["~maps", "~marble"], "\u{f034d}", "\u{e31a}"),
    (&["pavucontrol", "easyeffects", "pwvucontrol", "helvum", "qpwgraph"], "\u{f0ea2}", "\u{ebbc}"),
    (&["gnome.software", "pamac", "~discover", "~bauh", "octopi", "~bazaar", "~warehouse"], "\u{f03d6}", "\u{e390}"),
    (&["~settings", "~ajustes", "systemsettings", "control-center", "tweaks", "blueman", "nm-connection-editor", "nwg-look", "qt5ct", "qt6ct", "rog-control", "~kcm"], "\u{f0493}", "\u{e270}"),
    // The web.
    (&["firefox", "librewolf", "waterfox", "floorp"], "\u{f0239}", "\u{e288}"),
    (&["microsoft-edge", "~edge"], "\u{f01e9}", "\u{e288}"),
    (&["chromium", "chrome", "brave"], "\u{f02af}", "\u{e976}"),
    (&["~opera"], "\u{f03ce}", "\u{e288}"),
    (&["~zen", "browser", "epiphany", "vivaldi", "qutebrowser", "ladybird", "falkon", "konqueror", "ardia", "~web"], "\u{f059f}", "\u{e288}"),
];

fn matches(name: &str, pat: &str) -> bool {
    match pat.split_at(1) {
        ("=", whole) => name == whole,
        ("~", word) => name.split(|c: char| !c.is_alphanumeric()).any(|w| w == word),
        _ => name.contains(pat),
    }
}

/// None: no glyph is its own.
pub fn known(class: &str, instance: &str) -> Option<Glyph> {
    [class, instance].iter().filter(|n| !n.is_empty()).map(|n| n.to_lowercase()).find_map(|name| {
        let (_, nerd, line) = APPS.iter().find(|(pats, ..)| pats.iter().any(|p| matches(&name, p)))?;
        Some(Glyph { nerd, line })
    })
}

/// Its own, or the one of any window.
pub fn of(class: &str, instance: &str) -> Glyph {
    known(class, instance).unwrap_or(GENERIC)
}

impl Glyph {
    pub fn nerd(self) -> &'static str {
        self.nerd
    }

    /// `size`: of the font; what is drawn is 0.83 of it.
    pub fn draw(self, size: f32) -> Element<Msg> {
        self.drawn(size, ui::has_nerd())
    }

    fn drawn(self, size: f32, nerd: bool) -> Element<Msg> {
        // Codicons fill their box, the others leave some air in it.
        let size = if matches!(self.nerd, "\u{ec81}" | "\u{ec82}") && nerd { size * 0.88 } else { size };
        let (code, font) = if nerd { (self.nerd, Font::Nerd) } else { (self.line, Font::Phosphor) };
        ui::text(code).halign(Align::Center).valign(Align::Center).with(|s| {
            s.font = Some(font);
            s.font_size = Some(size);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nerd(class: &str, instance: &str) -> Option<&'static str> {
        known(class, instance).map(Glyph::nerd)
    }

    #[test]
    fn each_app_has_the_glyph_of_what_it_is() {
        for (apps, glyph) in [
            (&["kitty", "com.mitchellh.ghostty", "org.gnome.Ptyxis", "org.gnome.Console", "Gnome-terminal", "st-256color"][..], "\u{f018d}"),
            (&["firefox", "librewolf"], "\u{f0239}"),
            (&["Google-chrome", "Brave-browser", "chromium"], "\u{f02af}"),
            (&["zen", "app.zen_browser.zen", "zen-browser", "org.gnome.Epiphany", "org.ladybird.Ladybird"], "\u{f059f}"),
            (&["Code", "code", "com.microsoft.VSCode", "codium", "code-oss"], "\u{f0a1e}"),
            (&["jetbrains-idea", "dev.zed.Zed", "cursor", "stably-orca"], "\u{f0169}"),
            (&["org.neovim.nvim", "neovide"], "\u{f36f}"),
            (&["spotify", "spotify-launcher", "spotifast"], "\u{f04c7}"),
            (&["discord", "vesktop", "rustcord"], "\u{f066f}"),
            (&["TelegramDesktop", "org.telegram.desktop"], "\u{f2c6}"),
            (&["elecwhat", "zapfast", "brave-web.whatsapp.com__-Default"], "\u{f232}"),
            (&["org.gnome.Nautilus", "org.kde.dolphin", "thunar"], "\u{f024b}"),
            (&["burpsuite", "install4j_17svlm2-BurpSuite", "burp-browser", "burp-StartBurp"], "\u{f00e4}"),
            (&["obsidian"], "\u{e6bb}"),
            (&["steam"], "\u{f04d3}"),
            (&["steam_app_730", "org.prismlauncher.PrismLauncher", "net.lutris.Lutris"], "\u{f0297}"),
            (&["com.obsproject.Studio", "obs"], "\u{f0567}"),
            (&["org.gnome.Geary", "io.github.billsecond.mailcraft"], "\u{f01ee}"),
            (&["org.gnome.Settings", "org.gnome.tweaks", "systemsettings"], "\u{f0493}"),
            (&["Vmware", "VirtualBox Manager", "virt-manager", "org.gnome.Boxes"], "\u{f048b}"),
            (&["win11"], "\u{f05b3}"),
            (&["libreoffice-calc"], "\u{f378}"),
            (&["Soffice"], "\u{f376}"),
            (&["org.gnome.Papers", "org.gnome.Evince", "org.pwmt.zathura"], "\u{f0226}"),
            (&["org.gnome.Loupe", "feh"], "\u{f02e9}"),
            (&["Gimp-2.10"], "\u{f338}"),
            (&["vlc"], "\u{f057c}"),
            (&["mpv"], "\u{f36e}"),
            (&["org.gnome.Showtime"], "\u{f040c}"),
            (&["com.anthropic.Claude"], "\u{ec82}"),
            (&["chatgpt"], "\u{ec81}"),
            (&["io.missioncenter.MissionCenter", "org.gnome.SystemMonitor"], "\u{f029a}"),
            (&["android-studio"], "\u{f0034}"),
        ] {
            for app in apps {
                assert_eq!(nerd(app, ""), Some(glyph), "{app}");
            }
        }
    }

    #[test]
    fn a_name_inside_another_is_not_that_app() {
        for app in ["Unicode", "XEyes", "zenity", "Cast", "orca", "Barcode", "", "heron-app"] {
            assert_eq!(nerd(app, app), None, "{app}");
            assert_eq!(of(app, app), GENERIC);
        }
        // The instance is asked after the class.
        assert_eq!(nerd("Weird", "spotify"), Some("\u{f04c7}"));
    }

    /// Whole names in lowercase, or they would never match; and every glyph in
    /// the font it is drawn with.
    #[test]
    fn every_glyph_is_there() {
        for (pats, nerd, line) in APPS.iter().copied().chain([(&["generic"][..], GENERIC.nerd, GENERIC.line)]) {
            assert!(pats.iter().all(|p| p.len() > 1 && p.to_lowercase() == *p), "{pats:?}");
            assert_eq!((nerd.chars().count(), line.chars().count()), (1, 1), "{pats:?}");
            assert!(("\u{e000}".."\u{f000}").contains(&line), "{pats:?}: {line:?} is not Phosphor's");
            let glyph = Glyph { nerd, line };
            for (font, has) in [(Font::Nerd, ui::has_nerd()), (Font::Phosphor, true)] {
                let text = if font == Font::Nerd { nerd } else { line };
                assert!(!has || ui::has_glyph(font, text), "{pats:?}: no {text:?} in {font:?}");
            }
            let font = |nerd| glyph.drawn(18.0, nerd).style.font;
            assert_eq!((font(true), font(false)), (Some(Font::Nerd), Some(Font::Phosphor)));
        }
    }
}
