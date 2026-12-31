//! The pointer of a recording: what the extension saw while it lasted, and
//! `cursor.jsonl`, where the same is in the time and the place of the video.

use std::fmt::Write;

use serde_json::Value;

use super::clock::Clock;
use super::keys::{self, Press};
use super::shape::{Look, Theme, NONE};

/// `x`, `y`, `w`, `h` in the desktop's logical pixels.
pub type Box4 = [f64; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    t: i64,
    x: f64,
    y: f64,
    /// Buttons held: 1 left, 2 middle, 4 right.
    held: u8,
}

/// Everything as it came, on the machine's clock.
#[derive(Default)]
pub struct Raw {
    points: Vec<Point>,
    /// The window's buffer, each time it moved.
    boxes: Vec<(i64, Box4)>,
    /// None: hidden.
    shapes: Vec<(i64, Option<Look>)>,
    pub marks: Vec<i64>,
    /// When one of the recorder's own controls was clicked.
    pub own: Vec<i64>,
    pub keys: Vec<Press>,
    /// The compositor painted the pointer in the video itself (Hyprland, on
    /// an output that can't show it apart): another one is not drawn on it.
    pub baked: bool,
}

fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let v = v.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (o, n) in out.iter_mut().zip(v) {
        *o = n.as_f64()?;
    }
    Some(out)
}

impl Raw {
    /// A batch of the extension.
    pub fn add(&mut self, v: &Value) {
        self.baked |= v["horneado"] == true;
        let list = |k: &str| v[k].as_array().map(Vec::as_slice).unwrap_or_default();
        self.points.extend(list("puntos").iter().filter_map(numbers::<4>).map(|[t, x, y, held]| Point { t: t as i64, x, y, held: held as u8 }));
        self.boxes.extend(list("cajas").iter().filter_map(numbers::<5>).map(|[t, x, y, w, h]| (t as i64, [x, y, w, h])));
        self.shapes.extend(list("formas").iter().filter_map(|f| {
            let n = |k: &str| f[k].as_f64().unwrap_or(0.0) as f32;
            let look = match (f["px"].as_str(), f["nombre"].as_str()) {
                (Some(px), _) => Some(Look::parse((n("hx"), n("hy")), px)?),
                (_, Some(name)) => Some(Look::named(name)?),
                _ => None,
            };
            Some((f["t"].as_i64()?, look))
        }));
    }
}

/// What of the desktop the video shows.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Area(Box4),
    /// The window as it was at the start: its buffer and, inside of it, what
    /// was left of it after cutting its shadow. The video keeps that size:
    /// what the window measures later is fitted into it, centred.
    Window { buffer: Box4, frame: Box4 },
}

impl View {
    /// 0..1 of the video, where `now` is the window's buffer at that moment.
    fn place(&self, (x, y): (f64, f64), now: Option<Box4>) -> (f64, f64) {
        match self {
            View::Area([ax, ay, aw, ah]) => ((x - ax) / aw, (y - ay) / ah),
            View::Window { buffer, frame } => {
                let now = now.unwrap_or(*buffer);
                let k = (buffer[2] / now[2].max(1.0)).min(buffer[3] / now[3].max(1.0));
                let on = |p: f64, i: usize| {
                    let inside = (p - now[i]) * k + (buffer[i + 2] - now[i + 2] * k) / 2.0;
                    (inside - (frame[i] - buffer[i])) / frame[i + 2]
                };
                (on(x, 0), on(y, 1))
            }
        }
    }
}

/// Of a list in order of time, only what the video has: what happened before
/// it or in a pause leaves its last value, at the instant the video goes on.
fn on_video<T: Clone>(list: &[(i64, T)], clock: &Clock, len: i64) -> Vec<(i64, T)> {
    let mut out: Vec<(i64, T)> = Vec::new();
    let mut waiting: Option<T> = None;
    for (t, v) in list {
        match clock.ms(*t) {
            Some(ms) if ms >= 0 => {
                if let Some(w) = waiting.take() {
                    let at = clock.resumed(*t).max(out.last().map_or(0, |l| l.0));
                    if at <= len {
                        out.push((at, w));
                    }
                }
                if ms > len {
                    return out;
                }
                out.push((ms, v.clone()));
            }
            _ => waiting = Some(v.clone()),
        }
    }
    if let Some(w) = waiting {
        let at = list.last().map_or(0, |(t, _)| clock.after(*t)).max(out.last().map_or(0, |l| l.0));
        if at <= len {
            out.push((at, w));
        }
    }
    out
}

