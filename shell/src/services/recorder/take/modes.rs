//! What a camera offers: its sizes and how many pictures a second in each.
//! Ajustes reads it where the kernel keeps what each USB camera said when it was
//! plugged in (`said`), and opens none. Before a recording that asks for something
//! else than the usual, the camera itself is asked (`ask`): its node is opened then.

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// What a camera is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    /// Pictures a second.
    pub fps: u32,
}

/// What every webcam does well.
pub const USUAL: Mode = Mode { w: 1280, h: 720, fps: 30 };
/// Instead of asking the camera, in the tests: `1920x1080@30 640x480@30`.
const INSTEAD: &str = "NOSBAR_REC_CAMERA_MODES";

/// `1280x720`.
pub fn size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('x')?;
    let side = |t: &str| t.trim().parse().ok().filter(|n| (2..=8192).contains(n));
    side(w).zip(side(h))
}

impl Mode {
    /// As the settings keep it.
    pub fn of(text: &str, fps: i64) -> Self {
        let (w, h) = size(text).unwrap_or((USUAL.w, USUAL.h));
        Self { w, h, fps: fps.clamp(5, 120) as u32 }
    }

    fn parse(text: &str) -> Option<Self> {
        let (s, fps) = text.split_once('@')?;
        size(s).zip(fps.parse().ok()).map(|((w, h), fps)| Self { w, h, fps })
    }
}

/// A mode, and how its pictures come (as ffmpeg calls it).
type Offer = (Mode, &'static str);

/// By the fourcc, best first: small enough for the cable, and light to read.
const FORMATS: &[(&[u8; 4], &str)] = &[
    (b"MJPG", "mjpeg"),
    (b"NV12", "nv12"),
    (b"YUYV", "yuyv422"),
    (b"UYVY", "uyvy422"),
    (b"YU12", "yuv420p"),
    (b"H264", "h264"),
];

fn cache() -> MutexGuard<'static, HashMap<String, Vec<Offer>>> {
    static SEEN: OnceLock<Mutex<HashMap<String, Vec<Offer>>>> = OnceLock::new();
    SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn offers(device: &str) -> Vec<Offer> {
    if let Some(all) = cache().get(device) {
        return all.clone();
    }
    let all = match std::env::var(INSTEAD) {
        Ok(v) => v.split_whitespace().filter_map(Mode::parse).map(|m| (m, "mjpeg")).collect(),
        // A test never opens the camera of the machine.
        Err(_) if cfg!(test) || crate::services::guard::active() => Vec::new(),
        Err(_) => ask(device),
    };
    // Nothing: it may be in use, or on its way.
    if !all.is_empty() {
        cache().insert(device.to_owned(), all.clone());
    }
    all
}

/// Look at what `device` offers, on the side: `modes` has it from then on. The camera is
/// not opened: of one that isn't of USB, nothing is known until it records.
pub fn learn(device: String) {
    let _ = std::thread::Builder::new().name("camera modes".into()).spawn(move || {
        if modes(&device).is_empty() {
            let all = match std::env::var_os(INSTEAD) {
                Some(_) => offers(&device),
                None if cfg!(test) || crate::services::guard::active() => Vec::new(),
                None => said(&device),
            };
            if all.is_empty() {
                return;
            }
            cache().insert(device, all);
        }
        super::look::learned();
    });
}

/// What is known of it, the biggest first. Nothing until `learn` is done.
pub fn modes(device: &str) -> Vec<Mode> {
    let mut all: Vec<Mode> = cache().get(device).into_iter().flatten().map(|o| o.0).collect();
    all.sort_by_key(|m| std::cmp::Reverse((m.w * m.h, m.w, m.fps)));
    all.dedup();
    all
}

#[cfg(test)]
pub fn teach(device: &str, all: &str) {
    cache().insert(device.into(), all.split_whitespace().filter_map(Mode::parse).map(|m| (m, "mjpeg")).collect());
}

/// How to ask `device` for `m`: the way it gives it. None: it doesn't.
pub fn format(device: &str, m: Mode) -> Option<&'static str> {
    offers(device).into_iter().find(|o| o.0 == m).map(|o| o.1)
}

