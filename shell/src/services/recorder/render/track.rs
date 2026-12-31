//! The pointer of a recording: its log (`cursor.jsonl`), the calmer path it
//! is drawn along, its clicks and its shapes. Times in ms of the clip,
//! places in 0..1 of the recording.

use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    t: f64,
    x: Option<f32>,
    y: Option<f32>,
    down: Option<u8>,
    up: Option<u8>,
    shape: Option<String>,
    mark: Option<serde_json::Value>,
    own: Option<[f32; 2]>,
    key: Option<String>,
    mods: String,
    rep: bool,
    text: Option<String>,
}

/// A key, or what was typed (`take::keys`).
#[derive(Clone, PartialEq)]
pub enum What {
    Key { name: String, mods: String, rep: bool },
    Text(String),
}

#[derive(Clone, PartialEq)]
pub struct Pressed {
    pub t: f64,
    pub what: What,
}

/// Not what it says, wherever a log may be printed.
impl std::fmt::Debug for Pressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pressed({})", self.t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub down: f64,
    /// When it was let go; as `down` until it is.
    pub up: f64,
    pub x: f32,
    pub y: f32,
}

/// The log as it was written.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Log {
    pub moves: Vec<(f64, [f32; 2])>,
    pub clicks: Vec<Click>,
    /// When the zoom key was pressed, and what for if it is not where the
    /// pointer is: it was pressed on the recorder's own controls.
    pub marks: Vec<(f64, Option<[f32; 2]>)>,
    pub shapes: Vec<(f64, String)>,
    /// When and where one of the recorder's own controls was pressed.
    pub own: Vec<(f64, [f32; 2])>,
    pub keys: Vec<Pressed>,
}

/// What is around a place on the recorder's controls that is them too, in
/// parts of the recording.
const CONTROL: [f32; 2] = [0.1, 0.05];
/// The control says it was pressed this long after it was, at most.
const LATE: f64 = 1300.0;

fn beside(a: [f32; 2], b: [f32; 2]) -> bool {
    (0..2).all(|k| (a[k] - b[k]).abs() <= CONTROL[k])
}

/// Two samples this far apart (ms): it stood still in between.
const STILL: f64 = 50.0;

impl Log {
    pub fn parse(text: &str) -> Log {
        let mut out = Log::default();
        let mut held: Vec<(u8, usize)> = vec![];
        let mut last = 0.0f64;
        for line in text.lines() {
            // A recording that was cut short ends in half a line.
            let Ok(e) = serde_json::from_str::<Entry>(line) else { continue };
            if !e.t.is_finite() || e.t < 0.0 {
                continue;
            }
            let t = e.t.max(last);
            last = t;
            if let (Some(x), Some(y)) = (e.x.filter(|v| v.is_finite()), e.y.filter(|v| v.is_finite())) {
                out.moves.push((t, [x, y]));
            }
            if let Some(b) = e.down {
                let [x, y] = out.moves.last().map_or([0.5; 2], |m| m.1);
                held.push((b, out.clicks.len()));
                out.clicks.push(Click { down: t, up: t, x, y });
            }
            if let Some(b) = e.up {
                if let Some(i) = held.iter().position(|h| h.0 == b) {
                    out.clicks[held.remove(i).1].up = t;
                }
            }
            if let Some(s) = e.shape {
                out.shapes.push((t, s));
            }
            if let Some(name) = e.key.filter(|k| !k.is_empty()) {
                out.keys.push(Pressed { t, what: What::Key { name, mods: e.mods, rep: e.rep } });
            }
            if let Some(text) = e.text {
                out.keys.push(Pressed { t, what: What::Text(text) });
            }
            if let Some(m) = e.mark {
                let about = serde_json::from_value(m).ok();
                // It says what for when it was made on the controls.
                if let Some(p) = out.moves.last().filter(|_| about.is_some()).map(|m| m.1) {
                    out.note_own(t, p);
                }
                out.marks.push((t, about));
            }
            if let Some(p) = e.own.filter(|p| p.iter().all(|v| v.is_finite())) {
                out.note_own(t, p);
            }
        }
        out
    }

