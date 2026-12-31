//! Settings the service threads need (Ajustes → Otros and Wallpaper).
//!
//! `crate::settings` lives on the UI thread; the services that read these
//! values (screenshot, weather, media, wallpaper) run on their own threads.
//! The UI pushes a fresh copy with `update` whenever the settings change and
//! this module wakes only the services whose values changed. Until the UI
//! does, the first `get` reads the settings file itself, so the standalone
//! `nosbar screenshot` client and services started before the UI see
//! the user's values too.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::settings::Settings;

/// Default file name format of the captures (the old script's).
pub const SHOT_NAME: &str = "Screenshot_%Y-%m-%d_%H-%M-%S";
/// Default player preference: none, whatever plays.
pub const PLAYER: &str = "";
pub const WALL_INTERVAL: i64 = 30;

/// The transition between two wallpapers (`wallpaper.transition*`).
#[derive(Clone, Debug, PartialEq)]
pub struct Entrance {
    pub kind: String,
    pub ms: i64,
    pub side: String,
    pub from: String,
}

impl Entrance {
    /// With less motion the new one is just there, after a short fade.
    fn calmed(self, reduced: bool) -> Self {
        if !reduced || self.kind == "none" { self } else { Self { kind: "fade".into(), ms: self.ms.min(200), ..self } }
    }
}

/// How a project is recorded (`recorder::take`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Recorder {
    /// Empty: Videos/Nosbar.
    pub folder: String,
    pub countdown: u8,
    /// Empty: the default one.
    pub mic: String,
    /// What a new recording starts with: its volume and without its noise.
    pub mic_gain: f32,
    pub mic_clean: bool,
    /// The source is turned down while it records if it is cut
    /// (`take/level.rs`).
    pub auto_level: bool,
    pub camera: bool,
    /// By its name; empty: the first one.
    pub camera_device: String,
    /// What it is asked for: `1280x720`, and pictures a second.
    pub camera_size: String,
    pub camera_fps: i64,
    /// One sees oneself in a window.
    pub preview: bool,
    /// A new recording has the halo around its camera.
    pub halo: bool,
    /// What it does with a zoom: "shrink", "grow" or nothing.
    pub camera_zoom: String,
    pub hide: bool,
    /// How close the zooms that were asked for meanwhile get.
    pub zoom: f32,
    /// How much the picture is blurred while one moves it.
    pub zoom_blur: f32,
    /// How they move (`recorder::render::Motion`).
    pub motion: String,
    /// What a new recording is for (`recorder::formats::PRESETS`).
    pub format: String,
    /// A new recording looks like the last one that was edited, or always as
    /// the one with this name (`recorder::looks`).
    pub look_keep: bool,
    pub look: String,
    /// Which keys go in a recording (`take::keys::Mode`).
    pub keys: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// Watermark name (empty = `edit::default_name`).
    pub watermark: String,
    /// The capture gets the watermark pill (Super+S, and where the editor starts).
    pub watermark_on: bool,
    /// Capture folder (empty = ~/Pictures/Screenshots).
    pub shot_folder: String,
    /// strftime for capture file names, without `.png`.
    pub shot_name: String,
    /// Weather city (empty = the one of the time zone).
    pub city: String,
    /// MPRIS short name to prefer (empty = whatever plays).
    pub player: String,
    /// Wallpaper folder (empty = ~/.config/wallpapers).
    pub wall_folder: String,
    pub wall_rotate: bool,
    /// Minutes between wallpapers while rotating.
    pub wall_interval: i64,
    /// Accent color taken from the wallpaper.
    pub wall_accent: bool,
    /// How a new one comes in, as GNOME's extension takes it (`fondo.entrada`).
    pub wall_entrance: Entrance,
    /// The line of the bar comes and goes with the wallpaper (services/backdrop.rs).
    pub outline: bool,
    /// Minutes of the pomodoro and the countdown.
    pub timer: super::timer::Lengths,
    /// The interface is in English (`i18n::english`, off the UI thread).
    pub english: bool,
    /// The mouse pointer goes in the captures (GNOME).
    pub shot_cursor: bool,
    pub recorder: Recorder,
    /// Hours between two looks for updates; 0 is only when asked, and where
    /// no bar shows them.
    pub updates_every: i64,
    /// The terminal to open programs in (empty = `terminal::name`'s).
    pub terminal: String,
    /// The sessions of Claude Code show in the bar.
    pub claude: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            watermark: String::new(),
            watermark_on: false,
            shot_folder: String::new(),
            shot_name: SHOT_NAME.into(),
            city: String::new(),
            player: PLAYER.into(),
            wall_folder: String::new(),
            wall_rotate: false,
            wall_interval: WALL_INTERVAL,
            wall_accent: false,
            wall_entrance: Entrance { kind: "fade".into(), ms: 900, side: "right".into(), from: "pointer".into() },
            outline: false,
            timer: super::timer::Lengths { focus: 25, pause: 5, timer: 10 },
            english: true,
            shot_cursor: false,
            recorder: Recorder { countdown: 3, mic_gain: 1.0, mic_clean: true, auto_level: true, halo: true, camera_zoom: "shrink".into(), camera_size: "1280x720".into(), camera_fps: 30, preview: true, zoom: 1.8, zoom_blur: 0.4, motion: super::recorder::render::NEW_MOTION.into(), format: super::recorder::formats::ORIGINAL.into(), look_keep: true, keys: "off".into(), ..Recorder::default() },
            updates_every: 0,
            terminal: String::new(),
            claude: true,
        }
    }
}

