//! From what was recorded to a project: match the clocks, cut the ends, and
//! write what the editor opens. Nothing is encoded again.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::super::project::{self, CameraLook, Clip, Piece, Project};
use super::clock::{self, Clock, Pauses};
use super::log::{self, Box4, Raw, View};
use super::shape::Theme;
use crate::services::{prefs, util};

pub const VIDEO: &str = "screen.mkv";
pub const CAMERA: &str = "camera.mkv";
pub const POINTER: &str = "cursor.jsonl";
/// As the recorder left it, until it becomes `VIDEO`.
pub const RAW: &str = "raw.mkv";
pub const RAW_CAMERA: &str = "raw-camera.mkv";
pub const FPS: f32 = 60.0;

/// The one with the project has the id 1.
const CLIP: u32 = 1;

/// Everything of a recording that already ended.
pub struct Take {
    pub dir: PathBuf,
    /// When the recorder wrote its first frame.
    pub written: i64,
    pub pauses: Pauses,
    /// When the mark that only the video has went up.
    pub covered: Option<i64>,
    /// When it was stopped.
    pub stopped: i64,
    /// When the recorder was told to end, whose last picture is of then.
    pub ended: Option<i64>,
    pub view: View,
    pub scale: f32,
    pub theme: String,
    pub log: Raw,
    pub system: bool,
    pub mic: bool,
    pub camera: Option<(PathBuf, i64)>,
}

/// What ffprobe says of a file, in µs and pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Probe {
    size: (u32, u32),
    /// Of the file, and of its first picture.
    start: i64,
    first: i64,
    len: i64,
}

fn micros(text: &str) -> Option<i64> {
    text.trim().parse::<f64>().ok().map(|s| (s * 1e6).round() as i64)
}

fn probe(file: &Path) -> Result<Probe, String> {
    let out = util::command("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-read_intervals", "%+#1"])
        .args(["-show_entries", "stream=width,height:format=start_time,duration:packet=pts_time", "-of", "json"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    parse(&out.stdout, || last(file)).ok_or_else(|| {
        let e = String::from_utf8_lossy(&out.stderr);
        format!("ffprobe: {}", e.lines().last().unwrap_or("no video"))
    })
}

/// When the last picture is, for a file nobody closed: it doesn't say how
/// long it is.
fn last(file: &Path) -> Option<i64> {
    last_after(file, 0)
}

/// The same, looking only from `from` on, which is quick for a long one.
fn last_after(file: &Path, from: i64) -> Option<i64> {
    let from = format!("{:.3}%", from.max(0) as f64 / 1e6);
    let out = util::command("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-read_intervals", &from, "-show_entries", "packet=pts_time", "-of", "csv=p=0"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| micros(l.trim_end_matches(','))).max()
}

fn parse(json: &[u8], last: impl Fn() -> Option<i64>) -> Option<Probe> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let s = &v["streams"][0];
    let time = |v: &serde_json::Value| micros(v.as_str()?);
    let start = time(&v["format"]["start_time"])?;
    Some(Probe {
        size: (s["width"].as_u64()? as u32, s["height"].as_u64()? as u32),
        start,
        first: time(&v["packets"][0]["pts_time"]).unwrap_or(start),
        len: time(&v["format"]["duration"]).or_else(|| Some(last()? - start))?,
    })
}