    fn note_own(&mut self, t: f64, p: [f32; 2]) {
        if !self.own.contains(&(t, p)) {
            self.own.push((t, p));
        }
    }

    /// `p` is where the recorder's own controls are.
    pub fn on_own(&self, p: [f32; 2]) -> bool {
        self.own.iter().any(|o| beside(o.1, p))
    }

    /// A click on them, which is not one of the recording.
    pub fn is_own(&self, c: &Click) -> bool {
        self.own.iter().any(|(t, p)| (c.down - 100.0..=c.up.max(c.down) + LATE).contains(t) && beside(*p, [c.x, c.y]))
    }

    /// Where it was at `t`, as recorded.
    pub fn at(&self, t: f64) -> [f32; 2] {
        let i = self.moves.partition_point(|m| m.0 <= t);
        let Some(&(t1, b)) = self.moves.get(i) else {
            return self.moves.last().map_or([0.5; 2], |m| m.1);
        };
        let Some(&(t0, a)) = i.checked_sub(1).and_then(|i| self.moves.get(i)) else { return b };
        // Only changes are logged: after a pause it left just before the
        // next sample, not slowly since the last one.
        let t0 = if t1 - t0 > STILL { t1 - 16.0 } else { t0 };
        let k = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0) as f32;
        [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
    }
}

/// The path is kept every this many ms.
pub const STEP: f64 = 8.0;

/// The log ready to be drawn.
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub log: Log,
    path: Vec<[f32; 2]>,
}

/// A bell over `v`, `sigma` samples wide, without moving anything in time
/// (three boxes: as good as the real one here, whatever the width). The ends
/// go on as they are.
pub fn soften(v: &mut [[f32; 2]], sigma: f64) {
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    if r == 0 || v.len() < 3 {
        return;
    }
    let n = v.len();
    let mut src = v.to_vec();
    for _ in 0..3 {
        let get = |i: i64| src[i.clamp(0, n as i64 - 1) as usize];
        let mut sum = [0f64; 2];
        for i in -(r as i64)..=r as i64 {
            let p = get(i);
            sum = [sum[0] + p[0] as f64, sum[1] + p[1] as f64];
        }
        let k = 1.0 / (2 * r + 1) as f64;
        for (i, o) in v.iter_mut().enumerate() {
            *o = [(sum[0] * k) as f32, (sum[1] * k) as f32];
            let (a, b) = (get(i as i64 - r as i64), get(i as i64 + r as i64 + 1));
            sum = [sum[0] + b[0] as f64 - a[0] as f64, sum[1] + b[1] as f64 - a[1] as f64];
        }
        src.copy_from_slice(v);
    }
}

/// A click pulls the path back to where it happened, this long before and
/// after it (ms).
const PULL: f64 = 240.0;

impl Track {
    /// `smooth`: 0 the path as recorded, 1 the calmest.
    pub fn new(log: Log, len: f64, smooth: f32) -> Track {
        if log.moves.is_empty() {
            return Track { log, path: vec![] };
        }
        let end = len.max(log.moves[log.moves.len() - 1].0).min(24.0 * 3_600_000.0);
        let n = (end / STEP).ceil() as usize + 1;
        let mut path: Vec<[f32; 2]> = (0..n).map(|i| log.at(i as f64 * STEP)).collect();
        let smooth = if smooth.is_finite() { smooth.clamp(0.0, 1.0) as f64 } else { 0.0 };
        if smooth > 0.0 {
            soften(&mut path, smooth * 130.0 / STEP);
            Self::pull(&log, &mut path);
        }
        Track { log, path }
    }

