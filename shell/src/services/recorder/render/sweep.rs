//! The blur of what moves with the camera: while a zoom opens, closes or
//! goes somewhere, a picture is not of one moment but of all the ones it was
//! open for. Where the recording was in each of them comes from the camera,
//! whatever its curve is; what does not move is drawn as always.

use super::camera::Card;
use super::plan::Shot;
use super::planes::{smear, Place};
use super::scene::Sprite;

/// With all of the blur the picture is open this long (ms of the video, that
/// is the same whatever its rate and its speed): two frames of one with 60.
const OPEN: f64 = 34.0;
/// Going less than this in that time nobody sees it move (pixels).
const STILL: f64 = 0.75;
/// The way of a point is made of boxes across it, no thicker than this
/// (pixels), or than this part of how long the way is.
const FINE: (f64, f64) = (2.5, 0.1);
const MOST: usize = 8;

/// Where the recording goes through while the picture of `shot` is taken,
/// from first to last and each as far in time from the one before, `blur`
/// (0..1) of the blur. `at`: the camera; `seen`: what is seen of it. Empty
/// when it is still, or as good as still.
pub fn path(at: impl Fn(f64) -> Card, shot: &Shot, blur: f32, seen: Card) -> Vec<Card> {
    let open = if blur.is_finite() { f64::from(blur.clamp(0.0, 1.0)) * OPEN * shot.speed } else { 0.0 };
    if open <= 0.0 {
        return vec![];
    }
    let (now, a, b) = (at(shot.at), at(shot.at - open / 2.0), at(shot.at + open / 2.0));
    // How far the points on the two sides of what is seen go.
    let far = |from: f64, long: f64, now: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let one = |p: f64| ((b.0 - a.0) + (p - now.0) / now.1 * (b.1 - a.1)).abs();
        one(from).max(one(from + long))
    };
    let x = far(seen.x, seen.w, (now.x, now.w), (a.x, a.w), (b.x, b.w));
    let y = far(seen.y, seen.h, (now.y, now.h), (a.y, a.h), (b.y, b.h));
    if !(x.max(y) >= STILL) {
        return vec![];
    }
    let n = ((x.min(y) / (x.max(y) * FINE.1).max(FINE.0)).ceil() as usize).clamp(1, MOST);
    (0..=n)
        .map(|i| match i {
            0 => a,
            _ if i == n => b,
            _ => at(shot.at + open * (i as f64 / n as f64 - 0.5)),
        })
        .collect()
}

/// `s`, something put on the recording and drawn with it at `now`, going with
/// it along `path` on a picture `w` by `h`.
pub fn along(s: &Sprite, now: Card, path: &[Card], (w, h): (u32, u32)) -> Option<Sprite> {
    let side = |at: f64, long: usize, now: (f64, f64), then: (f64, f64)| {
        let k = then.1 / now.1;
        Place { at: then.0 + (at - now.0) * k, scale: k, from: 0, to: long }
    };
    let (sw, sh) = (s.pix.width() as usize, s.pix.height() as usize);
    let places: Vec<[Place; 2]> = path
        .iter()
        .map(|c| [side(s.x.into(), sw, (now.x, now.w), (c.x, c.w)), side(s.y.into(), sh, (now.y, now.h), (c.y, c.h))])
        .collect();
    // What it covers in any of them, and is on the picture.
    let reach = |k: usize, side: u32| {
        let from = places.iter().map(|p| p[k].at).fold(f64::INFINITY, f64::min) - 1.0;
        let to = places.iter().map(|p| p[k].at + p[k].to as f64 * p[k].scale).fold(f64::NEG_INFINITY, f64::max) + 1.0;
        let from = from.floor().clamp(0.0, side.into()) as usize;
        (from, (to.ceil().clamp(0.0, side.into()) as usize).saturating_sub(from))
    };
    let (x, y) = (reach(0, w), reach(1, h));
    let pix = smear(&s.pix, &places, x, y)?;
    Some(Sprite { pix: std::sync::Arc::new(pix), x: x.0 as i32, y: y.0 as i32, alpha: s.alpha })
}

#[cfg(test)]
mod tests {
    use super::super::camera::ease;
    use super::*;

    const SEEN: Card = Card { x: 0.0, y: 0.0, w: 1000.0, h: 600.0 };

    fn shot(at: f64, speed: f64) -> Shot {
        Shot { t: 0.0, span: 0, clip: 0, at, seen: at, speed }
    }

    /// Twice as big around the middle, from 1000 to 1850.
    fn zoom(t: f64) -> Card {
        let k = 1.0 + ease((t - 1000.0) / 850.0);
        Card { x: 500.0 - 500.0 * k, y: 300.0 - 300.0 * k, w: 1000.0 * k, h: 600.0 * k }
    }

    #[test]
    fn only_what_moves_is_blurred_and_only_if_asked() {
        for t in [0.0, 900.0, 2000.0, 9000.0] {
            assert!(path(zoom, &shot(t, 1.0), 1.0, SEEN).is_empty(), "still at {t}");
        }
        for off in [0.0, -1.0, f32::NAN] {
            assert!(path(zoom, &shot(1300.0, 1.0), off, SEEN).is_empty());
        }
        let p = path(zoom, &shot(1300.0, 1.0), 1.0, SEEN);
        assert!(p.len() > 3 && p.len() <= MOST + 1);
        // From before to after, with the moment itself in the middle.
        assert!(p.windows(2).all(|w| w[0].w < w[1].w));
        assert_eq!((p[0], p[p.len() - 1]), (zoom(1283.0), zoom(1317.0)));
        // Less blur is a shorter way.
        let less = path(zoom, &shot(1300.0, 1.0), 0.3, SEEN);
        assert!(less[less.len() - 1].w - less[0].w < (p[p.len() - 1].w - p[0].w) * 0.35);
    }

    #[test]
    fn a_fast_piece_is_open_as_long_as_any_other() {
        // The camera takes the same time of the video at any speed.
        let fast = |t: f64| zoom(1000.0 + (t - 1000.0) / 4.0);
        let (a, b) = (path(zoom, &shot(1300.0, 1.0), 0.5, SEEN), path(fast, &shot(2200.0, 4.0), 0.5, SEEN));
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(a, b)| (a.w - b.w).abs() < 1e-9 && (a.x - b.x).abs() < 1e-9));
    }

    #[test]
    fn going_straight_across_needs_one_box() {
        let pan = |t: f64| Card { x: -t, ..SEEN };
        assert_eq!(path(pan, &shot(100.0, 1.0), 1.0, SEEN).len(), 2);
    }
}