/// The one of `all` that is closest to what is wanted: that size if there is,
/// at that many pictures or the most below it.
pub fn fit(all: &[Mode], want: Mode) -> Option<Mode> {
    let of = |(w, h): (u32, u32)| all.iter().copied().filter(move |m| (m.w, m.h) == (w, h));
    let size = [(want.w, want.h), (USUAL.w, USUAL.h)].into_iter().find(|s| of(*s).next().is_some()).or(all.first().map(|m| (m.w, m.h)))?;
    of(size).filter(|m| m.fps <= want.fps).max_by_key(|m| m.fps).or_else(|| of(size).min_by_key(|m| m.fps))
}

// ------------------------------------------------- what it said when it was plugged in

/// The descriptors of the USB camera of a node, as sysfs has them: the device sleeps on.
fn said(device: &str) -> Vec<Offer> {
    let Some(node) = device.strip_prefix("/dev/") else { return Vec::new() };
    let of = std::path::Path::new("/sys/class/video4linux").join(node).join("device");
    let number = std::fs::read_to_string(of.join("bInterfaceNumber")).ok().and_then(|n| u8::from_str_radix(n.trim(), 16).ok());
    let bytes = of.canonicalize().ok().and_then(|interface| std::fs::read(interface.parent()?.join("descriptors")).ok());
    number.zip(bytes).map(|(number, bytes)| described(&bytes, number)).unwrap_or_default()
}

