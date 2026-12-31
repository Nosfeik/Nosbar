//! What a recording project is on disk (`project.json`). Times in ms.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const FILE: &str = "project.json";
pub const EXT: &str = "nosrec";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    /// What can be put on the timeline: recordings and imported videos.
    pub clips: Vec<Clip>,
    /// The video, in play order.
    pub timeline: Vec<Piece>,
    /// Extra sound (music, imported audio), placed in timeline time.
    pub sounds: Vec<Sound>,
    pub zooms: Vec<Zoom>,
    pub annots: Vec<Annot>,
    pub captions: Captions,
    pub keys: KeysLook,
    pub cursor: CursorLook,
    pub frame: FrameLook,
    pub camera: CameraLook,
    /// Where the webcam is not in its bubble.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moments: Vec<Moment>,
    pub export: ExportOpts,
    /// How much the picture is blurred while a zoom moves it, 0..1. 0 is not
    /// at all, also for a file from before there was any.
    pub blur: f32,
    /// How its zooms move (`render::Motion`): "calm", "normal" or "quick".
    /// Empty: a project from before there was a choice, that moves as it did.
    pub motion: String,
    /// As the recorder left it: nobody has opened it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Clip {
    pub id: u32,
    /// Folder of the recording (absolute), or empty for an imported file.
    pub dir: String,
    /// The video file: `screen.mkv` inside `dir`, or an absolute path when imported.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub len: u64,
    /// Audio track index of each sound in `file`, if it has it.
    pub system: Option<u32>,
    pub mic: Option<u32>,
    /// `camera.mkv` exists. `cursor.jsonl` exists.
    pub camera: bool,
    pub cursor: bool,
    /// Device pixels per logical pixel when it was recorded (for the pointer size).
    pub scale: f32,
    /// What its microphone goes through.
    pub voice: Voice,
    /// The pointer is painted in the video itself: no other is drawn on it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub baked: bool,
    /// It does not move: all of it is this moment of a recording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub still: Option<Still>,
}

/// A moment of the clip `clip`, held.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Still {
    pub clip: u32,
    pub at: u64,
    /// How long that recording is.
    pub len: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Voice {
    /// Take away the noise behind it.
    pub clean: bool,
    /// How much of it, 0..1.
    pub strength: f32,
}
impl Default for Voice {
    fn default() -> Self {
        Voice { clean: false, strength: 0.9 }
    }
}

