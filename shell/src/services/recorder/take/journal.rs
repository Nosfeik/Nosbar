//! What a recording needs besides its video, written as it comes: if the bar
//! dies in the middle, the next one makes the project out of it.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};

use super::clock::Pauses;
use super::finish::{Take, RAW_CAMERA};
use super::keys;
use super::log::{Box4, Raw, View};

pub const FILE: &str = "raw.jsonl";

/// A line for each thing. The disk being full is not a reason to stop.
pub struct Journal(Option<File>);

impl Journal {
    /// `take` is still empty: only what is known from the start.
    pub fn new(take: &Take) -> Self {
        let view = match &take.view {
            View::Area(z) => json!({"area": z}),
            View::Window { buffer, frame } => json!({"buffer": buffer, "frame": frame}),
        };
        let mut j = Self(File::create(take.dir.join(FILE)).ok());
        j.line(&json!({
            "written": take.written, "view": view, "scale": take.scale, "theme": take.theme,
            "system": take.system, "mic": take.mic, "camera": take.camera.as_ref().map(|(_, t)| t),
        }));
        j
    }

    pub fn line(&mut self, v: &Value) {
        if let Some(f) = &mut self.0 {
            let _ = f.write_all(format!("{v}\n").as_bytes());
        }
    }

    pub fn pause(&mut self, on: bool, t: i64) {
        self.line(&json!({"pause": on, "t": t}));
    }

    pub fn mark(&mut self, t: i64) {
        self.line(&json!({"mark": t}));
    }

    pub fn own(&mut self, t: i64) {
        self.line(&json!({"own": t}));
    }

    /// The recorder was told to end.
    pub fn told(&mut self, t: i64) {
        self.line(&json!({"ended": t}));
    }

    /// Stopped then, with its mark since `covered`.
    pub fn end(&mut self, stopped: i64, covered: Option<i64>) {
        self.line(&json!({"end": stopped, "covered": covered}));
    }
}

/// The recording that `dir` was, up to where its video goes.
pub fn read(dir: &Path) -> Option<Take> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    // The last line may be half written.
    let mut lines = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let head = lines.next()?;
    let four = |v: &Value| serde_json::from_value::<Box4>(v.clone()).ok();
    let v = &head["view"];
    let view = four(&v["area"])
        .map(View::Area)
        .or_else(|| Some(View::Window { buffer: four(&v["buffer"])?, frame: four(&v["frame"])? }))?;
    let (mut log, mut pauses) = (Raw::default(), Pauses::default());
    // Without an end, until its last picture.
    let (mut stopped, mut covered, mut ended) = (i64::MAX / 4, None, None);
    for v in lines {
        if let (Some(on), Some(t)) = (v["pause"].as_bool(), v["t"].as_i64()) {
            pauses.set(on, t);
        } else if let Some(t) = v["mark"].as_i64() {
            log.marks.push(t);
        } else if let Some(t) = v["own"].as_i64() {
            log.own.push(t);
        } else if let Some(t) = v["end"].as_i64() {
            (stopped, covered) = (t, v["covered"].as_i64());
        } else if let Some(t) = v["ended"].as_i64() {
            ended = Some(t);
        } else if v["keys"].is_array() {
            log.keys.extend(keys::kept(&v));
        } else {
            log.add(&v);
        }
    }
    Some(Take {
        dir: dir.to_owned(),
        written: head["written"].as_i64()?,
        pauses,
        covered,
        stopped,
        ended,
        view,
        scale: head["scale"].as_f64()? as f32,
        theme: head["theme"].as_str()?.into(),
        log,
        system: head["system"] == true,
        mic: head["mic"] == true,
        camera: head["camera"].as_i64().map(|t| (dir.join(RAW_CAMERA), t)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("nosbar-journal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let take = |view| Take {
            dir: dir.clone(),
            written: 5_000_000,
            pauses: Pauses::default(),
            covered: None,
            stopped: 0,
            ended: None,
            view,
            scale: 1.25,
            theme: "Adwaita".into(),
            log: Raw::default(),
            system: true,
            mic: false,
            camera: Some((dir.join(RAW_CAMERA), 5_100_000)),
        };
        let window = View::Window { buffer: [0.5, 1.0, 20.0, 30.0], frame: [2.0, 3.0, 10.0, 11.0] };
        let mut j = Journal::new(&take(window.clone()));
        j.line(&json!({"puntos": [[5_000_000, 1, 2, 0], [6_000_000, 3, 4, 1]]}));
        j.own(6_400_000);
        j.mark(6_500_000);
        let pressed = keys::batch(&json!({"teclas": [[6_600_000, 0xff1b, 27, 0, false]]}), keys::Mode::Shortcuts);
        j.line(&keys::line(&pressed));
        j.pause(true, 7_000_000);
        j.line(&json!({"puntos": [[8_000_000, 9, 9, 0]]}));
        j.pause(false, 9_000_000);
        // Cut in the middle of a line.
        j.0.as_mut().unwrap().write_all(b"{\"mark\": 77").unwrap();
        let t = read(&dir).unwrap();
        assert_eq!((t.covered, t.stopped), (None, i64::MAX / 4));
        assert_eq!((&t.view, t.scale, t.theme.as_str(), t.system, t.mic, t.written), (&window, 1.25, "Adwaita", true, false, 5_000_000));
        assert_eq!(t.camera, Some((dir.join(RAW_CAMERA), 5_100_000)));
        assert!(t.log.keys == pressed);
        assert_eq!((t.log.marks, t.log.own), (vec![6_500_000], vec![6_400_000]));
        assert_eq!((t.pauses.squeeze(8_000_000), t.pauses.squeeze(9_000_000)), (None, Some(7_000_000)));
        let area = View::Area([1.0, 2.0, 3.0, 4.0]);
        let mut j = Journal::new(&take(area.clone()));
        assert_eq!(read(&dir).unwrap().view, area);
        // One that was stopped has its end.
        j.end(9_500_000, Some(9_600_000));
        let t = read(&dir).unwrap();
        assert_eq!((t.stopped, t.covered, t.ended), (9_500_000, Some(9_600_000), None));
        j.told(9_700_000);
        assert_eq!(read(&dir).unwrap().ended, Some(9_700_000));
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(read(&dir).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(read(&dir).is_none());
    }
}