/// The modes in the descriptors of a device, of the camera whose control interface is
/// `control`: one device may have two (color and infrared). USB Device Class Definition for
/// Video Devices, 1.5: 3.7.2 and 3.9.2, and the payloads' own.
fn described(bytes: &[u8], control: u8) -> Vec<Offer> {
    const INTERFACE: u8 = 0x04;
    const CLASS: u8 = 0x24;
    let u16_at = |d: &[u8], i: usize| d.get(i..i + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    let u32_at = |d: &[u8], i: usize| d.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (mut rest, mut here, mut streams, mut way) = (bytes, (0, 0), Vec::new(), None);
    let mut all: Vec<(usize, Offer)> = Vec::new();
    while let [len, kind, ..] = *rest {
        let Some((d, next)) = rest.split_at_checked(usize::from(len)).filter(|_| len >= 3) else { break };
        rest = next;
        if kind == INTERFACE {
            here = match d {
                [_, _, number, _, _, 0x0e, sub, ..] => (*number, *sub),
                _ => (0, 0),
            };
            way = None;
            continue;
        }
        if kind != CLASS {
            continue;
        }
        let named = |code: &[u8]| {
            let code: &[u8] = match code { b"YUY2" => b"YUYV", b"I420" => b"YU12", c => c };
            FORMATS.iter().position(|(c, _)| &c[..] == code)
        };
        match (here.1, d[2]) {
            // Which ones carry its pictures.
            (1, 0x01) if here.0 == control => streams = d.get(12..).unwrap_or_default().to_vec(),
            (2, _) if !streams.contains(&here.0) => {}
            (2, 0x04 | 0x10) => way = d.get(5..9).and_then(named),
            (2, 0x06) => way = named(b"MJPG"),
            (2, what @ (0x05 | 0x07 | 0x11)) => {
                let Some(way) = way else { continue };
                let (w, h) = (u16_at(d, 5), u16_at(d, 7));
                // The time of each picture, in tenths of a microsecond; none: from one to another.
                let many = usize::from(d.get(if what == 0x11 { 21 } else { 25 }).copied().unwrap_or_default());
                let fps = |i: usize| (10_000_000 + u32_at(d, 26 + 4 * i) / 2).checked_div(u32_at(d, 26 + 4 * i)).unwrap_or_default();
                let rates: Vec<u32> = if many > 0 { (0..many).map(fps).collect() } else { RATES.into_iter().filter(|r| (fps(1)..=fps(0)).contains(r)).collect() };
                all.extend(rates.into_iter().map(|fps| (way, (Mode { w, h, fps }, FORMATS[way].1))));
            }
            _ => {}
        }
    }
    // The best way first, as when it is asked.
    all.sort_by_key(|(way, _)| *way);
    worth(all.into_iter().map(|(_, o)| o).collect())
}

// ------------------------------------------------------------ the kernel

// linux/videodev2.h: every one of these structs is a row of 32 bits.
const ENUM_FMT: u64 = 0xc040_5602;
const ENUM_SIZES: u64 = 0xc02c_564a;
const ENUM_RATES: u64 = 0xc034_564b;
const CAPTURE: u32 = 1;
const DISCRETE: u32 = 1;

/// Item after item until the kernel says there is no more.
fn each<const N: usize>(fd: i32, what: u64, ask: [u32; N]) -> impl Iterator<Item = [u32; N]> {
    (0..64).map_while(move |i| {
        let mut row = ask;
        row[0] = i;
        // SAFETY: `row` is as big as the struct the number says (`the_numbers`).
        let r = unsafe { libc::ioctl(fd, what as libc::Ioctl, row.as_mut_ptr()) };
        (r == 0).then_some(row)
    })
}

/// Of a camera that takes any size.
const SIZES: [(u32, u32); 6] = [(3840, 2160), (2560, 1440), (1920, 1080), (1280, 720), (960, 540), (640, 480)];
const RATES: [u32; 5] = [60, 50, 30, 24, 15];

fn sizes(row: [u32; 11]) -> Vec<(u32, u32)> {
    if row[2] == DISCRETE {
        return vec![(row[3], row[4])];
    }
    let fits = |v: u32, i: usize| (row[i]..=row[i + 1]).contains(&v) && (v - row[i]).is_multiple_of(row[i + 2].max(1));
    SIZES.into_iter().filter(|(w, h)| fits(*w, 3) && fits(*h, 6)).collect()
}

fn rates(row: [u32; 13]) -> Vec<u32> {
    // The time of each picture, as a fraction.
    let fps = |i: usize| (row[i] > 0).then(|| (f64::from(row[i + 1]) / f64::from(row[i])).round() as u32);
    if row[4] == DISCRETE {
        return fps(5).into_iter().collect();
    }
    let (Some(most), Some(least)) = (fps(5), fps(7)) else { return Vec::new() };
    RATES.into_iter().filter(|r| (least..=most).contains(r)).collect()
}

fn ask(device: &str) -> Vec<Offer> {
    let node = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(device);
    let Ok(node) = node else { return Vec::new() };
    let fd = node.as_raw_fd();
    let mut first = [0; 16];
    first[1] = CAPTURE;
    let there: Vec<u32> = each(fd, ENUM_FMT, first).map(|row| row[11]).collect();
    let mut all: Vec<Offer> = Vec::new();
    for (code, name) in FORMATS {
        let code = u32::from_le_bytes(**code);
        if !there.contains(&code) {
            continue;
        }
        let mut of = [0; 11];
        of[1] = code;
        for (w, h) in each(fd, ENUM_SIZES, of).flat_map(sizes) {
            let mut of = [0; 13];
            (of[1], of[2], of[3]) = (code, w, h);
            all.extend(each(fd, ENUM_RATES, of).flat_map(rates).map(|fps| (Mode { w, h, fps }, *name)));
        }
    }
    worth(all)
}

/// Each one once, the way that is best, without what is of no use in a video.
fn worth(all: Vec<Offer>) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for o in all {
        if o.0.h.min(o.0.w) >= 360 && o.0.fps >= 15 && !out.iter().any(|x| x.0 == o.0) {
            out.push(o);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(text: &str) -> Mode {
        Mode::parse(text).unwrap()
    }

    #[test]
    fn what_the_settings_say() {
        assert_eq!(Mode::of("1920x1080", 24), m("1920x1080@24"));
        for bad in ["", "big", "0x0", "1920", "99999x4"] {
            assert_eq!(Mode::of(bad, 30), USUAL, "{bad}");
        }
        assert_eq!(Mode::of("640x480", 0).fps, 5);
    }

    #[test]
    fn the_closest_one_it_has() {
        let all = ["1920x1080@30", "1280x720@60", "1280x720@30", "640x480@30", "640x480@15"].map(m);
        assert_eq!(fit(&all, m("1920x1080@30")), Some(m("1920x1080@30")));
        assert_eq!(fit(&all, m("1920x1080@60")), Some(m("1920x1080@30")), "the size first");
        assert_eq!(fit(&all, m("640x480@24")), Some(m("640x480@15")));
        assert_eq!(fit(&all, m("1920x1080@24")), Some(m("1920x1080@30")), "nothing below it");
        assert_eq!(fit(&all, m("3840x2160@60")), Some(m("1280x720@60")), "the usual one");
        assert_eq!(fit(&all[..1], USUAL), Some(m("1920x1080@30")));
        assert_eq!(fit(&[], USUAL), None);
    }

    /// The rows as the kernel fills them.
    #[test]
    fn the_numbers() {
        assert_eq!(((ENUM_FMT >> 16) & 0x3fff, (ENUM_SIZES >> 16) & 0x3fff, (ENUM_RATES >> 16) & 0x3fff), (16 * 4, 11 * 4, 13 * 4));
        assert_eq!(sizes([0, 0, 1, 1280, 720, 0, 0, 0, 0, 0, 0]), [(1280, 720)]);
        // 64 to 1920 by 16, 64 to 1088 by 8.
        assert_eq!(sizes([0, 0, 3, 64, 1920, 16, 64, 1088, 8, 0, 0]), [(1920, 1080), (1280, 720), (640, 480)]);
        let rate = |n: u32, d: u32| rates([0, 0, 0, 0, 1, n, d, 0, 0, 0, 0, 0, 0]);
        assert_eq!((rate(1, 30), rate(1001, 30000), rate(0, 1)), (vec![30], vec![30], vec![]));
        // From 1/60 to 1/20 of a second.
        assert_eq!(rates([0, 0, 0, 0, 2, 1, 60, 1, 20, 1, 1, 0, 0]), [60, 50, 30, 24]);
    }

    #[test]
    fn each_mode_once_the_best_way() {
        let all = vec![(m("1280x720@30"), "mjpeg"), (m("320x240@30"), "mjpeg"), (m("1280x720@30"), "yuyv422"), (m("1280x720@10"), "yuyv422"), (m("640x480@30"), "yuyv422")];
        assert_eq!(worth(all), [(m("1280x720@30"), "mjpeg"), (m("640x480@30"), "yuyv422")]);
    }

    /// A camera with its color and its infrared, as the kernel has what they said.
    #[test]
    fn what_it_said_when_it_was_plugged_in() {
        let interface = |number: u8, class: u8, sub: u8| vec![9, 4, number, 0, 0, class, sub, 0, 0];
        let header = |stream: u8| vec![13, 0x24, 1, 0, 1, 77, 0, 0, 0, 0, 0, 1, stream];
        let raw = |code: &[u8; 4]| [&[27, 0x24, 4, 1, 1][..], code, &[0; 18]].concat();
        let mjpg = vec![11, 0x24, 6, 2, 1, 1, 1, 0, 0, 0, 0];
        let frame = |kind: u8, (w, h): (u16, u16), times: &[u32]| {
            let many = times.len() as u8;
            let times: Vec<u8> = times.iter().flat_map(|t| t.to_le_bytes()).collect();
            [&[26 + 4 * many, 0x24, kind, 1, 0][..], &w.to_le_bytes(), &h.to_le_bytes(), &[0; 16], &[many], &times].concat()
        };
        let mut any = frame(5, (640, 480), &[166_666, 500_000, 1]);
        any[25] = 0;
        let whole = [
            vec![18, 1, 0, 2, 0xef, 2, 1, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            interface(0, 0x0e, 1), header(1),
            interface(1, 0x0e, 2), raw(b"YUY2"), frame(5, (1280, 720), &[1_000_000]), any, mjpg, frame(7, (1920, 1080), &[333_333, 333_667]), frame(7, (1280, 720), &[166_666, 333_333]),
            interface(2, 0x0e, 1), header(3),
            interface(3, 0x0e, 2), raw(b"NV12"), frame(5, (640, 360), &[666_666]),
            interface(4, 0x01, 2), vec![7, 0x24, 5, 1, 0, 0, 0],
        ]
        .concat();
        let color = described(&whole, 0);
        assert_eq!(color[..3], [(m("1920x1080@30"), "mjpeg"), (m("1280x720@60"), "mjpeg"), (m("1280x720@30"), "mjpeg")]);
        assert_eq!(color[3..], ["640x480@60", "640x480@50", "640x480@30", "640x480@24"].map(|t| (m(t), "yuyv422")));
        assert_eq!(described(&whole, 2), [(m("640x360@15"), "nv12")]);
        // Cut anywhere, or of nothing that is known, it says what there is and no more.
        for end in 0..whole.len() {
            described(&whole[..end], 0);
        }
        assert!(described(&[0; 40], 0).is_empty() && described(&whole, 9).is_empty() && said("/dev/none").is_empty());
    }

    #[test]
    fn a_test_opens_none() {
        assert_eq!(format("/dev/video0", USUAL), None);
        assert!(modes("/dev/video0").is_empty());
        teach("/none/modes", "640x480@30 1920x1080@30 640x480@60");
        assert_eq!(modes("/none/modes"), ["1920x1080@30", "640x480@60", "640x480@30"].map(m));
        assert_eq!(format("/none/modes", m("640x480@60")), Some("mjpeg"));
    }
}
