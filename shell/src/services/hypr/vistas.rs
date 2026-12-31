//! Pictures of windows and workspaces, small and kept up to date while
//! somebody shows them: the switcher (`views/notch/switcher.rs`), the dock's
//! previews and the capture bar.
//!
//! ```ignore
//! use crate::services::hypr::vistas::{self, Source, Want};
//!
//! // It opened (or shows others): what it needs now, each by its size in
//! // device pixels. What it asked for before and isn't here ends.
//! vistas::look("dock", vec![Want::new(Source::Window(address), (400, 260))]);
//! // In its view: the picture there is, or None yet. The topic `thumbs` says
//! // there is a newer one.
//! let el = vistas::pane(&Source::Window(address), (200.0, 130.0), 12.0);
//! // It closed: always, or pictures go on being taken.
//! vistas::look("dock", vec![]);
//! // One, whole and now (it blocks: never on the UI thread).
//! let shot = vistas::full(&Source::Window(address))?;
//! ```
//!
//! One thread with one `Client` for everybody, only while somebody looks. A
//! window is asked for again when it changes, a workspace all the time (the
//! compositor doesn't say if it did): `Want::every` paces them, and a picture
//! equal to the one before is not news.
//!
//! Who looks without a view of its own (`services/behind.rs`, that draws glass
//! over them) `listen`s: it is told on this thread, and the topic says nothing
//! of what only it looks at.
//!
//! Pictures are only here, in memory: never in a file, and gone as soon as
//! nobody looks at that window.
//!
//! Also the methods `cambiador` and `overview`, which open the switcher.

use std::collections::{BTreeMap, HashMap};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tiny_skia::{IntSize, Pixmap};
use wayland_client::protocol::wl_shm::Format;

use super::cliente::{Client, Frame, Picture, Shm, Stream};
pub use super::cliente::Source;
use crate::ui::{self, Element};

/// `{gen}`: a picture is newer than that.
pub const TOPIC: &str = "thumbs";

pub fn init() {
    // On GNOME the second one is its activities, or this without them.
    for method in ["cambiador", "overview"] {
        super::serve(method, |_| crate::ipc::dispatch(&["switcher".into(), "open".into()]).map(|()| Value::Null));
    }
}

/// A picture somebody wants.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub what: Source,
    /// It comes shrunk to fit in this (device px), never enlarged.
    pub fit: (u32, u32),
    /// No more than one each.
    pub every: Duration,
}

impl Want {
    pub fn new(what: Source, fit: (u32, u32)) -> Self {
        Self { what, fit, every: Duration::from_millis(250) }
    }

    pub fn every(mut self, every: Duration) -> Self {
        self.every = every;
        self
    }
}

/// The last picture of something.
#[derive(Debug)]
pub struct Thumb {
    /// Another number for another picture.
    pub gen: u64,
    pub pixmap: Pixmap,
}

/// How long until something that gave no picture (it closed, it isn't there
/// yet) is tried again.
const AGAIN: Duration = Duration::from_millis(500);
/// The compositor still has to say how its pictures are.
const SOON: Duration = Duration::from_millis(5);
/// How long a `hurry` lasts, and its pace.
const HURRY: Duration = Duration::from_millis(1200);
const QUICK: Duration = Duration::from_millis(80);

#[derive(Default)]
struct Board {
    wants: BTreeMap<&'static str, Vec<Want>>,
    ears: BTreeMap<&'static str, fn()>,
    /// `wants` changed since the thread read them.
    news: bool,
    running: bool,
    hurry: Option<Instant>,
    thumbs: HashMap<Source, Arc<Thumb>>,
    gen: u64,
}

fn board() -> std::sync::MutexGuard<'static, Board> {
    static BOARD: OnceLock<Mutex<Board>> = OnceLock::new();
    BOARD.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// What `who` shows from now on; nothing: it closed.