/// The control says it was clicked at most this long after the button went
/// down (Stop waits for it to be let go), and hardly before it is heard of.
const LATE: i64 = 1_200_000;
const EARLY: i64 = 100_000;
/// A mark is made by the click that asked for it, µs.
const ASKED: i64 = 500_000;
/// Further than this (of the video) from a control is not on its way there.
const AWAY: f64 = 0.15;
/// Still for this long is somewhere it was, not somewhere it went by, µs.
const STAY: i64 = 120_000;

type At = (i64, ((f64, f64), u8));

/// One of the recorder's own controls, pressed.
struct Own {
    t: i64,
    at: (f64, f64),
    /// Where the pointer was before going to it: a mark made there is about that.
    was: Option<(f64, f64)>,
}

/// Take the clicks on the recorder's own controls out of `points`: they are
/// not in the video. What comes back is each of them.
fn without_own(points: &mut [At], own: &[i64]) -> Vec<Own> {
    let mut out = Vec::new();
    for t in own {
        let down = |i: usize| points[i].1 .1 & 1 != 0 && (i == 0 || points[i - 1].1 .1 & 1 == 0);
        let pressed = (0..points.len()).filter(|i| (points[*i].0 - EARLY..points[*i].0 + LATE).contains(t) && down(*i));
        let Some(i) = pressed.min_by_key(|i| (points[*i].0 - t).abs()) else { continue };
        let (x, y) = points[i].1 .0;
        let far = |p: &At| (p.1 .0 .0 - x).abs().max((p.1 .0 .1 - y).abs()) > AWAY;
        let was = (0..i).rev().find(|j| far(&points[*j]) && (points[*j].1 .1 != 0 || points[*j + 1].0 - points[*j].0 >= STAY));
        out.push(Own { t: *t, at: (x, y), was: was.map(|j| points[j].1 .0) });
        for p in points[i..].iter_mut() {
            if p.1 .1 & 1 == 0 {
                break;
            }
            p.1 .1 &= !1;
        }
    }
    out
}

const BUTTONS: [(u8, u8); 3] = [(1, 1), (2, 2), (4, 3)];