    /// A smoothed path cuts corners, and a button pressed beside where it
    /// was pressed looks broken: give back what is missing at every click.
    fn pull(log: &Log, path: &mut [[f32; 2]]) {
        let mut add = vec![[0f32; 3]; path.len()];
        let ends = log.clicks.iter().flat_map(|c| if c.up - c.down > STEP { vec![c.down, c.up] } else { vec![c.down] });
        for t in ends {
            let (want, have) = (log.at(t), Self::on(path, t));
            let miss = [want[0] - have[0], want[1] - have[1]];
            let (a, b) = (((t - PULL) / STEP).ceil().max(0.0) as usize, ((t + PULL) / STEP) as usize);
            for (i, o) in add.iter_mut().enumerate().take(b + 1).skip(a) {
                let u = ((i as f64 * STEP - t) / PULL).clamp(-1.0, 1.0);
                let w = (0.5 + 0.5 * (u * std::f64::consts::PI).cos()) as f32;
                // On a click only that click counts, whatever is around it.
                let g = w / (1.001 - w);
                *o = [o[0] + miss[0] * g * w, o[1] + miss[1] * g * w, o[2] + g];
            }
        }
        for (p, a) in path.iter_mut().zip(&add) {
            if a[2] > 1e-6 {
                *p = [p[0] + a[0] / a[2], p[1] + a[1] / a[2]];
            }
        }
    }