pub fn look(who: &'static str, wants: Vec<Want>) {
    let mut b = board();
    if b.wants.get(who).map_or(wants.is_empty(), |old| *old == wants) {
        return;
    }
    if wants.is_empty() {
        b.wants.remove(who);
    } else {
        b.wants.insert(who, wants);
    }
    b.news = true;
    if b.running {
        drop(b);
        return wake();
    }
    if b.wants.is_empty() {
        return;
    }
    b.running = true;
    drop(b);
    if let Err(e) = std::thread::Builder::new().name("vistas".into()).spawn(work) {
        eprintln!("nosbar: pictures: {e}");
        board().running = false;
    }
}

/// `who` hears `ear` when there is a newer picture of what it looks at, from
/// the thread that takes them, and not the topic. Once, before it looks.
pub fn listen(who: &'static str, ear: fn()) {
    board().ears.insert(who, ear);
}

/// Something is happening (a window goes to another workspace, and those
/// around it make room): for a moment, pictures as soon as there are.
pub fn hurry() {
    let mut b = board();
    if b.running {
        b.hurry = Some(Instant::now() + HURRY);
        drop(b);
        wake();
    }
}

/// The last picture of it, while somebody looks at it.
pub fn thumb(what: &Source) -> Option<Arc<Thumb>> {
    board().thumbs.get(what).cloned()
}

/// Something of a view that shows pictures changed besides them: `thumbs` says
/// so.
pub fn news() {
    let gen = {
        let mut b = board();
        b.gen += 1;
        b.gen
    };
    crate::bus::publish(TOPIC, &json!({ "gen": gen }));
}

/// The wallpaper over all of `w`x`h` (device px), as each monitor has it. None
/// the first time: it is being made, and `thumbs` says when it is there.
pub fn wallpaper(w: u32, h: u32) -> Option<Arc<Thumb>> {
    #[derive(Default)]
    struct Made {
        of: (PathBuf, u32, u32),
        thumb: Option<Arc<Thumb>>,
        busy: bool,
    }
    static MADE: Mutex<Option<Made>> = Mutex::new(None);
    let made = || MADE.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::services::wallpaper::current()?;
    let of = (path, w, h);
    let mut m = made();
    let m = m.get_or_insert_default();
    if m.of != of && !m.busy {
        m.busy = true;
        std::thread::spawn(move || {
            let small = crate::services::wallpaper::open(&of.0).ok().and_then(|img| {
                let rgba = img.resize_to_fill(of.1, of.2, image::imageops::FilterType::Triangle).into_rgba8();
                Pixmap::from_vec(rgba.into_raw(), IntSize::from_wh(of.1, of.2)?)
            });
            let thumb = small.map(|pixmap| {
                let mut b = board();
                b.gen += 1;
                Arc::new(Thumb { gen: b.gen, pixmap })
            });
            *made() = Some(Made { of, thumb, busy: false });
            news();
        });
    }
    // Another size or the one before it, until then.
    m.thumb.clone()
}

/// One picture of all its pixels. Blocks: never on the UI thread.
pub fn full(what: &Source) -> Result<Picture, String> {
    Client::connect()?.picture(what, false)
}

/// The picture there is of it, over all of a box of `size` (logical) with
/// corners of `radius`. None: there is none yet.
pub fn pane<M>(what: &Source, size: (f32, f32), radius: f32) -> Option<Element<M>> {
    let t = thumb(what)?;
    Some(
        ui::canvas(t.gen, move |w, h| {
            let shown = stretched(&t.pixmap, w, h)?;
            let mut out = Pixmap::new(w, h)?;
            crate::editor::pixels::copy_rounded(&mut out, &shown, 0, 0, radius * w as f32 / size.0.max(1.0));
            Some(out)
        })
        .with(|s| (s.width, s.height) = (Some(size.0), Some(size.1))),
    )
}

