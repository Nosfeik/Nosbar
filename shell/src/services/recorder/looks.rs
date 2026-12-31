//! The look of a video: how it is seen, whatever it shows. A new recording
//! starts with the one of the last project that was edited, or with one that
//! was kept with a name and picked for that.
//!
//! The ones with a name are a file each in `looks/`, beside the settings; the
//! last one is `recorder-look.json` of the state folder. All that the four
//! look structs of the project have goes along, also what they get some day:
//! the only list there is, `Look::keep`, is of what stays with its video.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::project::{CameraLook, Captions, CursorLook, FrameLook, KeysLook, Own, Project};
use super::render::{layout, size};
use super::{formats, library};
use crate::services::{guard, prefs, usage, util};
use crate::settings::{self, tr};

const FOLDER: &str = "looks";
const LAST: &str = "recorder-look.json";
const EXT: &str = "json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Look {
    pub cursor: CursorLook,
    pub frame: FrameLook,
    pub camera: CameraLook,
    pub captions: Captions,
    pub keys: KeysLook,
    /// How the zooms move (`Project::motion`); one that has its own keeps it.
    /// A project from before there was a choice did not make one: empty.
    pub motion: String,
    /// Of the picture while one moves it (`Project::blur`). None: from before
    /// too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f32>,
    /// A shape that is none of the formats, px.
    pub size: [u32; 2],
    /// Width by height of the video it was taken from (0: nobody knows): the
    /// webcam goes as far from the edges of another one.
    pub shape: f32,
}

/// With a name of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub name: String,
    pub look: Look,
}

impl Look {
    /// What is of a video and not of its look comes from `of`. What is not
    /// here goes with the look: a new field too.
    fn keep(&mut self, of: &Look) {
        self.frame.crop = of.frame.crop;
        // If there is a webcam to be seen, and which.
        self.camera.show = of.camera.show;
        self.camera.file.clone_from(&of.camera.file);
        // What was said and what heard it, not its letters.
        self.captions.on = of.captions.on;
        self.captions.lines.clone_from(&of.captions.lines);
        self.captions.model.clone_from(&of.captions.model);
        self.captions.language.clone_from(&of.captions.language);
        self.captions.english = of.captions.english;
        // Which of its keys are not seen.
        self.keys.out.clone_from(&of.keys.out);
    }

    /// What `p` has of it, with what is its own.
    fn whole(p: &Project) -> Look {
        Look { cursor: p.cursor.clone(), frame: p.frame.clone(), camera: p.camera.clone(), captions: p.captions.clone(), keys: p.keys.clone(), motion: p.motion.clone(), blur: (p.blur > 0.0 || !p.motion.is_empty()).then_some(p.blur), ..Look::default() }
    }

    pub fn of(p: &Project) -> Look {
        let mut l = Look::whole(p);
        l.keep(&Look::default());
        let (w, h) = size(p);
        l.shape = w as f32 / h as f32;
        if let Some(own) = &mut l.frame.own {
            let none = Own::default();
            *own = Own { crop: none.crop, format: none.format, width: 0, height: 0, fps: 0.0, ..own.clone() };
        }
        if !l.frame.preset.is_empty() {
            l.frame.aspect = 0.0;
            // The one that suits it is not a choice: another video may have
            // no webcam to stack.
            if l.frame.layout == layout::usual(p) {
                l.frame.layout.clear();
            }
        }
        if p.export.width > 0 && p.export.height > 0 && formats::now(p).is_none() {
            l.size = [p.export.width, p.export.height];
        }
        l
    }

