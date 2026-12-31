//! The webcam of a recording, in its own file and on the clock of the video.
//!
//! One ffmpeg reads the camera, another one encodes. In between, 30 times a
//! second of recorded time, goes the last picture that came: the camera can
//! skip or repeat what it wants and a pause is simply not there.

use std::io::{BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::clock::{now, Pauses};
use super::look;
use super::modes::{self, Mode, USUAL};
use crate::services::util;

/// Another source instead of the camera, as ffmpeg input arguments (tests).
/// `{size}` and `{fps}` in it are what was asked for.
const INSTEAD: &str = "NOSBAR_REC_CAMERA";
/// The light goes on and it adjusts to it.
const WARM_UP: Duration = Duration::from_secs(6);

/// A camera of this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub path: String,
    pub name: String,
}

/// The cameras, from what the kernel says of them: none is opened.
pub fn devices() -> Vec<Device> {
    list(Path::new("/sys/class/video4linux"))
}

fn list(root: &Path) -> Vec<Device> {
    let text = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default().trim().to_owned();
    let mut found: Vec<(u32, Device)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let node = e.file_name().into_string().ok()?;
            let number = node.strip_prefix("video")?.parse().ok()?;
            // Each camera has more nodes (its metadata): the first is the picture.
            if text(e.path().join("index")) != "0" {
                return None;
            }
            // The device and which of its cameras, often the same twice.
            let name = text(e.path().join("name"));
            let name = match name.split_once(": ") {
                Some((a, b)) if a.starts_with(b) || b.starts_with(a) => a.to_owned(),
                Some((_, b)) => b.to_owned(),
                None => name,
            };
            Some((number, Device { path: format!("/dev/{node}"), name }))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, d)| d).collect()
}

/// How to read `device` for `m`, best way first, and the pictures a second
/// that are written of each.
fn inputs(device: &str, m: Mode) -> Vec<(Vec<String>, u32)> {
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    if let Some(v) = std::env::var(INSTEAD).ok().filter(|v| !v.is_empty()) {
        return vec![(words(&v.replace("{size}", &format!("{}x{}", m.w, m.h)).replace("{fps}", &m.fps.to_string())), m.fps)];
    }
    let with = |options: &str, fps: u32| ([words(options), vec!["-i".into(), device.into()]].concat(), fps);
    let of = |m: Mode, format: &str| with(&format!("-f v4l2 -input_format {format} -framerate {} -video_size {}x{}", m.fps, m.w, m.h), m.fps);
    // Another one only if it has it: asked for what it lacks, a camera gives
    // something else without a word.
    let own = (m != USUAL).then(|| modes::format(device, m)).flatten().map(|f| of(m, f));
    own.into_iter().chain([of(USUAL, "mjpeg"), with("-f v4l2", USUAL.fps)]).collect()
}

/// The last picture of the camera, as yuv420p.
#[derive(Default)]
pub struct Last {
    pub size: Option<(usize, usize)>,
    pub picture: Arc<Vec<u8>>,
    closed: bool,
}