/// `pm` over all of `w`x`h`.
pub fn stretched(pm: &Pixmap, w: u32, h: u32) -> Option<std::borrow::Cow<'_, Pixmap>> {
    if (pm.width(), pm.height()) == (w, h) {
        return Some(std::borrow::Cow::Borrowed(pm));
    }
    let mut out = Pixmap::new(w, h)?;
    if pm.width().abs_diff(w) <= 1 && pm.height().abs_diff(h) <= 1 {
        // The layout rounded it otherwise: sharp is better than whole.
        crate::editor::pixels::copy_rounded(&mut out, pm, 0, 0, 0.0);
        return Some(std::borrow::Cow::Owned(out));
    }
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    let to = tiny_skia::Transform::from_scale(w as f32 / pm.width() as f32, h as f32 / pm.height() as f32);
    out.draw_pixmap(0, 0, pm.as_ref(), &paint, to, None);
    Some(std::borrow::Cow::Owned(out))
}

// ---------------------------------------------------------------- the thread

fn wake_fd() -> RawFd {
    static FD: OnceLock<RawFd> = OnceLock::new();
    // SAFETY: a new descriptor, or -1, which `turn` takes as none.
    *FD.get_or_init(|| unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })
}

fn wake() {
    let one = 1u64.to_ne_bytes();
    // SAFETY: eight bytes of ours to a descriptor of ours.
    unsafe { libc::write(wake_fd(), one.as_ptr().cast(), one.len()) };
}

/// The same thing asked for twice is one picture: the biggest, the soonest.
fn merged<'a>(wants: impl Iterator<Item = &'a Want>) -> Vec<Want> {
    let mut all: Vec<Want> = Vec::new();
    for w in wants {
        match all.iter_mut().find(|o| o.what == w.what) {
            Some(o) => {
                o.fit = (o.fit.0.max(w.fit.0), o.fit.1.max(w.fit.1));
                o.every = o.every.min(w.every);
            }
            None => all.push(w.clone()),
        }
    }
    all
}

struct Watched {
    want: Want,
    /// None: it gave none, and it is tried again then.
    stream: Result<Stream, Instant>,
}

/// Take the pictures until nobody looks.
fn work() {
    let mut client: Option<Client> = None;
    // Where the pictures come, one after the other.
    let mut memory: Option<Shm> = None;
    let mut watched: Vec<Watched> = Vec::new();
    loop {
        {
            let mut b = board();
            if b.wants.is_empty() {
                for w in watched {
                    if let (Some(c), Ok(s)) = (client.as_mut(), w.stream) {
                        c.close(s);
                    }
                }
                // Also their room: none of them is anywhere any more.
                b.thumbs = HashMap::new();
                (b.running, b.news, b.hurry) = (false, false, None);
                return;
            }
            if std::mem::take(&mut b.news) {
                let wants = merged(b.wants.values().flatten());
                b.thumbs.retain(|what, _| wants.iter().any(|w| w.what == *what));
                drop(b);
                let mut old = std::mem::take(&mut watched);
                for want in wants {
                    let was = old.iter().position(|w| w.want.what == want.what).map(|i| old.swap_remove(i));
                    let stream = was.map_or(Err(Instant::now()), |w| w.stream);
                    watched.push(Watched { want, stream });
                }
                for s in old.into_iter().filter_map(|w| w.stream.ok()) {
                    client.as_mut().expect("it opened them").close(s);
                }
            }
        }
        let quick = board().hurry.is_some_and(|t| t > Instant::now());
        if let Err(e) = round(&mut client, &mut memory, &mut watched, quick) {
            // The connection went: with another one, from the start.
            eprintln!("nosbar: pictures: {e}");
            for w in &mut watched {
                w.stream = Err(Instant::now() + AGAIN);
            }
            (client, memory) = (None, None);
            std::thread::sleep(AGAIN);
        }
    }
}

/// It is as big as a monitor, and comes as soon as it is asked for. The one of
/// a window waits until the window changes.
fn whole(want: &Want) -> bool {
    !matches!(want.what, Source::Window(_))
}