fn ffmpeg(args: &[&str]) -> Result<std::process::Output, String> {
    let out = util::command("ffmpeg").args(args).stdin(Stdio::null()).output().map_err(|e| format!("ffmpeg: {e}"))?;
    if out.status.success() {
        return Ok(out);
    }
    let e = String::from_utf8_lossy(&out.stderr);
    Err(format!("ffmpeg: {}", e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed")))
}

/// The side of the tiny pictures the end is looked at in.
const SIDE: usize = 5;

/// How much of the end is looked at, µs.
const TAIL: i64 = 3_000_000;
/// The mark is up for less than this: something longer is not it.
const LONGEST: i64 = 1_500_000;

/// Where the colour that marks the end begins, on the time of the file.
/// `whole`: it fills the picture; a window that changed size has bands.
fn mark(file: &Path, p: &Probe, whole: bool) -> Option<i64> {
    let from = format!("{:.3}", (p.start + p.len - TAIL).max(p.start) as f64 / 1e6);
    let look = format!("scale={SIDE}:{SIDE}:flags=area,format=rgb24,showinfo");
    let out = ffmpeg(&[
        "-v", "info", "-nostats", "-copyts", "-ss", &from, "-i", &file.to_string_lossy(), "-an", "-vf", &look, "-fps_mode", "passthrough", "-f",
        "rawvideo", "-",
    ])
    .ok()?;
    let times: Vec<i64> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter(|l| l.contains("showinfo"))
        .filter_map(|l| micros(l.split_once("pts_time:")?.1.split_whitespace().next()?))
        .collect();
    begins(&out.stdout, &times, whole).filter(|t| p.start + p.len - t < LONGEST)
}

/// The last run of pictures of that colour, if it gets to the end.
fn begins(pictures: &[u8], times: &[i64], whole: bool) -> Option<i64> {
    let ours = |p: &[u8]| {
        let magenta = |c: &[u8]| c[0] > 190 && c[1] < 70 && c[2] > 190;
        let middle = SIDE * SIDE / 2 * 3;
        magenta(&p[middle..middle + 3]) && (!whole || p.chunks_exact(3).filter(|c| magenta(c)).count() * 4 >= SIDE * SIDE * 3)
    };
    let marked: Vec<bool> = pictures.chunks_exact(SIDE * SIDE * 3).map(ours).collect();
    let n = marked.iter().rev().take_while(|m| **m).count();
    (n > 0).then(|| times.get(marked.len() - n).copied()).flatten()
}

/// Left, top, right and bottom to cut, in the video's pixels: even, which is
/// all its colours allow.
type Cut = [u32; 4];

/// What of the window's buffer is not the window (its shadow).
fn margins(buffer: Box4, frame: Box4, (w, h): (u32, u32)) -> Cut {
    let side = |i: usize, size: u32| {
        let k = size as f64 / buffer[i + 2].max(1.0);
        let even = |v: f64| ((v.max(0.0) / 2.0).round() * 2.0) as u32;
        let before = even((frame[i] - buffer[i]) * k);
        let after = even((buffer[i] + buffer[i + 2] - frame[i] - frame[i + 2]) * k);
        // A window that says nonsense is left whole.
        if before + after + 16 > size { (0, 0) } else { (before, after) }
    };
    let ((l, r), (t, b)) = (side(0, w), side(1, h));
    [l, t, r, b]
}

/// Cut the end (and the shadow of a window) without touching the pictures.
fn copy(raw: &Path, out: &Path, len: i64, cut: Cut) -> Result<(), String> {
    let end = format!("{:.6}", len.max(0) as f64 / 1e6);
    let (raw, out) = (raw.to_string_lossy(), out.to_string_lossy());
    let filter = format!(
        "h264_metadata=crop_left={}:crop_top={}:crop_right={}:crop_bottom={}",
        cut[0], cut[1], cut[2], cut[3]
    );
    let mut args = vec!["-v", "error", "-y", "-i", &raw, "-map", "0", "-c", "copy", "-t", &end];
    if cut != Cut::default() {
        args.extend(["-bsf:v", &filter]);
    }
    args.push(&out);
    ffmpeg(&args).map(drop)
}

impl Take {
    /// Write the project. The recorder's own files go only when all is there.
    pub fn finish(self) -> Result<Done, String> {
        let raw = self.dir.join(RAW);
        let video = self.dir.join(VIDEO);
        let p = probe(&raw)?;
        let seen = self.covered.and_then(|t| Some((t, mark(&raw, &p, matches!(self.view, View::Area(_)))?)));
        if self.covered.is_some() && seen.is_none() {
            eprintln!("nosbar: recorder: the end mark is not in the video, its clock is a guess");
        }
        let last = || Some((self.ended?, last_after(&raw, p.start + p.len - TAIL)? + clock::LAST_LAG));
        let clock = match seen.or_else(last) {
            Some(seen) => Clock::calibrated(self.pauses.clone(), seen, p.first),
            None => Clock::guessed(self.pauses.clone(), self.written, p.first),
        };
        // Without the mark, or up to the pause it was stopped in.
        let end = seen.map_or(clock.file_time(self.stopped), |(_, at)| at.min(clock.file_time(self.stopped).max(0)));
        let end = end.clamp(p.first + 1, p.start + p.len);
        let cut = match &self.view {
            View::Window { buffer, frame } => margins(*buffer, *frame, p.size),
            View::Area(_) => Cut::default(),
        };
        let left = end - p.start;
        copy(&raw, &video, left, cut)?;
        let want = (p.size.0 - cut[0] - cut[2], p.size.1 - cut[1] - cut[3]);
        let mut size = probe(&video)?.size;
        if cut != Cut::default() && size != want {
            // The encoder works in blocks of 16 and cuts what is left over in
            // the same place: that goes on top.
            let more = |has: u32, want: u32| has.saturating_sub(want);
            copy(&raw, &video, left, [cut[0], cut[1], cut[2] + more(size.0, want.0), cut[3] + more(size.1, want.1)])?;
            size = probe(&video)?.size;
        }
        let view = match &self.view {
            View::Window { buffer, .. } => {
                // The pixels that stayed, back in the desktop's.
                let (kx, ky) = (buffer[2] / p.size.0 as f64, buffer[3] / p.size.1 as f64);
                let frame = [buffer[0] + cut[0] as f64 * kx, buffer[1] + cut[1] as f64 * ky, size.0 as f64 * kx, size.1 as f64 * ky];
                View::Window { buffer: *buffer, frame }
            }
            v => v.clone(),
        };
        let len = (end - p.first) / 1000;
        let lines = log::write(&self.log, &clock, &view, &Theme::load(&self.theme), len);
        save(&self.dir.join(POINTER), &lines)?;
        let camera = self.camera.as_ref().is_some_and(|(file, start)| {
            let from = clock.after(*start) as f64 / 1000.0;
            let r = place_camera(file, &self.dir.join(CAMERA), from, len as f64 / 1000.0);
            r.map_err(|e| eprintln!("nosbar: recorder: {e}")).is_ok()
        });
        let clip = Clip {
            id: CLIP,
            dir: self.dir.to_string_lossy().into_owned(),
            file: VIDEO.into(),
            width: size.0,
            height: size.1,
            fps: FPS,
            len: len as u64,
            system: self.system.then_some(0),
            mic: self.mic.then_some(self.system as u32),
            camera,
            cursor: true,
            scale: self.scale,
            voice: Default::default(),
            baked: self.log.baked,
            still: None,
        };
        write_project(&self.dir, clip)?;
        for f in [raw.clone(), first_frame(&raw), self.dir.join(super::journal::FILE)].iter().chain(self.camera.as_ref().map(|c| &c.0)) {
            let _ = std::fs::remove_file(f);
        }
        Ok(Done { secs: len as u64 / 1000, camera_lost: self.camera.is_some() && !camera, dir: self.dir })
    }
}

/// A project on disk.
#[derive(Debug, PartialEq)]
pub struct Done {
    pub dir: PathBuf,
    pub secs: u64,
    pub camera_lost: bool,
}

/// Where gpu-screen-recorder says when it wrote the first frame.
pub fn first_frame(raw: &Path) -> PathBuf {
    let mut name = raw.as_os_str().to_owned();
    name.push(".ts");
    name.into()
}

/// The moment in that file, on the monotonic clock.
pub fn written(text: &str) -> Option<i64> {
    text.lines().filter_map(|l| l.split('\t').next()?.trim().parse().ok()).next()
}

/// Its first picture is `from` seconds into the video.
fn place_camera(raw: &Path, out: &Path, from: f64, len: f64) -> Result<(), String> {
    let (raw, out) = (raw.to_string_lossy(), out.to_string_lossy());
    let (from, len) = (format!("{from:.3}"), format!("{:.3}", (len - from).max(0.0)));
    ffmpeg(&["-v", "error", "-y", "-itsoffset", &from, "-i", &raw, "-c", "copy", "-t", &len, &out]).map(drop)
}

/// Whole or not at all: the editor may be looking.
fn save(file: &Path, text: &str) -> Result<(), String> {
    let new = file.with_extension("new");
    std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// How it starts: its microphone as the settings say. The recording has it as
/// it came; both can be changed in the editor.
fn fresh(mut clip: Clip, set: &prefs::Recorder) -> (Clip, Piece) {
    let mut piece = Piece { clip: clip.id, to: clip.len, ..Piece::default() };
    if clip.mic.is_some() {
        (clip.voice.clean, piece.mic_volume) = (set.mic_clean, set.mic_gain.clamp(0.0, 2.0));
    }
    (clip, piece)
}

/// How its camera starts: as always, with the halo and what it does with a
/// zoom that the settings want.
fn look(set: &prefs::Recorder) -> CameraLook {
    let react = if set.camera_zoom == "off" { String::new() } else { set.camera_zoom.clone() };
    CameraLook { halo: set.halo, react, ..CameraLook::default() }
}

/// The recording as it is, whole: one clip, one piece, and the zooms that
/// were asked for while it lasted.
fn write_project(dir: &Path, clip: Clip) -> Result<(), String> {
    let set = &prefs::get().recorder;
    let (clip, piece) = fresh(clip, set);
    let zooms = super::super::render::marked(&clip, set.zoom);
    let mut p = Project { version: project::VERSION, clips: vec![clip], timeline: vec![piece], zooms, motion: set.motion.clone(), camera: look(set), blur: set.zoom_blur.clamp(0.0, 1.0), fresh: true, ..Project::default() };
    // Like the last one that was edited, or with the look that was picked.
    if !super::super::looks::start(&mut p, set) {
        super::super::formats::start(&mut p, &set.format);
    }
    let text = serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?;
    save(&dir.join(project::FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_mark_at_the_end() {
        let of = |c: [u8; 3]| c.repeat(SIDE * SIDE);
        let (a, m) = (of([20, 200, 90]), of([236, 6, 240]));
        let times = [100, 200, 300, 400, 500];
        let begins = |p: &[Vec<u8>], whole| begins(&p.concat(), &times, whole);
        assert_eq!(begins(&[a.clone(), m.clone(), a.clone(), m.clone(), m.clone()], true), Some(400));
        // Something of that colour that is not the end.
        assert_eq!(begins(&[a.clone(), m.clone(), a.clone()], true), None);
        assert_eq!(begins(&[], true), None);
        // A corner that is not covered.
        let mut corner = m.clone();
        corner[..9].fill(0);
        assert_eq!(begins(&[a.clone(), corner, m.clone()], true), Some(200));
        // A window that is wider now, with bands over and under it.
        let mut bands = m;
        bands[..SIDE * 6].fill(0);
        bands[SIDE * 9..].fill(0);
        assert_eq!(begins(&[a.clone(), bands.clone()], false), Some(200));
        assert_eq!(begins(&[a, bands], true), None);
    }

    #[test]
    fn cuts_the_shadow_of_a_window() {
        let (buffer, frame) = ([75.0, 75.0, 1050.0, 650.0], [100.0, 97.0, 1000.0, 600.0]);
        assert_eq!(margins(buffer, frame, (1400, 866)), [34, 30, 34, 38]);
        // Without one there is nothing to cut.
        assert_eq!(margins(frame, frame, (1334, 800)), [0; 4]);
        assert_eq!(margins(buffer, [0.0, 0.0, 9000.0, 1.0], (1400, 866)), [0, 0, 0, 0]);
    }

    #[test]
    fn reads_what_the_programs_say() {
        let json = br#"{"packets":[{"pts_time":"0.017000"}],"streams":[{"width":2560,"height":1600}],"format":{"start_time":"0.003000","duration":"11.774000"}}"#;
        let parse = |json| parse(json, || Some(1_000_000));
        assert_eq!(parse(json), Some(Probe { size: (2560, 1600), start: 3000, first: 17_000, len: 11_774_000 }));
        // A recorder that was killed.
        let json = br#"{"packets":[{"pts_time":"0.017000"}],"streams":[{"width":2,"height":2}],"format":{"start_time":"0.003000"}}"#;
        assert_eq!(parse(json).unwrap().len, 997_000);
        assert_eq!(parse(b"{}"), None);
        assert_eq!(written("monotonic_microsec\trealtime_microsec\n1306496299\t1766695000000000\n"), Some(1_306_496_299));
        assert_eq!(written("monotonic_microsec\trealtime_microsec\n"), None);
        assert_eq!(first_frame(Path::new("/v/raw.mkv")), Path::new("/v/raw.mkv.ts"));
    }

    #[test]
    fn the_project_is_one_clip_and_one_piece() {
        let dir = std::env::temp_dir().join(format!("nosbar-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = Clip { id: CLIP, dir: dir.to_string_lossy().into(), file: VIDEO.into(), len: 4200, mic: Some(0), ..Clip::default() };
        write_project(&dir, clip.clone()).unwrap();
        let (clip, piece) = fresh(clip, &prefs::Prefs::default().recorder);
        assert_eq!((clip.voice.clean, &piece), (true, &Piece { clip: CLIP, to: 4200, ..Piece::default() }));
        let p: Project = serde_json::from_str(&std::fs::read_to_string(dir.join(project::FILE)).unwrap()).unwrap();
        assert_eq!((p.version, p.clips, p.timeline), (project::VERSION, vec![clip.clone()], vec![piece]));
        let set = prefs::Recorder { mic_gain: 1.5, mic_clean: false, ..Default::default() };
        let (loud, piece) = fresh(clip.clone(), &set);
        assert_eq!((loud.voice.clean, piece.mic_volume, piece.system_volume), (false, 1.5, 1.0));
        assert_eq!(fresh(Clip { mic: None, ..clip }, &set).1.mic_volume, 1.0);
        assert_eq!((p.cursor, p.frame, p.zooms.len()), Default::default());
        assert!(p.fresh, "the editor has not seen it");
        assert_eq!(p.blur, 0.4);
        assert_eq!(p.camera, CameraLook { halo: true, react: "shrink".into(), ..CameraLook::default() });
        assert_eq!(look(&prefs::Recorder { camera_zoom: "off".into(), ..Default::default() }), CameraLook::default());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The whole ending, on a video made here: a clock that is off by a known
    /// amount, sound, a camera and a mark at the end.
    #[test]
    fn a_take_becomes_a_project() {
        if util::command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("nosbar-take-{}.{}", std::process::id(), project::EXT));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |f: &str| dir.join(f).to_string_lossy().into_owned();
        // Two seconds of gray, and the mark from 2.0 on.
        let picture = "color=gray:s=320x200:r=60:d=2.4,format=yuv420p,drawbox=color=0xff00ff:t=fill:enable='gte(t,1.999)'";
        ffmpeg(&[
            "-v", "error", "-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", "sine=d=2.4", "-map", "0", "-map", "1", "-c:v", "libx264", "-bf", "0", "-g",
            "60", "-c:a", "libopus", &path(RAW),
        ])
        .unwrap();
        ffmpeg(&["-v", "error", "-f", "lavfi", "-i", "color=red:s=64x48:r=30:d=3", "-c:v", "libx264", "-bf", "0", &path(RAW_CAMERA)]).unwrap();
        std::fs::write(first_frame(&dir.join(RAW)), "x").unwrap();
        const S: i64 = 1_000_000;
        let mut log = Raw::default();
        log.add(&serde_json::json!({"puntos": [[100 * S, 160.0, 100.0, 0], [101 * S, 320.0, 100.0, 1]]}));
        log.marks.push(100 * S + 500_000);
        let take = Take {
            dir: dir.clone(),
            written: 100 * S,
            pauses: Pauses::default(),
            covered: Some(102 * S),
            ended: None,
            stopped: 102 * S,
            view: View::Area([0.0, 0.0, 320.0, 200.0]),
            scale: 1.0,
            theme: "none".into(),
            log,
            system: false,
            mic: true,
            camera: Some((dir.join(RAW_CAMERA), 100 * S + 50_000)),
        };
        let done = take.finish().unwrap();
        let p: Project = serde_json::from_str(&std::fs::read_to_string(dir.join(project::FILE)).unwrap()).unwrap();
        let c = &p.clips[0];
        assert_eq!(done, Done { dir: dir.clone(), secs: c.len / 1000, camera_lost: false });
        assert!((1980..=2020).contains(&c.len), "{}", c.len);
        assert_eq!((c.width, c.height, c.system, c.mic, c.camera), (320, 200, None, Some(0), true));
        // The zoom key was pressed: its zoom is there, and it is the user's.
        assert_eq!(p.zooms.iter().map(|z| (z.clip, z.auto, z.at < 500)).collect::<Vec<_>>(), [(CLIP, false, true)]);
        let end = |f: &str| {
            let p = probe(&dir.join(f)).unwrap();
            (p.first, p.start + p.len)
        };
        assert!((1_950_000..2_060_000).contains(&end(VIDEO).1), "{:?}", end(VIDEO));
        assert!((40_000..=60_000).contains(&end(CAMERA).0) && end(CAMERA).1 < 2_040_000, "{:?}", end(CAMERA));
        let lines: Vec<serde_json::Value> =
            std::fs::read_to_string(dir.join(POINTER)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert!(lines[2]["t"].as_i64().unwrap().abs_diff(1000) < 20 && lines[2]["down"] == 1 && lines[2]["x"] == 1.0, "{lines:?}");
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [CAMERA, POINTER, project::FILE, VIDEO]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