/// A stretch of a clip on the timeline.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Piece {
    pub clip: u32,
    /// In clip time.
    pub from: u64,
    pub to: u64,
    /// 0.25 to 8; 1 is as recorded.
    pub speed: f32,
    /// 0 to 2 each.
    pub system_volume: f32,
    pub mic_volume: f32,
}
impl Default for Piece {
    fn default() -> Self {
        Piece { clip: 0, from: 0, to: 0, speed: 1.0, system_volume: 1.0, mic_volume: 1.0 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Sound {
    pub file: String,
    /// Timeline time where it starts, and the stretch of the file that plays.
    pub at: u64,
    pub from: u64,
    pub to: u64,
    pub volume: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Zoom {
    pub clip: u32,
    pub at: u64,
    pub len: u64,
    /// 1 = no zoom. Usually 1.25 to 4.
    pub scale: f32,
    /// Where it looks, 0..1 of the recording. `follow` keeps the pointer in view instead.
    pub x: f32,
    pub y: f32,
    pub follow: bool,
    /// Suggested from the pointer (the user has not touched it).
    pub auto: bool,
    /// How this one moves; empty: like all of the project.
    pub motion: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Annot {
    pub clip: u32,
    pub at: u64,
    pub len: u64,
    pub kind: AnnotKind,
    /// 0..1 of the recording: a box, or the two ends of an arrow.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    pub font: String,
    /// Text height as a fraction of the recording's height.
    pub size: f32,
    /// `#rrggbbaa`.
    pub color: String,
    /// Image file for `Image`; blur strength 0..1 for `Blur`.
    pub file: String,
    pub strength: f32,
    /// In all of the video, whatever is on the timeline: `clip`, `at` and
    /// `len` do not count.
    pub all: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AnnotKind {
    #[default]
    Text,
    Arrow,
    Image,
    Blur,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Captions {
    pub on: bool,
    pub lines: Vec<Line>,
    pub font: String,
    /// Fraction of the output height.
    pub size: f32,
    pub color: String,
    /// "fade", "rise" or "pop".
    pub entrance: String,
    pub model: String,
    pub language: String,
    /// What the words do as they are said: "mark" (the one being said is on a
    /// color), "build" (they come one by one) or, empty, nothing.
    pub spoken: String,
    /// The color of "mark"; empty: the usual one.
    pub mark: String,
    /// Said in English, whatever they talk.
    pub english: bool,
    /// Where they are, across and down what they can take of the frame (0..1:
    /// 0 touches the start of it, 1 the end). None: they find their place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 2]>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Line {
    pub clip: u32,
    pub at: u64,
    pub len: u64,
    pub text: String,
    /// From when to when each word of `text` is said, ms from `at` (`spoken`).
    /// None: nobody heard them, as in what is written by hand.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<[i32; 2]>,
    /// The user wrote it, or corrected it: it is not made again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

/// How the keys that were pressed are seen. Which ones they are is only in
/// the log of each recording (`render::keys`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct KeysLook {
    pub show: bool,
    /// Of a letter, in short sides of the output.
    pub size: f32,
    /// How long each one stays, ms.
    pub stay: u32,
    /// `render::keys::PLACES`; empty: at the bottom, in the middle.
    pub place: String,
    /// The ones that are not seen.
    pub out: Vec<KeyOut>,
}
impl Default for KeysLook {
    fn default() -> Self {
        KeysLook { show: true, size: 0.034, stay: 1200, place: String::new(), out: vec![] }
    }
}

/// The one that begins at `at` ms of `clip`: hidden, or deleted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct KeyOut {
    pub clip: u32,
    pub at: u64,
    pub gone: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct CursorLook {
    pub show: bool,
    /// 1 = as on screen.
    pub size: f32,
    /// Keep the pointer the same size while zoomed.
    pub constant: bool,
    /// 0 = raw path, 1 = smoothest.
    pub smooth: f32,
    pub blur: f32,
    pub sway: f32,
    /// How much it shrinks on a click (0 off) and how fast (ms).
    pub bounce: f32,
    pub bounce_ms: u32,
    /// "system", or the name of a built-in pointer.
    pub style: String,
    /// Bring the pointer back to where it started, for GIFs that loop.
    pub loops: bool,
    /// "none", "ripple", "spotlight", "burst" or "rings".
    pub click: String,
    pub click_color: String,
    pub click_size: f32,
    pub click_opacity: f32,
    pub click_ms: u32,
    /// The effect of the clicks is seen, with the pointer or without it. Not
    /// said, as in a file from before it could be: only with the pointer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clicks: Option<bool>,
    /// Always the arrow, and not the hand or the text beam it was at times.
    pub fixed: bool,
}
impl CursorLook {
    /// The clicks are seen: `click` is how.
    pub fn clicking(&self) -> bool {
        self.clicks.unwrap_or(self.show) && self.click != "none"
    }

    /// Show the pointer or not; the clicks stay as they are.
    pub fn set_show(&mut self, on: bool) {
        self.clicks.get_or_insert(self.show);
        self.show = on;
    }

    /// Show the clicks or not, with something to be seen.
    pub fn set_clicks(&mut self, on: bool) {
        self.clicks = Some(on);
        if on && self.click == "none" {
            self.click = "ripple".into();
        }
    }
}
impl Default for CursorLook {
    fn default() -> Self {
        CursorLook {
            show: true, size: 1.5, constant: true, smooth: 0.6, blur: 0.3, sway: 0.0, bounce: 0.15, bounce_ms: 140,
            style: "system".into(), loops: false, click: "ripple".into(), click_color: "#ffffff99".into(),
            click_size: 1.0, click_opacity: 0.6, click_ms: 450, clicks: None, fixed: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct FrameLook {
    /// "wallpaper", "gradient", "color", "image" or "video".
    pub background: String,
    /// The file for wallpaper, image and video; empty wallpaper = the desktop's current one.
    pub file: String,
    pub colors: Vec<String>,
    pub angle: f32,
    /// Fractions of the output's short side.
    pub pad: [f32; 4],
    pub radius: f32,
    pub shadow: f32,
    /// Part of the recording that is used, 0..1: x, y, w, h.
    pub crop: [f32; 4],
    /// Output aspect as w/h; 0 = the recording's own.
    pub aspect: f32,
    /// The format it was given (`formats::PRESETS`); empty: its own shape.
    pub preset: String,
    /// What to do in a frame that has not the shape of the recording:
    /// "fit", "fill" or "stack" (`render::layout`). Empty: a project from
    /// before there were any, that stays as it was.
    pub layout: String,
    /// Stacked, the webcam goes over the screen and not under it.
    pub above: bool,
    /// What there was in the recording's own shape, to go back to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<Own>,
}
impl Default for FrameLook {
    fn default() -> Self {
        FrameLook {
            background: "wallpaper".into(), file: String::new(), colors: vec![], angle: 135.0,
            pad: [0.06; 4], radius: 0.02, shadow: 0.5, crop: [0.0, 0.0, 1.0, 1.0], aspect: 0.0,
            preset: String::new(), layout: String::new(), above: false, own: None,
        }
    }
}

/// The frame and the export of a video in the shape of its recording, kept
/// while it has another one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Own {
    pub pad: [f32; 4],
    pub radius: f32,
    pub shadow: f32,
    pub crop: [f32; 4],
    /// As `ExportOpts::format`: what the numbers that follow were for.
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct CameraLook {
    pub show: bool,
    /// Centre, 0..1 of the output, and diameter/width as a fraction of the output's short side.
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// "circle" or "rounded".
    pub shape: String,
    pub mirror: bool,
    /// Zoom inside the bubble (1 = whole frame) and the part of the webcam that is used.
    pub zoom: f32,
    pub crop: [f32; 4],
    pub margin: f32,
    pub shadow: f32,
    /// What is behind it is out of focus in a band around it, this wide (a
    /// fraction of the output's short side). Off here, also for a file from
    /// before it was there; a new recording gets what the settings say.
    pub halo: bool,
    pub halo_width: f32,
    /// What it does while the view is close: "shrink" or "grow", this much
    /// of its size; empty, nothing, as in a file from before it was there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub react: String,
    pub react_by: f32,
    /// Another video instead of the recorded webcam.
    pub file: String,
    /// The room behind who is in it: as it was (empty), out of focus
    /// ("blur"), this much (0..1), or something else in its place ("none"),
    /// `#rrggbb` or, without a color, the background of the video.
    pub room: String,
    pub room_blur: f32,
    pub room_color: String,
}
impl Default for CameraLook {
    fn default() -> Self {
        CameraLook {
            show: true, x: 0.9, y: 0.86, size: 0.22, shape: "circle".into(), mirror: true, zoom: 1.0,
            crop: [0.0, 0.0, 1.0, 1.0], margin: 0.03, shadow: 0.4, halo: false, halo_width: 0.05,
            react: String::new(), react_by: 0.35, file: String::new(),
            room: String::new(), room_blur: 0.5, room_color: String::new(),
        }
    }
}

/// A stretch of a clip where the webcam is somewhere else.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Moment {
    pub clip: u32,
    pub at: u64,
    pub len: u64,
    pub how: MomentKind,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MomentKind {
    /// It is all of the frame, over the recording.
    #[default]
    Full,
    Hidden,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ExportOpts {
    /// "mp4", "mov", "webm" or "gif".
    pub format: String,
    /// What packs an MP4: "av1", smaller, or H.264, that everything opens.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub codec: String,
    /// 0 = the recording's own.
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    /// 0..1.
    pub quality: f32,
    pub gif_loop: bool,
    /// Fewer colours and pixels for a smaller GIF.
    pub gif_small: bool,
    /// The captions in a file beside the video too, of each kind.
    pub srt: bool,
    pub vtt: bool,
    /// And only there: not in the picture.
    pub bare: bool,
    /// Of a GIF, 256 at most: what `quality` is to a video.
    pub gif_colors: u32,
    /// From where to where of the timeline, ms. None: all of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<[u64; 2]>,
}
impl Default for ExportOpts {
    fn default() -> Self {
        ExportOpts {
            format: "mp4".into(), codec: String::new(), width: 0, height: 0, fps: 0.0, quality: 0.8, gif_loop: true, gif_small: false, gif_colors: 256,
            srt: false, vtt: false, bare: false, range: None,
        }
    }
}
impl ExportOpts {
    pub fn is_gif(&self) -> bool {
        self.format == "gif"
    }
    /// The end of the name of its file, which says what is in it.
    pub fn ext(&self) -> &'static str {
        ["gif", "webm", "mov"].into_iter().find(|f| *f == self.format).unwrap_or("mp4")
    }
    /// Packed with AV1 and not with H.264.
    pub fn av1(&self) -> bool {
        match self.ext() {
            "webm" => true,
            "mp4" => self.codec == "av1",
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_from_before_the_blur_the_clicks_and_the_arrow_is_as_it_was() {
        for show in [true, false] {
            let text = format!(r#"{{"version":1,"cursor":{{"show":{show},"click":"rings"}}}}"#);
            let p: Project = serde_json::from_str(&text).unwrap();
            assert_eq!((p.blur, p.cursor.fixed, p.cursor.clicking()), (0.0, false, show), "the clicks went with the pointer");
            // And it is written as it was: nobody said anything about them.
            assert!(serde_json::to_value(&p).unwrap()["cursor"].get("clicks").is_none());
        }
        let mut c = CursorLook::default();
        c.set_show(false);
        assert!(!c.show && c.clicking(), "without the pointer they stay");
        c.set_clicks(false);
        c.set_show(true);
        assert!(c.show && !c.clicking());
        // A file that had none for its kind gets one it can be seen by.
        let mut c = CursorLook { click: "none".into(), ..Default::default() };
        assert!(!c.clicking());
        c.set_clicks(true);
        assert_eq!((c.clicking(), &c.click[..]), (true, "ripple"));
        let back: CursorLook = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn a_file_from_before_the_halo_has_none() {
        // As they were written: every other key of the camera is there.
        let mut old = serde_json::to_value(Project { version: VERSION, camera: CameraLook { size: 0.3, ..Default::default() }, ..Default::default() }).unwrap();
        let camera = old["camera"].as_object_mut().unwrap();
        assert!(camera.remove("halo").is_some() && camera.remove("halo_width").is_some());
        let p: Project = serde_json::from_value(old).unwrap();
        assert_eq!(p.camera, CameraLook { size: 0.3, ..Default::default() });
        assert!(!p.camera.halo);
        // Turned on it has a width, and all of it comes back from the file.
        let mut on = p.clone();
        on.camera.halo = true;
        assert!(on.camera.halo_width > 0.0);
        let back: Project = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert_eq!(back, on);
        on.camera.halo_width = 0.12;
        let back: Project = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert_eq!((back.camera.halo, back.camera.halo_width), (true, 0.12));
    }

    #[test]
    fn a_file_from_before_the_room_shows_it() {
        let mut old = serde_json::to_value(Project { version: VERSION, ..Default::default() }).unwrap();
        let camera = old["camera"].as_object_mut().unwrap();
        assert!(["room", "room_blur", "room_color"].iter().all(|k| camera.remove(*k).is_some()));
        let mut p: Project = serde_json::from_value(old).unwrap();
        assert!(p.camera == CameraLook::default() && p.camera.room.is_empty() && p.camera.room_blur > 0.0);
        (p.camera.room, p.camera.room_color) = ("none".into(), "#112233ff".into());
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
}