/// See to what came and wait for more. The whole ones one at a time: each keeps
/// the compositor busy for some 10 ms, and all of them together would hold up
/// what is on screen (the very window that shows them, as it opens).
fn round(client: &mut Option<Client>, memory: &mut Option<Shm>, watched: &mut [Watched], quick: bool) -> Result<(), String> {
    let c = match client {
        Some(c) => c,
        None => client.insert(Client::connect()?),
    };
    let mut new = Vec::new();
    let mut wait = Duration::from_secs(5);
    // The one on its way first; then the first one whose time has come.
    let mut busy = watched.iter().any(|w| whole(&w.want) && w.stream.as_ref().is_ok_and(Stream::waits));
    for w in watched {
        let Watched { want, stream } = w;
        if stream.as_ref().is_err_and(|at| *at <= Instant::now()) {
            *stream = c.open(&want.what, false).map_err(|_| Instant::now() + AGAIN);
        }
        if let Ok(s) = stream {
            s.pace(if quick { want.every.min(QUICK) } else { want.every });
        }
        let taken = match stream {
            Ok(s) if busy && whole(want) && !s.waits() => Ok(()),
            Ok(s) => {
                if let Some(m) = memory.take_if(|_| whole(want) && !s.waits()) {
                    s.lend(m);
                }
                let taken = c.take(s).map(|f| new.extend(f.and_then(|f| shrunk(&f, want.fit)).map(|p| (want.what.clone(), p))));
                if whole(want) {
                    *memory = s.spare().or(memory.take());
                }
                taken
            }
            Err(_) => Ok(()),
        };
        if taken.is_err() {
            // It closed, or changes: the old picture stays until there is another.
            if let Ok(s) = std::mem::replace(stream, Err(Instant::now() + AGAIN)) {
                c.close(s);
            }
        }
        match stream {
            // On its way: the compositor will say.
            Ok(s) if s.waits() => busy |= whole(want),
            Ok(_) if busy && whole(want) => {}
            Ok(s) => wait = wait.min(s.rests().max(SOON)),
            Err(at) => wait = wait.min(at.saturating_duration_since(Instant::now())),
        }
    }
    if !new.is_empty() {
        // The next one, at once.
        wait = Duration::ZERO;
    }
    keep(new);
    c.turn(wake_fd(), wait)?;
    // SAFETY: eight bytes of ours; without a wake there is nothing to read.
    unsafe { libc::read(wake_fd(), [0u8; 8].as_mut_ptr().cast(), 8) };
    Ok(())
}

/// The ones that are not what there was already are news.
fn keep(new: Vec<(Source, Pixmap)>) {
    let mut b = board();
    let mut told = Vec::new();
    for (what, pixmap) in new {
        let who = tell(&b.wants, &b.ears, &what);
        // Nobody: they stopped looking while it came.
        if who.is_empty() || b.thumbs.get(&what).is_some_and(|t| t.pixmap == pixmap) {
            continue;
        }
        told.extend(who);
        b.gen += 1;
        let gen = b.gen;
        b.thumbs.insert(what, Arc::new(Thumb { gen, pixmap }));
    }
    let gen = b.gen;
    drop(b);
    if told.contains(&None) {
        crate::bus::publish(TOPIC, &json!({ "gen": gen }));
    }
    told.sort_unstable_by_key(|e| e.map(|(who, _)| who));
    told.dedup_by_key(|e| e.map(|(who, _)| who));
    told.into_iter().flatten().for_each(|(_, ear)| ear());
}

/// Who hears of a new picture of that: None is the topic.
fn tell(wants: &BTreeMap<&'static str, Vec<Want>>, ears: &BTreeMap<&'static str, fn()>, what: &Source) -> Vec<Option<(&'static str, fn())>> {
    let looking = wants.iter().filter(|(_, all)| all.iter().any(|w| w.what == *what));
    looking.map(|(who, _)| ears.get(who).map(|ear| (*who, *ear))).collect()
}