impl Prefs {
    pub fn from_settings(s: &Settings) -> Self {
        let text = |k: &str| s.get(k).as_str().unwrap_or("").trim().to_owned();
        let flag = |k: &str| s.get(k).as_bool().unwrap_or(false);
        let d = Self::default();
        Self {
            watermark: text("other.screenshot_watermark"),
            watermark_on: flag("other.screenshot_watermark_on"),
            shot_folder: text("other.screenshot_folder"),
            shot_name: Some(text("other.screenshot_name"))
                .filter(|f| !f.is_empty())
                .unwrap_or(d.shot_name),
            city: text("other.weather_city"),
            player: text("other.player"),
            wall_folder: text("wallpaper.folder"),
            wall_rotate: flag("wallpaper.rotate"),
            wall_interval: s
                .get("wallpaper.interval")
                .as_int()
                .unwrap_or(WALL_INTERVAL)
                .clamp(1, 24 * 60),
            wall_accent: flag("wallpaper.accent") || text("notch.accent") == "wallpaper",
            wall_entrance: Entrance {
                kind: text("wallpaper.transition"),
                ms: s.get("wallpaper.transition_ms").as_int().unwrap_or(d.wall_entrance.ms),
                side: text("wallpaper.transition_side"),
                from: text("wallpaper.transition_from"),
            }
            .calmed(s.effects(false).reduced),
            outline: text("notch.outline") == "auto",
            timer: super::timer::Lengths {
                focus: s.get("notch.focus_min").as_int().unwrap_or(d.timer.focus),
                pause: s.get("notch.break_min").as_int().unwrap_or(d.timer.pause),
                timer: s.get("notch.timer_min").as_int().unwrap_or(d.timer.timer),
            },
            english: s.english(),
            shot_cursor: flag("other.capture_cursor"),
            recorder: Recorder {
                folder: text("recorder.folder"),
                countdown: s.get("recorder.countdown").as_int().unwrap_or(0).clamp(0, 10) as u8,
                mic: text("recorder.mic_device"),
                mic_gain: s.get("recorder.mic.gain").as_float().map_or(1.0, |v| v as f32),
                mic_clean: flag("recorder.mic.denoise"),
                auto_level: flag("recorder.mic.auto_level"),
                camera: flag("recorder.camera"),
                camera_device: text("recorder.camera_device"),
                camera_size: text("recorder.camera.size"),
                camera_fps: s.get("recorder.camera.fps").as_int().unwrap_or(d.recorder.camera_fps),
                preview: flag("recorder.camera.preview"),
                halo: flag("recorder.camera.halo"),
                camera_zoom: text("recorder.camera.zoom"),
                hide: flag("recorder.hide_controls"),
                zoom: s.get("recorder.zoom.scale").as_float().map_or(d.recorder.zoom, |v| v as f32),
                zoom_blur: s.get("recorder.zoom.blur").as_float().map_or(d.recorder.zoom_blur, |v| v as f32),
                motion: text("recorder.zoom.motion"),
                format: text("recorder.export.preset"),
                look_keep: flag("recorder.look.keep"),
                look: text("recorder.look.default"),
                keys: text("recorder.keys"),
            },
            updates_every: Some(s).filter(|s| s.updates_piece()).and_then(|_| text("notch.updates").parse().ok()).unwrap_or(0),
            terminal: text("other.terminal"),
            claude: flag("notch.claude"),
        }
    }
}