    fn on(path: &[[f32; 2]], t: f64) -> [f32; 2] {
        let u = (t.max(0.0) / STEP).min(path.len() as f64 - 1.0);
        let i = u as usize;
        let (a, b) = (path[i], path[(i + 1).min(path.len() - 1)]);
        let k = u.fract() as f32;
        [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
    }

    pub fn is_empty(&self) -> bool {
        self.path.is_empty()
    }

    /// Where the pointer is drawn at `t`.
    pub fn at(&self, t: f64) -> [f32; 2] {
        if self.path.is_empty() { [0.5; 2] } else { Self::on(&self.path, t) }
    }

    /// Its shape at `t` and since when.
    pub fn shape(&self, t: f64) -> (&str, f64) {
        let i = self.log.shapes.partition_point(|s| s.0 <= t);
        i.checked_sub(1).map_or(("default", 0.0), |i| (self.log.shapes[i].1.as_str(), self.log.shapes[i].0))
    }

    /// The clicks whose button went down in `from..=to`.
    pub fn clicks(&self, from: f64, to: f64) -> &[Click] {
        let c = &self.log.clicks;
        &c[c.partition_point(|c| c.down < from)..c.partition_point(|c| c.down <= to)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_and_never_printed() {
        let log = Log::parse("{\"t\":1,\"key\":\"p\",\"mods\":\"ctrl\"}\n{\"t\":2,\"text\":\"secret\"}\n{\"t\":3,\"key\":\"left\",\"rep\":true}\n");
        assert_eq!(log.keys.len(), 3);
        assert!(log.keys[0].what == What::Key { name: "p".into(), mods: "ctrl".into(), rep: false });
        assert!(log.keys[1].what == What::Text("secret".into()) && log.moves.is_empty());
        assert!(!format!("{log:?}").contains("secret"));
    }

    fn line(points: &[(f64, f32, f32)]) -> Log {
        Log { moves: points.iter().map(|p| (p.0, [p.1, p.2])).collect(), ..Default::default() }
    }

    #[test]
    fn knows_where_the_recorders_controls_are() {
        let log = Log::parse(
            "{\"t\":10,\"x\":0.5,\"y\":0.01}\n{\"t\":20,\"mark\":[0.3,0.8]}\n{\"t\":500,\"x\":0.2,\"y\":0.6,\"down\":1}\n\
             {\"t\":600,\"mark\":1}\n{\"t\":900,\"own\":[0.7,0]}\n{\"t\":950,\"own\":\"?\"}",
        );
        // What a mark is about says it was made on them; one by key does not.
        assert_eq!(log.own, [(20.0, [0.5, 0.01]), (900.0, [0.7, 0.0])]);
        assert_eq!(log.marks, [(20.0, Some([0.3, 0.8])), (600.0, None)]);
        assert!(log.on_own([0.55, 0.03]) && log.on_own([0.75, 0.0]) && !log.on_own([0.5, 0.2]));
        assert!(!log.is_own(&log.clicks[0]));
        assert!(log.is_own(&Click { down: 850.0, up: 880.0, x: 0.7, y: 0.01 }));
    }

    #[test]
    fn reads_the_log_and_skips_what_is_broken() {
        let log = Log::parse(
            "{\"t\":0,\"x\":0.5,\"y\":0.25}\n{\"t\":10,\"x\":0.6,\"y\":0.25,\"down\":1}\nnonsense\n{\"t\":90,\"x\":0.6,\"y\":0.3,\"up\":1}\n\
             {\"t\":100,\"shape\":\"text\"}\n{\"t\":120,\"mark\":1}\n{\"t\":130,\"x\":0.1,\"y\":0.1,\"down\":3}\n{\"t\":200,\"x\":0.",
        );
        assert_eq!(log.moves.len(), 4);
        assert_eq!(log.clicks, [Click { down: 10.0, up: 90.0, x: 0.6, y: 0.25 }, Click { down: 130.0, up: 130.0, x: 0.1, y: 0.1 }]);
        assert_eq!((log.marks.clone(), log.shapes.clone()), (vec![(120.0, None)], vec![(100.0, "text".to_string())]));
        let t = Track::new(log, 1000.0, 0.0);
        assert_eq!((t.shape(99.0).0, t.shape(100.0).0, t.shape(900.0).0), ("default", "text", "text"));
        assert_eq!(t.clicks(5.0, 20.0).len(), 1);
    }

    #[test]
    fn it_stands_still_between_far_samples() {
        let log = line(&[(0.0, 0.1, 0.1), (8.0, 0.2, 0.1), (1000.0, 0.8, 0.1)]);
        assert!((log.at(4.0)[0] - 0.15).abs() < 1e-5);
        assert_eq!(log.at(500.0)[0], 0.2);
        assert!((log.at(992.0)[0] - 0.5).abs() < 1e-5);
        assert_eq!((log.at(-5.0)[0], log.at(5000.0)[0]), (0.1, 0.8));
    }

    /// How much a path shakes: the sum of its changes of direction.
    fn shake(t: &Track) -> f32 {
        let p: Vec<f32> = (0..250).map(|i| t.at(i as f64 * 8.0)[1]).collect();
        p.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).sum()
    }

    #[test]
    fn smoothing_takes_the_shake_out_and_no_time() {
        let hand: Vec<_> = (0..250).map(|i| (i as f64 * 8.0, i as f32 / 250.0, 0.5 + if i % 2 == 0 { 0.004 } else { -0.004 })).collect();
        let raw = Track::new(line(&hand), 2000.0, 0.0);
        let calm = Track::new(line(&hand), 2000.0, 0.6);
        assert!(shake(&calm) < shake(&raw) / 50.0);
        // A steady move is where it was, neither late nor early.
        assert!((calm.at(1000.0)[0] - 0.5).abs() < 2e-3);
        assert!(Track::new(line(&hand), 2000.0, 1.0).at(1000.0)[0].is_finite());
    }

    #[test]
    fn a_click_happens_where_it_was_pressed() {
        // A sharp corner with a click on it.
        let mut log = line(&[]);
        for i in 0..100 {
            log.moves.push((i as f64 * 8.0, [0.2 + 0.005 * i as f32, 0.2]));
        }
        for i in 100..200 {
            log.moves.push((i as f64 * 8.0, [0.695, 0.2 + 0.005 * (i - 99) as f32]));
        }
        let plain = Track::new(log.clone(), 1600.0, 1.0);
        let corner = log.at(792.0);
        let off = |p: [f32; 2]| ((p[0] - corner[0]).powi(2) + (p[1] - corner[1]).powi(2)).sqrt();
        assert!(off(plain.at(792.0)) > 0.02);
        log.clicks = vec![Click { down: 792.0, up: 800.0, x: corner[0], y: corner[1] }, Click { down: 900.0, up: 900.0, x: 0.695, y: log.at(900.0)[1] }];
        let t = Track::new(log.clone(), 1600.0, 1.0);
        assert!(off(t.at(792.0)) < 2e-3, "{}", off(t.at(792.0)));
        // And it gets there without a jump.
        let steps: Vec<f32> = (0..200).map(|i| { let (a, b) = (t.at(i as f64 * 8.0), t.at(i as f64 * 8.0 + 8.0)); ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() }).collect();
        assert!(steps.iter().all(|s| *s < 0.02), "{steps:?}");
    }
}
