//! The formats a video goes out in, by where it goes. One choice gives the
//! frame its shape and the export its size; going back to the original one
//! brings back what there was in it.

use super::project::{Own, Project};
use super::render::layout;

pub struct Preset {
    /// As the project and the settings know it.
    pub name: &'static str,
    /// Pixels; none of its own for the original.
    pub size: Option<(u32, u32)>,
}

pub const ORIGINAL: &str = "original";

const fn sized(name: &'static str, w: u32, h: u32) -> Preset {
    Preset { name, size: Some((w, h)) }
}

pub const PRESETS: [Preset; 6] = [
    Preset { name: ORIGINAL, size: None },
    // TikTok and Shorts too.
    sized("reels", 1080, 1920),
    sized("square", 1080, 1080),
    sized("feed", 1080, 1350),
    sized("youtube", 1920, 1080),
    sized("youtube4k", 3840, 2160),
];

fn of(name: &str) -> &'static Preset {
    PRESETS.iter().find(|p| p.name == name).unwrap_or(&PRESETS[0])
}

/// The size and the rate `preset` gives to an export of the kind it is.
fn export(p: &mut Project, (w, h): (u32, u32)) {
    // What the platforms take: 60 of the ones that have them, 30 of the rest.
    let own = p.clips.iter().map(|c| c.fps).filter(|f| f.is_finite()).fold(0.0, f32::max);
    let e = &mut p.export;
    if e.is_gif() {
        // At 1080 it would be a GIF nobody can open.
        (e.width, e.height, e.fps) = if w > h { (0, 540, 15.0) } else { (540, 0, 15.0) };
    } else {
        (e.width, e.height, e.fps) = (w, h, if own > 45.0 { 60.0 } else { 30.0 });
    }
}

/// Give `p` the format `name`.
pub fn choose(p: &mut Project, name: &str) {
    let preset = of(name);
    let Some((w, h)) = preset.size else {
        if let Some(own) = p.frame.own.take() {
            (p.frame.pad, p.frame.radius, p.frame.shadow, p.frame.crop) = (own.pad, own.radius, own.shadow, own.crop);
            if (own.format == "gif") == p.export.is_gif() {
                (p.export.width, p.export.height, p.export.fps) = (own.width, own.height, own.fps);
            } else {
                kind(p, &own.format);
            }
        } else if p.export.width > 0 && p.export.height > 0 {
            // Both of them are a shape too.
            (p.export.width, p.export.height) = (0, 0);
        }
        (p.frame.aspect, p.frame.preset, p.frame.layout) = (0.0, String::new(), String::new());
        return;
    };
    if p.frame.own.is_none() {
        let (f, e) = (&p.frame, &p.export);
        let own = Own { pad: f.pad, radius: f.radius, shadow: f.shadow, crop: f.crop, format: e.format.clone(), width: e.width, height: e.height, fps: e.fps };
        p.frame.own = Some(own);
    }
    let narrow = layout::narrow(p);
    p.frame.preset = preset.name.into();
    p.frame.aspect = w as f32 / h as f32;
    export(p, (w, h));
    // One that was picked stays from one tall shape to another.
    if narrow != layout::narrow(p) || !layout::offered(p).contains(&p.frame.layout.as_str()) {
        p.frame.layout = layout::usual(p).into();
    }
}

/// The export numbers of a format that is not a preset's.
fn kind(p: &mut Project, was: &str) {
    // From one video to another they are the same.
    if p.export.is_gif() == (was == "gif") {
        return;
    }
    // What suits each: a GIF of everything there is would not open.
    (p.export.width, p.export.height, p.export.fps) = if p.export.is_gif() { (0, 720, 15.0) } else { (0, 0, 0.0) };
}

/// From one kind of file to another.
pub fn encode(p: &mut Project, format: &str) {
    let was = std::mem::replace(&mut p.export.format, format.into());
    match of(&p.frame.preset).size {
        Some(size) if (was == "gif") != (format == "gif") => export(p, size),
        Some(_) => {}
        None => kind(p, &was),
    }
}

/// The one `p` is in, if it is one of them.
pub fn now(p: &Project) -> Option<&'static Preset> {
    if !layout::reshaped(p) && p.frame.preset.is_empty() {
        return Some(&PRESETS[0]);
    }
    let size = super::render::size(p);
    if !p.export.is_gif() {
        // Also when its size was written by hand.
        if let Some(it) = PRESETS.iter().find(|o| o.size == Some(size)) {
            return Some(it);
        }
    }
    let it = of(&p.frame.preset);
    let (w, h) = it.size?;
    let same = (f64::from(w) / f64::from(h)) / (f64::from(size.0) / f64::from(size.1));
    ((same - 1.0).abs() < 0.015).then_some(it)
}