/// The file. `len`: what the video lasts, in ms.
pub fn write(raw: &Raw, clock: &Clock, view: &View, theme: &Theme, len: i64) -> String {
    // Each line with its time; at the same time, the shape goes first.
    let mut lines: Vec<(i64, u8, String)> = Vec::new();
    let named: Vec<(i64, &str)> = raw.shapes.iter().map(|(t, l)| (*t, l.as_ref().map_or(NONE, |l| theme.name(l)))).collect();
    let mut last = "";
    for (ms, name) in on_video(&named, clock, len) {
        if name != last {
            lines.push((ms, 0, format!(r#"{{"t":{ms},"shape":"{name}"}}"#)));
            last = name;
        }
    }
    let mut boxes = raw.boxes.iter().peekable();
    let mut now = None;
    let mut points: Vec<At> = raw
        .points
        .iter()
        .map(|p| {
            while let Some((_, b)) = boxes.next_if(|(t, _)| *t <= p.t) {
                now = Some(*b);
            }
            (p.t, (view.place((p.x, p.y), now), p.held))
        })
        .collect();
    let came = without_own(&mut points, &raw.own);
    let (mut at, mut held) = (None, 0);
    for (ms, ((x, y), buttons)) in on_video(&points, clock, len) {
        let place = format!(r#""x":{},"y":{}"#, short(x), short(y));
        let mut changed = false;
        for (bit, number) in BUTTONS {
            if (buttons ^ held) & bit != 0 {
                let what = if buttons & bit != 0 { "down" } else { "up" };
                lines.push((ms, 1, format!(r#"{{"t":{ms},{place},"{what}":{number}}}"#)));
                changed = true;
            }
        }
        held = buttons;
        if !changed && at.as_ref() != Some(&place) {
            lines.push((ms, 1, format!(r#"{{"t":{ms},{place}}}"#)));
        }
        at = Some(place);
    }
    // Where the controls are: nothing of the take happens there.
    for o in &came {
        let ms = clock.ms(o.t).unwrap_or(len).clamp(0, len);
        lines.push((ms, 2, format!(r#"{{"t":{ms},"own":[{},{}]}}"#, short(o.at.0), short(o.at.1))));
    }
    let about = |t: i64| came.iter().find(|o| (o.t - t).abs() < ASKED).and_then(|o| o.was);
    let marks: Vec<(i64, Option<(f64, f64)>)> = raw.marks.iter().map(|t| (*t, about(*t))).collect();
    for (ms, about) in on_video(&marks, clock, len) {
        let what = about.map_or("1".into(), |(x, y)| format!("[{},{}]", short(x), short(y)));
        lines.push((ms, 2, format!(r#"{{"t":{ms},"mark":{what}}}"#)));
    }
    for k in &raw.keys {
        // Unlike the pointer, one from before it says nothing of what is seen.
        if let Some(ms) = clock.ms(k.t).filter(|ms| (0..=len).contains(ms)) {
            lines.push((ms, 2, keys::entry(ms, &k.what)));
        }
    }
    lines.sort_by_key(|(ms, order, _)| (*ms, *order));
    lines.iter().fold(String::new(), |mut out, (_, _, l)| {
        let _ = writeln!(out, "{l}");
        out
    })
}

/// A tenth of a pixel on a 4K screen is all it needs.
fn short(v: f64) -> f64 {
    (v * 1e5).round() / 1e5 + 0.0
}

#[cfg(test)]
mod tests {
    use super::super::clock::Pauses;
    use super::*;
    use serde_json::json;

    const S: i64 = 1_000_000;

    fn raw(points: &[(i64, f64, f64, u8)]) -> Raw {
        let mut r = Raw::default();
        let points: Vec<_> = points.iter().map(|(ms, x, y, b)| json!([ms * 1000, x, y, b])).collect();
        r.add(&json!({"puntos": points, "cajas": [], "formas": []}));
        r
    }

    /// Something of second 10 is seen at second 0 of the video.
    fn clock(pauses: Pauses) -> Clock {
        Clock::calibrated(pauses, (10 * S, 0), 0)
    }

    fn lines(r: &Raw, c: &Clock, v: &View, len: i64) -> Vec<String> {
        write(r, c, v, &Theme::load("no such theme"), len).lines().map(str::to_owned).collect()
    }

    const FULL: View = View::Area([0.0, 0.0, 1000.0, 500.0]);

    #[test]
    fn moves_and_buttons() {
        let mut r = raw(&[
            (9000, 1.0, 1.0, 0),
            (9500, 100.0, 50.0, 0),
            (10_100, 200.0, 50.0, 0),
            (10_200, 200.0, 50.0, 1),
            (10_300, 200.0, 50.0, 5),
            (10_400, 300.0, 100.0, 4),
            (10_500, 300.0, 100.0, 0),
            (15_000, 900.0, 100.0, 0),
        ]);
        r.marks.push(10_250_000);
        assert_eq!(lines(&r, &clock(Pauses::default()), &FULL, 4000), [
            // Where it was when the video started.
            r#"{"t":0,"x":0.1,"y":0.1}"#,
            r#"{"t":100,"x":0.2,"y":0.1}"#,
            r#"{"t":200,"x":0.2,"y":0.1,"down":1}"#,
            r#"{"t":250,"mark":1}"#,
            r#"{"t":300,"x":0.2,"y":0.1,"down":3}"#,
            r#"{"t":400,"x":0.3,"y":0.2,"up":1}"#,
            r#"{"t":500,"x":0.3,"y":0.2,"up":3}"#,
        ]);
    }

    #[test]
    fn the_recorders_own_controls_are_not_clicked_in_the_video() {
        // It worked down there, went up to the mark button, pressed it, and
        // went back to press something of the take.
        let mut r = raw(&[
            (10_000, 300.0, 400.0, 0),
            (10_500, 400.0, 300.0, 0),
            (10_516, 450.0, 100.0, 0),
            (10_532, 500.0, 5.0, 0),
            (10_700, 500.0, 5.0, 1),
            (10_760, 501.0, 5.0, 1),
            (10_780, 501.0, 5.0, 0),
            (12_000, 300.0, 400.0, 1),
            (12_080, 300.0, 400.0, 0),
        ]);
        r.own.push(10_706_000);
        r.marks.push(10_720_000);
        r.marks.push(12_500_000);
        let all = lines(&r, &clock(Pauses::default()), &FULL, 4000);
        let with = |what: &str| all.iter().filter(|l| l.contains(what)).cloned().collect::<Vec<_>>();
        assert_eq!(with("down"), [r#"{"t":2000,"x":0.3,"y":0.8,"down":1}"#], "{all:?}");
        assert_eq!(with("up").len(), 1);
        // The pointer is still seen going there; the mark is about what it
        // was doing, and one made with the keys is about where it is.
        assert!(all.iter().any(|l| l.contains(r#""x":0.501,"y":0.01"#)), "{all:?}");
        assert_eq!(with("mark"), [r#"{"t":720,"mark":[0.3,0.8]}"#, r#"{"t":2500,"mark":1}"#]);
        // Where the control is, for who looks for what was worked on.
        assert_eq!(with("own"), [r#"{"t":706,"own":[0.5,0.01]}"#, r#"{"t":2000,"x":0.3,"y":0.8,"down":1}"#]);
        // Nothing was pressed: a control used some other way.
        r.own = vec![13_500_000];
        assert_eq!(lines(&r, &clock(Pauses::default()), &FULL, 4000).iter().filter(|l| l.contains("down")).count(), 2);
    }

    #[test]
    fn keys_are_where_they_were_pressed_and_only_inside() {
        let mut p = Pauses::default();
        p.set(true, 11 * S);
        p.set(false, 12 * S);
        let mut r = Raw::default();
        let v = json!({"teclas": [[9 * S, "a"], [10_500_000, "b"], [11_500_000, "c"], [12_500_000, 0x70, 0, 4, false], [30 * S, "d"]]});
        r.keys = keys::batch(&v, keys::Mode::All);
        assert_eq!(lines(&r, &clock(p), &FULL, 4000), [r#"{"t":500,"text":"b"}"#, r#"{"t":1500,"key":"p","mods":"ctrl"}"#]);
    }

    #[test]
    fn a_pause_leaves_no_gap() {
        let mut p = Pauses::default();
        p.set(true, 11 * S);
        p.set(false, 20 * S);
        let r = raw(&[(10_900, 100.0, 0.0, 1), (12_000, 200.0, 0.0, 1), (13_000, 500.0, 0.0, 0), (20_500, 600.0, 0.0, 0)]);
        assert_eq!(lines(&r, &clock(p.clone()), &FULL, 9000), [
            r#"{"t":900,"x":0.1,"y":0,"down":1}"#,
            // Let go during the pause, and it went on from there.
            r#"{"t":1000,"x":0.5,"y":0,"up":1}"#,
            r#"{"t":1500,"x":0.6,"y":0}"#,
        ]);
        // Nothing moved after the pause.
        let r = raw(&[(10_900, 100.0, 0.0, 0), (13_000, 500.0, 0.0, 0)]);
        assert_eq!(lines(&r, &clock(p), &FULL, 9000)[1], r#"{"t":1000,"x":0.5,"y":0}"#);
    }

    #[test]
    fn a_window_that_moves_and_grows() {
        let v = View::Window { buffer: [80.0, 80.0, 440.0, 240.0], frame: [100.0, 100.0, 400.0, 200.0] };
        assert_eq!(v.place((100.0, 100.0), None), (0.0, 0.0));
        assert_eq!(v.place((500.0, 300.0), None), (1.0, 1.0));
        // Moved: the same spot of the window is the same spot of the video.
        assert_eq!(v.place((1100.0, 100.0), Some([1080.0, 80.0, 440.0, 240.0])), (0.0, 0.0));
        // Twice as wide: at half the size, centred.
        let wide = Some([80.0, 80.0, 880.0, 240.0]);
        assert_eq!(v.place((80.0 + 440.0, 80.0 + 120.0), wide), (0.5, 0.5));
        let mut r = raw(&[(10_100, 100.0, 100.0, 0), (10_200, 100.0, 100.0, 0), (10_300, 100.0, 100.5, 0)]);
        r.add(&json!({"cajas": [[10 * S, 80, 80, 440, 240], [10_150_000, 60, 80, 440, 240]]}));
        assert_eq!(lines(&r, &clock(Pauses::default()), &v, 9000)[..2], [
            r#"{"t":100,"x":0,"y":0}"#,
            r#"{"t":200,"x":0.05,"y":0}"#,
        ]);
    }

    #[test]
    fn shapes_have_names() {
        let mut r = Raw::default();
        let px = "0".repeat(512);
        r.add(&json!({"formas": [
            {"t": 9 * S, "hx": 0.1, "hy": 0.1, "px": px},
            {"t": 11 * S},
            {"t": 11 * S + 100_000},
            {"t": 12 * S, "px": "what"},
            {"t": 12 * S, "nombre": "what"},
            {"t": 12 * S + 500_000, "nombre": "text"},
            {"t": 13 * S, "hx": 0.1, "hy": 0.1, "px": px},
        ]}));
        assert!(!r.baked);
        r.add(&json!({"horneado": true}));
        r.add(&json!({"puntos": []}));
        assert!(r.baked);
        assert_eq!(lines(&r, &clock(Pauses::default()), &FULL, 9000), [
            r#"{"t":0,"shape":"default"}"#,
            r#"{"t":1000,"shape":"none"}"#,
            r#"{"t":2500,"shape":"text"}"#,
            r#"{"t":3000,"shape":"default"}"#,
        ]);
    }
}