impl Last {
    /// There won't be another one.
    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

/// Where the last picture is: the file and who looks at it take it from here.
pub type Feed = Arc<(Mutex<Last>, Condvar)>;

pub struct Camera {
    reader: Child,
    last: Feed,
    size: (usize, usize),
    /// Pictures a second in its file.
    fps: i64,
    tape: Option<Tape>,
}

struct Tape {
    encoder: Child,
    pauses: Arc<Mutex<Pauses>>,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Result<(), String>>,
    file: PathBuf,
    start: i64,
}

/// Ends with us: the thread that starts it lives as long as the recording.
fn ffmpeg() -> Command {
    let mut c = util::command("ffmpeg");
    c.args(["-v", "error", "-nostdin"]).stdin(Stdio::null()).stderr(Stdio::null()).process_group(0);
    // SAFETY: prctl is async-signal-safe and touches no Rust state.
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    c
}

/// A line of the stream, without its end.
fn line(r: &mut impl Read) -> std::io::Result<String> {
    let mut out = Vec::new();
    let mut b = [0u8];
    while out.len() < 256 {
        r.read_exact(&mut b)?;
        if b[0] == b'\n' {
            break;
        }
        out.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Width and height of a yuv4mpeg header.
fn header(text: &str) -> Option<(usize, usize)> {
    let mut words = text.split(' ');
    (words.next() == Some("YUV4MPEG2")).then_some(())?;
    let size = |k: char| words.clone().find_map(|w| w.strip_prefix(k)?.parse::<usize>().ok()).filter(|n| (2..=8192).contains(n));
    size('W').zip(size('H'))
}

/// Picture after picture into `last`; `seen` hears of each.
fn read(out: impl Read, last: &(Mutex<Last>, Condvar), seen: impl Fn((usize, usize))) -> std::io::Result<()> {
    let mut r = BufReader::with_capacity(1 << 16, out);
    let (w, h) = header(&line(&mut r)?).ok_or(std::io::ErrorKind::InvalidData)?;
    loop {
        if !line(&mut r)?.starts_with("FRAME") {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut picture = vec![0; w * h + 2 * w.div_ceil(2) * h.div_ceil(2)];
        r.read_exact(&mut picture)?;
        let mut l = last.0.lock().unwrap_or_else(|e| e.into_inner());
        (l.size, l.picture) = (Some((w, h)), Arc::new(picture));
        drop(l);
        last.1.notify_all();
        seen((w, h));
    }
}

impl Camera {
    /// Turn it on, and wait for its first picture.
    pub fn open(device: &str, mode: Mode) -> Result<Self, String> {
        // A test never opens the camera of the machine.
        if crate::services::guard::active() && std::env::var_os(INSTEAD).is_none() {
            return Err(format!("camera: test mode, set {INSTEAD}"));
        }
        let mut failed = "camera: no picture".to_string();
        for (input, fps) in inputs(device, mode) {
            match Self::with(input, fps.into()) {
                Ok(c) => return Ok(c),
                Err(e) => failed = format!("{device}: {e}"),
            }
        }
        Err(failed)
    }

    fn with(input: Vec<String>, fps: i64) -> Result<Self, String> {
        let last = Feed::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let theirs = last.clone();
        // ffmpeg ends with the thread that starts it. This one is there as
        // long as there is something to read, whoever has the camera.
        let read_it = move || {
            let mut c = ffmpeg();
            c.args(input).args(["-an", "-pix_fmt", "yuv420p", "-f", "yuv4mpegpipe", "-"]).stdout(Stdio::piped());
            let mut child = match c.spawn() {
                Ok(child) => child,
                Err(e) => return drop(tx.send(Err(format!("ffmpeg: {e}")))),
            };
            let out = child.stdout.take();
            let _ = tx.send(Ok(child));
            let _ = out.map(|o| read(o, &theirs, |size| look::seen(&theirs, size)));
            theirs.0.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
            theirs.1.notify_all();
            look::gone(&theirs);
        };
        std::thread::Builder::new().name("camera".into()).spawn(read_it).map_err(|e| e.to_string())?;
        let reader = rx.recv().map_err(|_| "camera: thread died")??;
        let size = {
            let l = last.0.lock().unwrap_or_else(|e| e.into_inner());
            let (l, _) = last.1.wait_timeout_while(l, WARM_UP, |l| l.size.is_none() && !l.closed).unwrap_or_else(|e| e.into_inner());
            l.size
        };
        let mut c = Self { reader, last, size: size.unwrap_or_default(), fps, tape: None };
        if size.is_none() {
            c.off();
            return Err("no picture".into());
        }
        Ok(c)
    }

    /// Start its file.
    pub fn record(&mut self, file: &Path) -> Result<(), String> {
        let fps = self.fps;
        let mut child = ffmpeg()
            .args(["-f", "yuv4mpegpipe", "-i", "-", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-threads", "2"])
            // Little is lost if this dies halfway.
            .args(["-pix_fmt", "yuv420p", "-g", &fps.to_string(), "-tune", "zerolatency", "-flush_packets", "1", "-cluster_time_limit", "500", "-y"])
            .arg(file)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let mut to = child.stdin.take().ok_or("ffmpeg: no stdin")?;
        let (last, (w, h)) = (self.last.clone(), self.size);
        let pauses = Arc::new(Mutex::new(Pauses::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (p, s, start) = (pauses.clone(), stop.clone(), now());
        let thread = std::thread::Builder::new()
            .name("recorder camera".into())
            .spawn(move || {
                let mut run = || -> std::io::Result<()> {
                    writeln!(to, "YUV4MPEG2 W{w} H{h} F{fps}:1 Ip A1:1 C420jpeg")?;
                    let mut done = 0;
                    while !s.load(Ordering::Relaxed) {
                        let at = p.lock().unwrap_or_else(|e| e.into_inner()).squeeze(now());
                        // Paused, or until the next one is due.
                        let wait = at.map_or(10_000, |t| start + done * 1_000_000 / fps - t);
                        if wait > 0 {
                            std::thread::sleep(Duration::from_micros(wait.min(10_000) as u64));
                            continue;
                        }
                        let picture = last.0.lock().unwrap_or_else(|e| e.into_inner()).picture.clone();
                        to.write_all(b"FRAME\n")?;
                        to.write_all(&picture)?;
                        done += 1;
                    }
                    Ok(())
                };
                let ended = run().map_err(|e| format!("camera: {e}"));
                drop(to);
                ended
            })
            .map_err(|e| e.to_string())?;
        self.tape = Some(Tape { encoder: child, pauses, stop, thread, file: file.to_owned(), start });
        Ok(())
    }

    /// It still gives pictures.
    pub fn alive(&self) -> bool {
        !self.last.0.lock().unwrap_or_else(|e| e.into_inner()).is_closed()
    }

    /// When the first picture of its file was taken.
    pub fn started(&self) -> Option<i64> {
        self.tape.as_ref().map(|t| t.start)
    }

    pub fn pause(&self, on: bool, t: i64) {
        if let Some(tape) = &self.tape {
            tape.pauses.lock().unwrap_or_else(|e| e.into_inner()).set(on, t);
        }
    }

    fn off(&mut self) {
        let _ = self.reader.kill();
        let _ = self.reader.wait();
    }

    /// Turn it off. Its file and when its first picture was taken.
    pub fn finish(mut self) -> Result<(PathBuf, i64), String> {
        self.off();
        let mut tape = self.tape.take().ok_or("camera: not recording")?;
        tape.stop.store(true, Ordering::Relaxed);
        tape.thread.join().map_err(|_| "camera: thread died")??;
        let ended = tape.encoder.wait().map_err(|e| e.to_string())?;
        ended.success().then_some((tape.file, tape.start)).ok_or_else(|| "camera: ffmpeg failed".into())
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.off();
        if let Some(mut tape) = self.tape.take() {
            tape.stop.store(true, Ordering::Relaxed);
            let _ = tape.encoder.kill();
            let _ = tape.encoder.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cameras_without_opening_them() {
        let root = std::env::temp_dir().join(format!("nosbar-cams-{}", std::process::id()));
        for (node, index, name) in
            [("video10", "0", "Capture"), ("video0", "0", "USB Webcam: USB Webcam"), ("video1", "1", "USB Webcam: USB Webcam"), ("video2", "0", "USB Webcam: USB IR"), ("media0", "0", "x")]
        {
            std::fs::create_dir_all(root.join(node)).unwrap();
            std::fs::write(root.join(node).join("index"), format!("{index}\n")).unwrap();
            std::fs::write(root.join(node).join("name"), format!("{name}\n")).unwrap();
        }
        let of = |path: &str, name: &str| Device { path: path.into(), name: name.into() };
        assert_eq!(list(&root), [of("/dev/video0", "USB Webcam"), of("/dev/video2", "USB IR"), of("/dev/video10", "Capture")]);
        assert!(list(&root.join("none")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn asks_for_what_a_webcam_does_best_first() {
        let line = |device: &str, m: Mode| inputs(device, m).into_iter().map(|(i, fps)| (i.join(" "), fps)).collect::<Vec<_>>();
        let usual = |d: &str| [(format!("-f v4l2 -input_format mjpeg -framerate 30 -video_size 1280x720 -i {d}"), 30), (format!("-f v4l2 -i {d}"), 30)];
        assert_eq!(line("/dev/video7", USUAL), usual("/dev/video7"));
        // What it doesn't say it has is not asked for.
        let big = Mode { w: 1920, h: 1080, fps: 60 };
        assert_eq!(line("/dev/video7", big), usual("/dev/video7"));
        modes::teach("/none/big", "1920x1080@60");
        assert_eq!(line("/none/big", big)[0], ("-f v4l2 -input_format mjpeg -framerate 60 -video_size 1920x1080 -i /none/big".into(), 60));
        assert_eq!(line("/none/big", big)[1..], usual("/none/big"));
    }

    #[test]
    fn reads_the_pictures_of_the_stream() {
        let mut data = b"YUV4MPEG2 W4 H2 F30:1 Ip A1:1 C420jpeg\nFRAME\n".to_vec();
        data.extend([7; 12]);
        data.extend(b"FRAME Ip\n");
        data.extend([9; 12]);
        let last = (Mutex::new(Last::default()), Condvar::new());
        let seen = std::cell::Cell::new(0);
        assert!(read(&data[..], &last, |size| seen.set(seen.get() + size.0)).is_err());
        assert_eq!(seen.get(), 2 * 4);
        let l = last.0.into_inner().unwrap();
        assert_eq!((l.size, l.picture.as_slice()), (Some((4, 2)), &[9; 12][..]));
        assert_eq!(header("YUV4MPEG2 W0 H2"), None);
        assert_eq!(header("RIFF W4 H2"), None);
    }
}