// ---------------------------------------------------------------- smaller

/// The size of `w`x`h` inside `fit`, whole pixels.
fn fitted((w, h): (u32, u32), fit: (u32, u32)) -> (u32, u32) {
    let k = (fit.0 as f32 / w.max(1) as f32).min(fit.1 as f32 / h.max(1) as f32).min(1.0);
    let part = |v: u32| ((v as f32 * k).round() as u32).max(1);
    (part(w), part(h))
}

fn shrunk(f: &Frame, fit: (u32, u32)) -> Option<Pixmap> {
    let size = fitted((f.w, f.h), fit);
    match f.format {
        Format::Argb8888 => small(f.data, (f.w, f.h), f.stride, size, true, false),
        Format::Xrgb8888 => small(f.data, (f.w, f.h), f.stride, size, true, true),
        Format::Abgr8888 => small(f.data, (f.w, f.h), f.stride, size, false, false),
        Format::Xbgr8888 => small(f.data, (f.w, f.h), f.stride, size, false, true),
        // Ten bits a color.
        _ => small(&f.picture().rgba, (f.w, f.h), f.w * 4, size, false, false),
    }
}

/// Each pixel of the small one is the middle of the ones it stands for.
/// `bgr`: the bytes come as blue, green, red.
fn small(data: &[u8], (w, h): (u32, u32), stride: u32, (tw, th): (u32, u32), bgr: bool, opaque: bool) -> Option<Pixmap> {
    const LANES: u32 = 0x00ff_00ff;
    // Two colors to a number, 16 bits each: they hold the sum of 257 pixels.
    // Of bigger pieces only some are looked at.
    let most = (w.div_ceil(tw) * h.div_ceil(th)) as usize;
    let skip = (1..).find(|s| most.div_ceil(s * s) <= 200)?;
    let edge = |i: u32, from: u32, to: u32| (u64::from(i) * u64::from(from) / u64::from(to)) as usize;
    let columns: Vec<(usize, usize)> = (0..tw).map(|x| (edge(x, w, tw), edge(x + 1, w, tw))).collect();
    let mut out = Vec::with_capacity(tw as usize * th as usize * 4);
    let mut sums: Vec<(u32, u32)> = vec![(0, 0); tw as usize];
    data.get(..(h as usize - 1) * stride as usize + w as usize * 4)?;
    for y in 0..th {
        sums.fill((0, 0));
        let mut rows = 0;
        for sy in (edge(y, h, th)..edge(y + 1, h, th)).step_by(skip) {
            let row = data.get(sy * stride as usize..)?.get(..w as usize * 4)?;
            rows += 1;
            for (sum, (from, to)) in sums.iter_mut().zip(&columns) {
                for p in row[from * 4..to * 4].chunks_exact(4).step_by(skip) {
                    let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    sum.0 += v & LANES;
                    sum.1 += v >> 8 & LANES;
                }
            }
        }
        for (sum, (from, to)) in sums.iter().zip(&columns) {
            let n = ((to - from).div_ceil(skip) * rows).max(1) as u32;
            let mid = |v: u32| ((v + n / 2) / n) as u8;
            let (first, third) = (mid(sum.0 & 0xffff), mid(sum.0 >> 16));
            let (second, alpha) = (mid(sum.1 & 0xffff), if opaque { 255 } else { mid(sum.1 >> 16) });
            let (red, blue) = if bgr { (third, first) } else { (first, third) };
            out.extend_from_slice(&[red, second, blue, alpha]);
        }
    }
    Pixmap::from_vec(out, IntSize::from_wh(tw, th)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_picture_is_the_middle_of_the_big_one() {
        // Blue, green, red, alpha: two pixels, each 2x2 of the big one, and
        // four bytes of padding in each row.
        let left = [[0, 100, 200, 255], [0, 100, 200, 255]];
        let right = [[10, 0, 0, 0], [30, 0, 0, 0]];
        let row = [left[0], left[1], right[0], right[1], [9; 4]].concat();
        let pm = small(&[row.clone(), row].concat(), (4, 2), 20, (2, 1), true, false).unwrap();
        assert_eq!(pm.data(), [200, 100, 0, 255, 0, 0, 20, 0]);
        let same = small(&[1, 2, 3, 4], (1, 1), 4, (1, 1), false, true).unwrap();
        assert_eq!(same.data(), [1, 2, 3, 255]);
    }

    /// The whole of a 4K monitor in a stamp: no sum goes over its 16 bits.
    #[test]
    fn a_very_small_one_does_not_overflow() {
        let white = vec![255u8; 3840 * 200 * 4];
        let pm = small(&white, (3840, 200), 3840 * 4, (7, 3), true, false).unwrap();
        assert!(pm.data().iter().all(|b| *b == 255));
        assert!(small(&white, (3840, 201), 3840 * 4, (7, 3), true, false).is_none(), "short of a row");
    }

    #[test]
    fn it_fits_and_never_grows() {
        assert_eq!(fitted((2560, 1600), (580, 580)), (580, 363));
        assert_eq!(fitted((300, 1000), (580, 200)), (60, 200));
        assert_eq!(fitted((300, 100), (580, 200)), (300, 100));
    }

    #[test]
    fn two_that_want_the_same_share_it() {
        let ms = Duration::from_millis;
        let w = |n: u64, fit| Want::new(Source::Window(n), fit);
        let all = [w(1, (100, 50)), w(2, (10, 10)), w(1, (60, 80)).every(ms(100))];
        assert_eq!(merged(all.iter()), [w(1, (100, 80)).every(ms(100)), w(2, (10, 10))]);
    }

    #[test]
    fn who_listens_is_told_and_the_topic_is_not() {
        fn ear() {}
        let of = |n: u64| Want::new(Source::Window(n), (10, 10));
        let wants = BTreeMap::from([("behind", vec![of(1), of(2)]), ("dock", vec![of(2)])]);
        let ears = BTreeMap::from([("behind", ear as fn())]);
        let told = |n: u64| tell(&wants, &ears, &Source::Window(n)).into_iter().map(|e| e.map(|(who, _)| who)).collect::<Vec<_>>();
        assert_eq!(told(1), [Some("behind")], "no view shows it: the UI stays asleep");
        assert_eq!(told(2), [Some("behind"), None]);
        // It closed while its picture came: nobody's.
        assert!(told(3).is_empty());
    }

    /// Against the Hyprland around it, by hand (`cliente.rs` says how): what
    /// it costs to look at every workspace for three seconds.
    #[test]
    #[ignore]
    fn looking_at_a_real_hyprland() {
        let mut c = Client::connect().unwrap();
        c.sync().unwrap();
        let wants: Vec<Want> = c.workspaces().map(|w| Want::new(Source::Workspace(w.into()), (580, 580))).collect();
        drop(c);
        let n = wants.len();
        let started = Instant::now();
        look("prueba", wants.clone());
        while wants.iter().any(|w| thumb(&w.what).is_none()) {
            assert!(started.elapsed() < Duration::from_secs(3), "no pictures");
            std::thread::sleep(Duration::from_millis(1));
        }
        eprintln!("{n} workspaces in {:?}", started.elapsed());
        std::thread::sleep(Duration::from_secs(3));
        if let Ok(dir) = std::env::var("FOTOS") {
            for (i, w) in wants.iter().enumerate() {
                thumb(&w.what).unwrap().pixmap.save_png(format!("{dir}/vista-{i}.png")).unwrap();
            }
        }
        look("prueba", vec![]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!board().running && thumb(&wants[0].what).is_none());
    }
}