    /// `p` looks like this.
    pub fn give(&self, p: &mut Project) {
        let mut l = self.clone();
        // First the format: it has numbers of its own, and to the original
        // one the recording goes back as it was.
        let preset = if l.frame.preset.is_empty() { formats::ORIGINAL } else { &l.frame.preset };
        if formats::now(p).is_none_or(|now| now.name != preset) {
            formats::choose(p, preset);
        }
        l.keep(&Look::whole(p));
        // A picture that is not there any more.
        let f = &mut l.frame;
        if !f.file.is_empty() && !Path::new(&f.file).is_file() {
            f.file.clear();
            if f.background == "image" || f.background == "video" {
                f.background = FrameLook::default().background;
            }
        }
        if p.frame.preset.is_empty() {
            f.preset.clear();
            f.own = None;
        } else {
            let mine = p.frame.own.clone().unwrap_or_default();
            let theirs = f.own.take().unwrap_or_else(|| Own { pad: f.pad, radius: f.radius, shadow: f.shadow, ..Own::default() });
            f.own = Some(Own { crop: mine.crop, format: mine.format, width: mine.width, height: mine.height, fps: mine.fps, ..theirs });
            f.aspect = p.frame.aspect;
        }
        // One that never had captions says nothing about them.
        if self.captions != Captions::default() {
            p.captions = l.captions;
        }
        (p.cursor, p.frame, p.camera, p.keys) = (l.cursor, l.frame, l.camera, l.keys);
        p.blur = l.blur.unwrap_or(p.blur);
        if !l.motion.is_empty() {
            p.motion = l.motion;
        }
        if !p.frame.preset.is_empty() && !layout::offered(p).contains(&p.frame.layout.as_str()) {
            p.frame.layout = layout::usual(p).into();
        }
        if self.size[0] > 0 && self.size[1] > 0 {
            (p.export.width, p.export.height) = (self.size[0], self.size[1]);
        }
        if self.shape > 0.0 {
            let (w, h) = size(p);
            let now = w as f32 / h as f32;
            (p.camera.x, p.camera.y) = (along(p.camera.x, self.shape, now), along(p.camera.y, 1.0 / self.shape, 1.0 / now));
        }
    }

    /// `p` is like this already.
    pub fn is_of(&self, p: &Project) -> bool {
        let of = Look::of(p);
        let mut p = bare(p);
        self.give(&mut p);
        Look::of(&p) == of
    }

    /// `raw` over `base`, that has what it does not say.
    fn over(raw: &Value, base: &Look) -> Option<Look> {
        let mut all = serde_json::to_value(base).ok()?;
        lay(&mut all, raw.as_object().map(|_| raw)?);
        let mut l: Look = serde_json::from_value(all).ok()?;
        l.keep(&Look::default());
        Some(l)
    }
}

/// `p` without what a look does not see, which can be long.
pub fn bare(p: &Project) -> Project {
    Project {
        clips: p.clips.clone(),
        timeline: p.timeline.clone(),
        cursor: p.cursor.clone(),
        frame: p.frame.clone(),
        camera: p.camera.clone(),
        captions: Captions { lines: Vec::new(), ..p.captions.clone() },
        keys: KeysLook { out: Vec::new(), ..p.keys.clone() },
        export: p.export.clone(),
        blur: p.blur,
        motion: p.motion.clone(),
        ..Project::default()
    }
}

/// Where what is at `at` of a side goes in another frame: as far from the
/// nearest edge, in short sides. In the middle it stays there. A side is as
/// long as its frame is wider than high, `was` and `now`.
fn along(at: f32, was: f32, now: f32) -> f32 {
    let (was, now) = (was.max(1.0), now.max(1.0));
    if (was - now).abs() < 0.01 || (at - 0.5).abs() < 0.02 {
        return at;
    }
    let far = (at.min(1.0 - at) * was / now).clamp(0.0, 0.5);
    if at < 0.5 { far } else { 1.0 - far }
}

fn lay(under: &mut Value, over: &Value) {
    match (under, over) {
        (Value::Object(under), Value::Object(over)) => {
            for (k, v) in over {
                match under.get_mut(k) {
                    Some(u) => lay(u, v),
                    None => drop(under.insert(k.clone(), v.clone())),
                }
            }
        }
        (under, over) => *under = over.clone(),
    }
}