/// A recording that was just made, in the format `name` of the settings.
pub fn start(p: &mut Project, name: &str) {
    if of(name).size.is_some() {
        choose(p, name);
    }
}

#[cfg(test)]
mod tests {
    use super::super::project::{Clip, Piece};
    use super::*;

    fn project(w: u32, h: u32, fps: f32, camera: bool) -> Project {
        Project {
            clips: vec![Clip { id: 1, dir: "/a".into(), file: "screen.mkv".into(), width: w, height: h, fps, len: 1000, camera, ..Default::default() }],
            timeline: vec![Piece { clip: 1, to: 1000, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn each_one_gives_its_shape_and_its_size() {
        for (own, camera) in [((2560, 1600), true), ((1920, 1080), false)] {
            for o in PRESETS.iter() {
                let mut p = project(own.0, own.1, 60.0, camera);
                choose(&mut p, o.name);
                assert_eq!(super::super::render::size(&p), o.size.unwrap_or(own), "{}", o.name);
                assert_eq!(now(&p).map(|n| n.name), Some(o.name));
                assert_eq!(p.export.fps, if o.size.is_some() { 60.0 } else { 0.0 });
            }
        }
        let mut p = project(2560, 1600, 24.0, true);
        choose(&mut p, "reels");
        assert_eq!(p.export.fps, 30.0);
        // What nobody knows is the original.
        choose(&mut p, "cinema");
        assert_eq!(p, project(2560, 1600, 24.0, true));
    }

    #[test]
    fn the_original_comes_back_as_it_was() {
        let mut p = project(2560, 1600, 60.0, true);
        p.frame.pad = [0.1, 0.0, 0.2, 0.0];
        p.frame.crop = [0.1, 0.2, 0.5, 0.6];
        (p.export.height, p.export.fps) = (1080, 24.0);
        let was = p.clone();
        for (i, name) in ["reels", "square", "youtube4k", "reels"].into_iter().enumerate() {
            choose(&mut p, name);
            // What is seen of the recording goes along.
            assert!(i > 0 || p.frame.crop == was.frame.crop);
            p.frame.pad = [0.3; 4];
            p.frame.crop = [0.0, 0.0, 0.4, 1.0];
        }
        // Also from a file.
        let text = serde_json::to_string(&p).unwrap();
        let mut p: Project = serde_json::from_str(&text).unwrap();
        choose(&mut p, ORIGINAL);
        assert_eq!(p, was);
    }

    #[test]
    fn the_layout_is_the_one_that_suits() {
        let layout = |w, h, camera, name| {
            let mut p = project(w, h, 60.0, camera);
            choose(&mut p, name);
            p.frame.layout
        };
        assert_eq!(layout(2560, 1600, true, "reels"), "stack");
        assert_eq!(layout(2560, 1600, true, "square"), "stack");
        assert_eq!(layout(2560, 1600, false, "reels"), "fill");
        assert_eq!(layout(2560, 1600, true, "youtube"), "fit");
        // One that was picked stays from one tall shape to another.
        let mut p = project(2560, 1600, 60.0, true);
        choose(&mut p, "reels");
        p.frame.layout = "fill".into();
        choose(&mut p, "feed");
        assert_eq!(p.frame.layout, "fill");
        choose(&mut p, "youtube");
        assert_eq!(p.frame.layout, "fit");
    }

    #[test]
    fn a_gif_and_back_keeps_the_shape() {
        let mut p = project(2560, 1600, 60.0, true);
        choose(&mut p, "reels");
        encode(&mut p, "gif");
        assert_eq!((super::super::render::size(&p), p.export.fps), ((540, 960), 15.0));
        assert_eq!(now(&p).map(|n| n.name), Some("reels"));
        encode(&mut p, "mp4");
        assert_eq!((super::super::render::size(&p), p.export.fps), ((1080, 1920), 60.0));
        // To the original as a GIF: the numbers of a GIF, not of the video.
        encode(&mut p, "gif");
        choose(&mut p, ORIGINAL);
        assert_eq!((p.export.width, p.export.height, p.export.fps), (0, 720, 15.0));
        encode(&mut p, "mp4");
        assert_eq!(p, project(2560, 1600, 60.0, true));
    }

    #[test]
    fn a_new_recording_starts_in_the_one_of_the_settings() {
        for (name, size) in [("", (2560, 1600)), (ORIGINAL, (2560, 1600)), ("cinema", (2560, 1600)), ("feed", (1080, 1350))] {
            let mut p = project(2560, 1600, 60.0, false);
            start(&mut p, name);
            assert_eq!(super::super::render::size(&p), size, "{name}");
        }
    }
}