fn store() -> &'static Mutex<Prefs> {
    static P: OnceLock<Mutex<Prefs>> = OnceLock::new();
    P.get_or_init(|| {
        #[cfg(test)]
        let p = Prefs::default();
        #[cfg(not(test))]
        let p = Prefs::from_settings(&crate::settings::load());
        Mutex::new(p)
    })
}

pub fn get() -> Prefs {
    store().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What `i18n` asks for every text of a service.
pub fn english() -> bool {
    store().lock().unwrap_or_else(|e| e.into_inner()).english
}

/// New values from the UI thread. Never blocks on a service: each one is
/// only signalled.
pub fn update(new: Prefs) {
    let old = {
        let mut cur = store().lock().unwrap_or_else(|e| e.into_inner());
        if *cur == new {
            return;
        }
        std::mem::replace(&mut *cur, new.clone())
    };
    if old.english != new.english {
        super::language_changed();
    }
    if old.city != new.city || old.english != new.english {
        super::weather::reconfigure();
    }
    if old.player != new.player {
        super::media::reconfigure();
    }
    if old.wall_folder != new.wall_folder
        || old.wall_rotate != new.wall_rotate
        || old.wall_interval != new.wall_interval
        || old.wall_accent != new.wall_accent
        || old.wall_entrance != new.wall_entrance
        || old.outline != new.outline
    {
        super::wallpaper::reconfigure();
    }
    if old.claude != new.claude {
        super::claude::reconfigure();
    }
    if old.timer != new.timer {
        super::timer::reconfigure();
    }
    if old.updates_every != new.updates_every {
        super::updates::reconfigure();
    }
}

/// A folder typed in Ajustes: `~` and relative paths are under $HOME.
/// None for an empty value (= the default folder).
pub fn folder(value: &str) -> Option<PathBuf> {
    expand(value, &super::util::home())
}

fn expand(value: &str, home: &Path) -> Option<PathBuf> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let p = if v == "~" {
        home.to_path_buf()
    } else if let Some(rest) = v.strip_prefix("~/") {
        home.join(rest)
    } else if v.starts_with('/') {
        PathBuf::from(v)
    } else {
        home.join(v)
    };
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_expand_under_home() {
        let home = Path::new("/home/me");
        assert_eq!(expand("", home), None);
        assert_eq!(expand("  ", home), None);
        assert_eq!(expand("~", home), Some(PathBuf::from("/home/me")));
        assert_eq!(expand("~/Shots", home), Some(PathBuf::from("/home/me/Shots")));
        assert_eq!(expand("Pictures/x", home), Some(PathBuf::from("/home/me/Pictures/x")));
        assert_eq!(expand("/srv/w ", home), Some(PathBuf::from("/srv/w")));
    }

    #[test]
    fn defaults_match_the_settings_defaults() {
        assert_eq!(Prefs::from_settings(&Settings::builtin()), Prefs::default());
    }

    #[test]
    fn values_come_from_settings() {
        let mut s = Settings::builtin();
        s.set_cli("other.weather_city", " Lisboa ").unwrap();
        s.set_cli("other.player", "mpv").unwrap();
        s.set_cli("other.terminal", "kitty").unwrap();
        s.set_cli("wallpaper.rotate", "on").unwrap();
        s.set_cli("wallpaper.interval", "5").unwrap();
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("notch.updates", "6").unwrap();
        let p = Prefs::from_settings(&s);
        assert_eq!(p.city, "Lisboa");
        assert_eq!(p.player, "mpv");
        assert_eq!(p.terminal, "kitty");
        assert!(p.wall_rotate);
        assert_eq!(p.wall_interval, 5);
        assert_eq!(p.shot_name, SHOT_NAME);
        // Nobody asks for what no bar shows.
        assert_eq!(p.updates_every, 6);
        for (key, value) in [("notch.updates", "off"), ("notch.hidden", "updates"), ("notch.enabled", "off")] {
            let mut s = s.clone();
            s.set_cli(key, value).unwrap();
            assert_eq!(Prefs::from_settings(&s).updates_every, 0, "{key}");
        }
    }
}