/// Where they are kept.
#[derive(Clone, Debug)]
pub struct Store {
    folder: PathBuf,
    last: PathBuf,
}

impl Store {
    /// The user's. Unit tests never look at it.
    pub fn own() -> Option<Store> {
        settings::live().then(|| Store { folder: settings::path().with_file_name(FOLDER), last: usage::state_dir().join(LAST) })
    }

    #[cfg(test)]
    pub fn at(dir: &Path) -> Store {
        Store { folder: dir.join(FOLDER), last: dir.join(LAST) }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.{EXT}"))
    }

    /// Their names, sorted.
    pub fn names(&self) -> Vec<String> {
        let found = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path());
        let json = found.filter(|p| p.extension().is_some_and(|e| e == EXT));
        let mut v: Vec<String> = json.filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned())).filter(|n| !n.starts_with('.')).collect();
        v.sort_by_key(|n| (n.to_lowercase(), n.clone()));
        v
    }

    pub fn list(&self) -> Vec<Named> {
        let one = |name: String| Some(Named { look: Look::over(&read(&self.file(&name))?, &Look::default())?, name });
        self.names().into_iter().filter_map(one).collect()
    }

    /// Keep it as `name`, in place of the one that had it. The name it has.
    pub fn save(&self, name: &str, look: &Look) -> Result<String, String> {
        let name = library::clean(name).ok_or("empty name")?;
        write(&self.file(&name), look)?;
        Ok(name)
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<String, String> {
        let to = library::clean(to).ok_or("empty name")?;
        let (old, new) = (self.file(from), self.file(&to));
        if to == from {
            return Ok(to);
        }
        if new.exists() {
            return Err(tr("Ya hay otro estilo con ese nombre", "Another look already has that name").into());
        }
        if guard::may_write(&new) {
            std::fs::rename(&old, &new).map_err(|e| format!("{}: {e}", old.display()))?;
        }
        Ok(to)
    }

    /// To the trash; where there is none, for good.
    pub fn delete(&self, name: &str) -> Result<(), String> {
        let file = self.file(name);
        if !guard::may_write(&file) {
            return Ok(());
        }
        let trash = || util::command("gio").arg("trash").arg(&file).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        // What a unit test makes is not for the user's.
        if !cfg!(test) && trash().is_ok_and(|s| s.success()) {
            return Ok(());
        }
        std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// `p` was just edited: the next recording starts like it. What it has no
    /// use for (it has no webcam, or no captions) is not a choice: that stays
    /// as it was.
    pub fn remember(&self, p: &Project) {
        let mut look = Look::of(p);
        let old = read(&self.last).and_then(|raw| Look::over(&raw, &Look::default()));
        if let Some(old) = old {
            if p.camera.file.is_empty() && !p.clips.iter().any(|c| c.camera) {
                look.camera = old.camera;
            }
            if !p.clips.iter().any(|c| c.cursor) {
                look.cursor = old.cursor;
            }
            if look.captions == Captions::default() {
                look.captions = old.captions;
            }
        }
        if let Err(e) = write(&self.last, &look) {
            eprintln!("nosbar: recorder: {e}");
        }
    }

    /// The look a new recording starts with: the one that was picked, or the
    /// last. `p` is as the settings alone make it, and what a look from before
    /// does not say is as they do. False: there is none, or it is not wanted.
    pub fn start(&self, p: &mut Project, set: &prefs::Recorder) -> bool {
        let picked = Some(&set.look).filter(|n| !n.is_empty()).and_then(|n| read(&self.file(n)));
        let raw = picked.or_else(|| if set.look_keep { read(&self.last) } else { None });
        match raw.and_then(|raw| Look::over(&raw, &Look::of(p))) {
            Some(l) => {
                l.give(p);
                true
            }
            None => false,
        }
    }
}

/// One that is damaged is said and is none.
fn read(file: &Path) -> Option<Value> {
    let text = std::fs::read(file).ok()?;
    let raw = serde_json::from_slice(&text).map_err(|e| eprintln!("nosbar: recorder: {}: {e}", file.display()));
    raw.ok()
}

fn write(file: &Path, look: &Look) -> Result<(), String> {
    if !guard::may_write(file) {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(look).map_err(|e| e.to_string())?;
    settings::write_if_changed(file, &text).map(drop)
}

/// `Store::start` with the user's.
pub fn start(p: &mut Project, set: &prefs::Recorder) -> bool {
    Store::own().is_some_and(|s| s.start(p, set))
}

/// The project of `dir`, that is not open, with another look.
pub fn give(dir: &Path, look: &Look) -> Result<(), String> {
    let mut p = library::read(dir)?;
    look.give(&mut p);
    library::write(dir, &p)
}

#[cfg(test)]
mod tests {
    use super::super::project::{Clip, Line, Piece, Sound, Zoom};
    use super::*;

    fn project(w: u32, h: u32, camera: bool) -> Project {
        let clip = Clip { id: 1, dir: "/a".into(), file: "screen.mkv".into(), width: w, height: h, fps: 60.0, len: 1000, camera, cursor: true, ..Default::default() };
        Project { clips: vec![clip], timeline: vec![Piece { clip: 1, to: 1000, ..Default::default() }], ..Default::default() }
    }

    /// Everything of its look is not the usual, and it has content too.
    fn dressed() -> Project {
        let mut p = project(2560, 1600, true);
        p.zooms = vec![Zoom { clip: 1, len: 500, scale: 2.0, ..Default::default() }];
        p.sounds = vec![Sound { file: "/a/m.mp3".into(), to: 900, volume: 1.0, ..Default::default() }];
        (p.cursor.style, p.cursor.size, p.cursor.click, p.cursor.click_color) = ("ring".into(), 2.5, "burst".into(), "#ff0000".into());
        (p.frame.background, p.frame.colors, p.frame.angle) = ("gradient".into(), vec!["#112233".into(), "#445566".into()], 40.0);
        (p.frame.pad, p.frame.radius, p.frame.shadow) = ([0.1; 4], 0.04, 0.9);
        p.frame.crop = [0.1, 0.1, 0.8, 0.8];
        (p.camera.shape, p.camera.size, p.camera.x, p.camera.y, p.camera.halo) = ("rounded".into(), 0.3, 0.11, 0.2, true);
        p.camera.file = "/a/me.mp4".into();
        p.captions = Captions {
            on: true,
            lines: vec![Line { clip: 1, at: 0, len: 900, text: "hola".into(), ..Default::default() }],
            font: "Inter".into(),
            size: 0.08,
            color: "#ffff00ff".into(),
            entrance: "pop".into(),
            model: "small".into(),
            language: "es".into(),
            spoken: "mark".into(),
            mark: "#00ff00ff".into(),
            ..Default::default()
        };
        p.export.quality = 0.3;
        p
    }

    fn scratch(name: &str) -> (PathBuf, Store) {
        let d = std::env::temp_dir().join(format!("nosbar-looks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        (d.clone(), Store::at(&d))
    }

    fn set(look: &str, keep: bool) -> prefs::Recorder {
        prefs::Recorder { look: look.into(), look_keep: keep, ..prefs::Prefs::default().recorder }
    }

    #[test]
    fn a_look_goes_and_the_content_stays() {
        let from = dressed();
        let look = Look::of(&from);
        let was = project(2560, 1600, true);
        let mut p = was.clone();
        p.captions.lines = vec![Line { text: "de aquí".into(), ..Default::default() }];
        assert!(!look.is_of(&p) && look.is_of(&from));
        look.give(&mut p);
        assert_eq!(p.cursor, from.cursor);
        assert_eq!(p.frame, FrameLook { crop: was.frame.crop, ..from.frame.clone() });
        assert_eq!(p.camera, CameraLook { file: String::new(), ..from.camera.clone() });
        assert_eq!((p.captions.lines[0].text.as_str(), p.captions.on, p.captions.model.as_str(), p.captions.language.as_str()), ("de aquí", false, "", ""));
        assert_eq!((p.captions.font.as_str(), p.captions.size, p.captions.entrance.as_str()), ("Inter", 0.08, "pop"));
        assert_eq!((&p.clips, &p.timeline, &p.zooms, &p.sounds, &p.export), (&was.clips, &was.timeline, &was.zooms, &was.sounds, &was.export));
        assert!(look.is_of(&p));
        // Twice is once.
        let once = p.clone();
        look.give(&mut p);
        assert_eq!(p, once);
        // On the one it came from nothing changes.
        let mut same = from.clone();
        look.give(&mut same);
        assert_eq!(same, from);
    }

    /// Whatever the structs have, now or some day, is carried but for what
    /// `keep` says: each value of a look is changed on its own and has to come
    /// out in another project.
    #[test]
    fn every_field_is_carried_or_is_content() {
        const CONTENT: [&str; 10] =
            ["frame.crop", "frame.own", "camera.show", "camera.file", "captions.on", "captions.lines", "captions.model", "captions.language", "captions.english", "keys.out"];
        // The format decides these two: they have their own test.
        const FORMAT: [&str; 2] = ["frame.preset", "frame.aspect"];
        let plain = serde_json::to_value(Look::default()).unwrap();
        let here = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut seen = 0;
        for part in ["cursor", "frame", "camera", "captions", "keys"] {
            for (k, v) in plain[part].as_object().unwrap() {
                let name = format!("{part}.{k}");
                if FORMAT.contains(&name.as_str()) || name == "frame.own" {
                    continue;
                }
                let other = match v {
                    Value::Bool(b) => Value::Bool(!b),
                    Value::Number(n) if n.is_f64() => serde_json::json!(0.25),
                    Value::Number(_) => serde_json::json!(77),
                    // One that is there: otherwise it goes.
                    Value::String(_) if name == "frame.file" => Value::String(here.clone()),
                    Value::String(_) => Value::String("other".into()),
                    // The rest are looked at one by one, elsewhere.
                    _ => continue,
                };
                let mut from = plain.clone();
                from[part][k] = other.clone();
                let look: Look = serde_json::from_value(from).unwrap();
                let mut p = project(2560, 1600, true);
                let mut of = Look::whole(&p);
                (of.cursor, of.frame, of.camera, of.captions, of.keys) = (look.cursor, look.frame, look.camera, look.captions, look.keys);
                (p.cursor, p.frame, p.camera, p.captions, p.keys) = (of.cursor, of.frame, of.camera, of.captions, of.keys);
                let taken = serde_json::to_value(Look::of(&p)).unwrap();
                assert_eq!(taken[part][k] == other, !CONTENT.contains(&name.as_str()), "{name}");
                let mut to = project(2560, 1600, true);
                Look::of(&p).give(&mut to);
                let got = serde_json::to_value(Look::whole(&to)).unwrap();
                assert_eq!(got[part][k] == other, !CONTENT.contains(&name.as_str()), "{name}");
                seen += 1;
            }
        }
        assert!(seen > 30, "{seen}");
    }

    #[test]
    fn how_the_zooms_move_goes_with_it_if_it_was_chosen() {
        let mut from = project(2560, 1600, true);
        (from.motion, from.blur) = ("calm".into(), 0.0);
        let mut p = project(2560, 1600, true);
        (p.motion, p.blur) = ("quick".into(), 0.4);
        p.zooms = vec![Zoom { clip: 1, len: 500, scale: 2.0, motion: "normal".into(), ..Default::default() }];
        let was = p.clone();
        // One from before did not choose: a new recording has what it had.
        Look::of(&project(2560, 1600, true)).give(&mut p);
        assert_eq!(p, was);
        Look::of(&from).give(&mut p);
        assert_eq!((p.motion.as_str(), p.blur, &p.zooms), ("calm", 0.0, &was.zooms));
        assert!(Look::of(&from).is_of(&p) && !Look::of(&from).is_of(&was));
    }

    #[test]
    fn a_format_goes_with_its_numbers_and_the_way_back() {
        let mut from = dressed();
        formats::choose(&mut from, "reels");
        from.frame.pad = [0.02; 4];
        from.frame.above = true;
        assert_eq!(from.frame.layout, "stack");
        let look = Look::of(&from);
        assert_eq!((look.frame.aspect, look.frame.layout.as_str()), (0.0, ""));
        // Without a webcam there is nothing to stack.
        let mut p = project(1920, 1080, false);
        p.frame.crop = [0.0, 0.0, 0.5, 1.0];
        let was = p.clone();
        look.give(&mut p);
        assert_eq!((size(&p), p.frame.layout.as_str(), p.frame.pad, p.frame.crop), ((1080, 1920), "fill", [0.02; 4], was.frame.crop));
        assert!(look.is_of(&p));
        // The original is the look's, with what is of this video.
        formats::choose(&mut p, formats::ORIGINAL);
        assert_eq!((p.frame.pad, p.frame.radius, p.frame.crop, &p.export), ([0.1; 4], 0.04, was.frame.crop, &was.export));
        // From a format to a look without one.
        let mut p = project(2560, 1600, true);
        p.export.height = 1080;
        let was = p.clone();
        formats::choose(&mut p, "youtube");
        Look::of(&dressed()).give(&mut p);
        assert_eq!((p.frame.preset.as_str(), &p.frame.own, &p.export), ("", &None, &was.export));
        assert_eq!(p.frame.pad, [0.1; 4]);
        // A layout that was picked goes too, if it can be.
        from.frame.layout = "fit".into();
        let mut p = project(2560, 1600, true);
        Look::of(&from).give(&mut p);
        assert_eq!(p.frame.layout, "fit");
        // And a shape of its own.
        let mut from = project(2560, 1600, true);
        (from.export.width, from.export.height) = (1200, 628);
        let mut p = project(1920, 1080, true);
        Look::of(&from).give(&mut p);
        assert_eq!(size(&p), (1200, 628));
        assert!(Look::of(&from).is_of(&p));
    }

    #[test]
    fn the_webcam_stays_in_its_corner() {
        let mut from = project(1600, 1000, true);
        (from.camera.x, from.camera.y) = (0.9, 0.86);
        let mut p = project(1000, 1000, true);
        Look::of(&from).give(&mut p);
        // 0.16 of a short side from the right, 0.14 from below.
        assert!((p.camera.x - 0.84).abs() < 1e-5 && (p.camera.y - 0.86).abs() < 1e-5, "{:?}", (p.camera.x, p.camera.y));
        let mut p = project(1000, 2000, true);
        Look::of(&from).give(&mut p);
        assert!((p.camera.y - 0.93).abs() < 1e-5);
        from.camera.x = 0.5;
        Look::of(&from).give(&mut p);
        assert_eq!(p.camera.x, 0.5);
    }

    #[test]
    fn a_picture_that_is_gone_is_no_error() {
        let mut from = dressed();
        (from.frame.background, from.frame.file) = ("image".into(), "/nowhere/at/all.png".into());
        let look = Look::of(&from);
        let mut p = project(1920, 1080, true);
        look.give(&mut p);
        assert_eq!((p.frame.background.as_str(), p.frame.file.as_str(), p.frame.radius), ("wallpaper", "", 0.04));
        assert!(look.is_of(&p));
        // One that is there stays.
        let here = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        from.frame.file.clone_from(&here);
        Look::of(&from).give(&mut p);
        assert_eq!((p.frame.background.as_str(), &p.frame.file), ("image", &here));
    }

    #[test]
    fn a_new_recording_starts_like_the_last_one_or_as_it_was_picked() {
        let (dir, store) = scratch("start");
        // The first one of all: nothing to be like.
        let mut p = project(1920, 1080, true);
        assert!(!store.start(&mut p, &set("", true)) && p == project(1920, 1080, true));
        store.remember(&dressed());
        assert!(store.start(&mut p, &set("", true)));
        assert_eq!((p.cursor.style.as_str(), p.captions.size, p.captions.lines.len(), p.zooms.len()), ("ring", 0.08, 0, 0));
        // It was turned off.
        let mut p = project(1920, 1080, true);
        assert!(!store.start(&mut p, &set("", false)));
        // One with a name goes first, also then.
        let mut other = dressed();
        other.cursor.style = "dot".into();
        assert_eq!(store.save(" Demo/s ", &Look::of(&other)).unwrap(), "Demo s");
        for keep in [true, false] {
            let mut p = project(1920, 1080, true);
            assert!(store.start(&mut p, &set("Demo s", keep)));
            assert_eq!(p.cursor.style, "dot");
        }
        // Gone: like the last one.
        assert!(store.start(&mut p, &set("Other", true)) && p.cursor.style == "ring");
        assert!(!store.start(&mut project(1920, 1080, true), &set("Other", false)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file of an older nosbar does not have what came later: that starts as
    /// the settings say. One that is damaged is as if it were not there.
    #[test]
    fn what_a_look_does_not_say_is_as_the_settings_do() {
        let (dir, store) = scratch("old");
        std::fs::create_dir_all(dir.join(FOLDER)).unwrap();
        std::fs::write(&store.last, r#"{"cursor": {"size": 3.0, "nobody": 1}, "camera": {"size": 0.4}}"#).unwrap();
        let mut p = project(1920, 1080, true);
        p.camera.halo = true;
        assert!(store.start(&mut p, &set("", true)));
        assert_eq!((p.cursor.size, p.camera.size, p.camera.halo, &p.cursor.style), (3.0, 0.4, true, &CursorLook::default().style));
        for bad in ["{\"cursor\": ", "[1]", "{\"cursor\": {\"size\": \"big\"}}"] {
            std::fs::write(&store.last, bad).unwrap();
            std::fs::write(store.file("Bad"), bad).unwrap();
            let mut p = project(1920, 1080, true);
            assert!(!store.start(&mut p, &set("Bad", true)) && p == project(1920, 1080, true), "{bad}");
            assert!(store.list().is_empty() && store.names() == ["Bad"]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A video without a webcam or captions does not take away how they were.
    #[test]
    fn what_a_video_has_no_use_for_is_remembered_from_before() {
        let (dir, store) = scratch("last");
        store.remember(&dressed());
        let mut p = project(1920, 1080, false);
        p.clips[0].cursor = false;
        p.frame.radius = 0.07;
        store.remember(&p);
        let mut new = project(1920, 1080, true);
        store.start(&mut new, &set("", true));
        assert_eq!((new.frame.radius, new.camera.size, new.captions.size, new.cursor.style.as_str()), (0.07, 0.3, 0.08, "ring"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_ones_with_a_name_are_files() {
        let (dir, store) = scratch("files");
        assert!(store.list().is_empty());
        let look = Look::of(&dressed());
        for name in ["zeta", "Alfa", "beta"] {
            store.save(name, &look).unwrap();
        }
        assert_eq!(store.names(), ["Alfa", "beta", "zeta"]);
        // What is read is what was kept.
        assert!(store.list().iter().all(|n| n.look == look));
        assert_eq!(store.rename("zeta", "Omega").unwrap(), "Omega");
        assert!(store.rename("Omega", "beta").is_err() && store.rename("Omega", " / ").is_err());
        assert_eq!(store.names(), ["Alfa", "beta", "Omega"]);
        store.save("beta", &Look::default()).unwrap();
        assert_eq!(store.list()[1].look, Look::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
