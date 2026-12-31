//! What of ours can be on the screen without being in the video, where the
//! compositor can't leave a window out of it (Hyprland, a monitor or an
//! area): the controls and the camera's window stay outside of what is
//! recorded, or they aren't there.
//!
//! Everything here is in the logical pixels of the output with our windows.
//! `frame`: what is recorded of it.

use super::log::Box4;
use crate::settings as cfg;

pub const SIZE: &str = "recorder.camera.preview_size";
pub const PLACE: &str = "recorder.camera.preview_at";
/// Left around the camera's window where it is not dragged closer.
pub const AIR: f32 = 24.0;

/// The longest side of each size of the camera's window.
pub const SIZES: [(&str, f32); 3] = [("small", 192.0), ("medium", 288.0), ("large", 416.0)];
/// The controls hang from the middle of the top: at most this.
const CONTROLS: (f64, f64) = (560.0, 48.0);
/// Between the frame and what is beside it, which has a shadow.
const GAP: f32 = 16.0;

fn meet(a: Box4, b: Box4) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// The controls would be in the video of `frame`, on a screen this wide.
pub fn controls_in(frame: Box4, width: f64) -> bool {
    // They are read: as big as the text is.
    let (w, h) = (CONTROLS.0 * f64::from(crate::ui::scale::text_size()) / 100.0, CONTROLS.1 * f64::from(crate::ui::scale::text_size()) / 100.0);
    meet(frame, [(width - w) / 2.0, 0.0, w, h])
}

/// How big a picture of `w` by `h` is shown on a screen of `sw` by `sh`.
pub fn size(long: f32, (w, h): (f32, f32), (sw, sh): (f32, f32)) -> (f32, f32) {
    let by = (long / w.max(h)).min(sw / 2.0 / w).min(sh / 2.0 / h);
    ((w * by).round(), (h * by).round())
}

/// Where the window of a camera goes that wants to be at `at` of size `own`:
/// there, or as near as it can be out of `frame`. None: there is no room.
pub fn camera(frame: Option<Box4>, own: (f32, f32), at: (f32, f32), (sw, sh): (f32, f32)) -> Option<(f32, f32)> {
    let Some(f) = frame else { return Some(at) };
    let there = |(x, y): (f32, f32)| [x, y, own.0, own.1].map(f64::from);
    let air = f64::from(GAP);
    if !meet([f[0] - air, f[1] - air, f[2] + 2.0 * air, f[3] + 2.0 * air], there(at)) {
        return Some(at);
    }
    let [x, y, w, h] = f.map(|v| v as f32);
    let within = |v: f32, from: f32, to: f32| (from <= to).then(|| v.clamp(from, to));
    let (all_x, all_y) = (within(at.0, 0.0, sw - own.0), within(at.1, 0.0, sh - own.1));
    let beside = [
        within(at.0, 0.0, x - GAP - own.0).zip(all_y),
        within(at.0, x + w + GAP, sw - own.0).zip(all_y),
        all_x.zip(within(at.1, 0.0, y - GAP - own.1)),
        all_x.zip(within(at.1, y + h + GAP, sh - own.1)),
    ];
    let far = |(x, y): &(f32, f32)| (x - at.0).hypot(y - at.1);
    beside.into_iter().flatten().min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// The same with the size it can have: the one asked for or a smaller one.
pub fn camera_fits(frame: Option<Box4>, picture: (f32, f32), long: f32, screen: (f32, f32), at: impl Fn((f32, f32)) -> (f32, f32)) -> Option<(f32, (f32, f32))> {
    let smaller = SIZES.iter().rev().map(|(_, l)| *l).filter(|l| *l < long);
    std::iter::once(long).chain(smaller).find_map(|long| {
        let own = size(long, picture, screen);
        Some((long, camera(frame, own, at(own), screen)?))
    })
}

/// Which of `SIZES` it is.
pub fn step() -> usize {
    let now = cfg::with(|s| s.s(SIZE));
    SIZES.iter().position(|(name, _)| *name == now).unwrap_or(1)
}

/// Parts of the room there is, 0 to 1: it stays in its corner on a screen that
/// is not as big, and at another size. Below 0 and over 1 are parts of the air
/// around: -1 and 2 are the edges.
pub fn corner((x, y): (f32, f32), (w, h): (f32, f32), (sw, sh): (f32, f32)) -> (f32, f32) {
    let at = |part: f32, all: f32, own: f32| {
        let inside = part.clamp(0.0, 1.0);
        (AIR + inside * (all - own - 2.0 * AIR) + (part - inside) * AIR).clamp(0.0, (all - own).max(0.0)).round()
    };
    (at(x, sw, w), at(y, sh, h))
}

/// Where it was left, in those parts.
pub fn place() -> (f32, f32) {
    let text = cfg::with(|s| s.s(PLACE));
    let part = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(-1.0, 2.0));
    text.split_once(',').and_then(|(x, y)| part(x).zip(part(y))).unwrap_or((1.0, 1.0))
}

/// Before it starts: there is room for the camera's window out of `frame`.
pub fn has_room(frame: Box4, screen: (f32, f32)) -> bool {
    // The one that is on isn't asked: they are all this wide, or less.
    camera_fits(Some(frame), (16.0, 9.0), SIZES[step()].1, screen, |own| corner(place(), own, screen)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f32, f32) = (1920.0, 1200.0);

    #[test]
    fn the_controls_are_at_the_top() {
        assert!(controls_in([0.0, 0.0, 1920.0, 1200.0], 1920.0));
        assert!(!controls_in([300.0, 200.0, 900.0, 700.0], 1920.0));
        assert!(!controls_in([0.0, 0.0, 600.0, 400.0], 1920.0), "a corner of it");
    }

    #[test]
    fn the_camera_goes_around_what_is_recorded() {
        let own = (288.0, 162.0);
        let at = (1608.0, 1014.0);
        assert_eq!(camera(None, own, at, SCREEN), Some(at));
        assert_eq!(camera(Some([100.0, 100.0, 800.0, 600.0]), own, at, SCREEN), Some(at));
        // Up to the right edge: under it is the nearest place.
        let f = [900.0, 200.0, 1020.0, 820.0];
        let to = camera(Some(f), own, at, SCREEN).unwrap();
        assert_eq!(to, (1608.0, 1036.0));
        assert!(!meet(f, [to.0, to.1, own.0, own.1].map(f64::from)));
        assert_eq!(camera(Some([0.0, 0.0, 1920.0, 1200.0]), own, at, SCREEN), None);
        // Only a smaller one has room.
        let f = Some([0.0, 0.0, 1920.0, 1060.0]);
        let corner = |own: (f32, f32)| (1896.0 - own.0, 1176.0 - own.1);
        assert_eq!(camera_fits(f, (1280.0, 720.0), 416.0, SCREEN, corner).map(|(long, (_, y))| (long, y)), Some((192.0, 1076.0)));
        assert_eq!(camera_fits(None, (1280.0, 720.0), 416.0, SCREEN, corner), Some((416.0, (1480.0, 942.0))));
    }
}
