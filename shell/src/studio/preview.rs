//! The finished frame on its own thread: the window asks for a moment and
//! gets the newest one there is, never waiting for it. While it plays, the
//! thread follows the clock of the sound and leaves out what it is late for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use super::cut;
use super::sound::Player;
use super::Renderer;
use crate::services::recorder::project::Project;
use crate::services::recorder::render::{clean, Quality};

/// The most frames a second it shows.
const RATE: f64 = 60.0;
/// Until a frame that was made in a hurry is asked for again.
const SHARPER: Duration = Duration::from_millis(60);
/// Without anything to draw for this long, the decoders are let go of.
const IDLE: Duration = Duration::from_secs(15);
/// The sound may take this long to start.
const PATIENCE: Duration = Duration::from_millis(700);

/// A frame as it was made.
#[derive(Clone)]
pub struct Shot {
    pub pm: Arc<Pixmap>,
    pub at: f64,
    pub id: u64,
    /// Where the whole recording is in it: x, y, w, h as fractions.
    pub placed: Option<[f32; 4]>,
    /// And its caption.
    pub worded: Option<[f32; 4]>,
}

#[derive(Default)]
struct Want {
    project: Option<Arc<Project>>,
    /// What is heard: the project without what is only seen.
    heard: Option<Arc<Project>>,
    at: f64,
    size: (u32, u32),
    quality: Quality,
    playing: bool,
    /// Bumped when it goes to another moment.
    jump: u64,
    /// Bumped by every change.
    n: u64,
    quit: bool,
}

#[derive(Default)]
struct Shared {
    want: Mutex<Want>,
    bell: Condvar,
    shot: Mutex<(Option<Shot>, bool)>,
    /// The window was told and has not looked yet.
    told: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct Preview {
    shared: Arc<Shared>,
    started: bool,
}

impl Drop for Preview {
    fn drop(&mut self) {
        lock(&self.shared.want).quit = true;
        self.shared.bell.notify_all();
    }
}

impl Preview {
    fn ask(&mut self, f: impl FnOnce(&mut Want)) {
        if !self.started && !cfg!(test) {
            self.started = true;
            let shared = self.shared.clone();
            std::thread::Builder::new().name("preview".into()).spawn(move || work(&shared)).ok();
        }
        let mut w = lock(&self.shared.want);
        f(&mut w);
        w.n += 1;
        drop(w);
        self.shared.bell.notify_all();
    }

    /// `seen` is drawn and `heard` played; they are the same but while a
    /// zoom is being aimed, which shows the frame without it.
    pub fn set(&mut self, seen: Arc<Project>, heard: Arc<Project>) {
        self.ask(|w| (w.project, w.heard) = (Some(seen), Some(heard)));
    }

    pub fn seek(&mut self, t: f64) {
        self.ask(|w| (w.at, w.jump) = (t, w.jump + 1));
    }

    pub fn play(&mut self, on: bool, t: f64) {
        self.ask(|w| (w.playing, w.at, w.jump) = (on, t, w.jump + 1));
    }

    /// The most it is worth making, in pixels.
    pub fn fit(&mut self, size: (u32, u32)) {
        if lock(&self.shared.want).size != size {
            self.ask(|w| w.size = size);
        }
    }

    pub fn quality(&mut self, q: Quality) {
        if lock(&self.shared.want).quality != q {
            self.ask(|w| w.quality = q);
        }
    }

    /// The newest frame; true: it got to the end on its own.
    pub fn take(&self) -> (Option<Shot>, bool) {
        self.shared.told.store(false, Ordering::Relaxed);
        let mut s = lock(&self.shared.shot);
        let ended = std::mem::take(&mut s.1);
        (s.0.clone(), ended)
    }
}

/// Same sound: the pieces and what is over them.
fn alike(a: &Project, b: &Project) -> bool {
    a.timeline == b.timeline && a.sounds == b.sounds && a.clips.len() == b.clips.len() && a.clips.iter().zip(&b.clips).all(|(a, b)| a.voice == b.voice)
}

/// What is playing.
struct Tape {
    player: Player,
    from: f64,
    project: Arc<Project>,
    jump: u64,
    /// The clean voices there were (`clean::done`).
    clean: u64,
    since: Instant,
}

impl Tape {
    fn now(&self, long: f64) -> f64 {
        (self.from + self.player.elapsed().map_or(0.0, |d| d.as_secs_f64() * 1000.0)).min(long)
    }
}

/// A light frame as big as the others: what shows it does not smooth it.
fn grown(pm: Pixmap, most: (u32, u32)) -> Pixmap {
    let k = (most.0 as f32 / pm.width() as f32).min(most.1 as f32 / pm.height() as f32).min(2.0);
    let side = |v: u32| (v as f32 * k).round().max(1.0) as u32;
    let (w, h) = (side(pm.width()), side(pm.height()));
    let Some(mut out) = Pixmap::new(w, h).filter(|_| k > 1.0) else { return pm };
    if pm.width() * 2 - w <= 4 && pm.height() * 2 - h <= 4 {
        twice(&pm, &mut out);
        return out;
    }
    let look = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
    let to = tiny_skia::Transform::from_scale(w as f32 / pm.width() as f32, h as f32 / pm.height() as f32);
    out.draw_pixmap(0, 0, pm.as_ref(), &look, to, None);
    out
}

/// `pm` twice as big, but for a few rows and columns: what is between two of
/// its pixels is half of each. Drawing it takes longer than a whole frame.
fn twice(pm: &Pixmap, out: &mut Pixmap) {
    let (from, to, h) = (pm.width() as usize * 4, out.width() as usize * 4, out.height() as usize);
    let half = |a: u32, b: u32| (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1);
    let px = |p: &[u8]| u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
    let data = out.data_mut();
    for (n, row) in pm.data().chunks_exact(from).enumerate().take(h.div_ceil(2)) {
        let (above, line) = data.split_at_mut(2 * n * to);
        let line = &mut line[..to];
        let next = row[4..].chunks_exact(4).chain(std::iter::once(&row[from - 4..]));
        for ((d, a), b) in line.chunks_mut(8).zip(row.chunks_exact(4)).zip(next) {
            d[..4].copy_from_slice(a);
            if let Some(d) = d.get_mut(4..8) {
                d.copy_from_slice(&half(px(a), px(b)).to_ne_bytes());
            }
        }
        if n > 0 {
            let (above, between) = above[(2 * n - 2) * to..].split_at_mut(to);
            for ((d, a), b) in between.iter_mut().zip(above.iter()).zip(line.iter()) {
                *d = ((u16::from(*a) + u16::from(*b)) / 2) as u8;
            }
        }
    }
    if h % 2 == 0 {
        data.copy_within((h - 2) * to..(h - 1) * to, (h - 1) * to);
    }
}

fn work(shared: &Shared) {
    let mut renderer: Option<Renderer> = None;
    let mut drawn: Option<Arc<Project>> = None;
    let mut playing: Option<Tape> = None;
    let (mut seen, mut id) = (0, 0u64);
    let (mut rough, mut resting) = (0, true);
    let times = std::env::var_os("NOSBAR_RENDER_TIMINGS").is_some();
    loop {
        let (project, heard, mut at, (size, quality), play, jump, asked, quit) = {
            let mut w = lock(&shared.want);
            while w.n == seen && playing.is_none() && !w.quit {
                if rough == 0 && resting {
                    w = shared.bell.wait(w).unwrap_or_else(|e| e.into_inner());
                } else if rough == 0 {
                    let (back, late) = shared.bell.wait_timeout(w, IDLE).unwrap_or_else(|e| e.into_inner());
                    w = back;
                    if late.timed_out() && w.n == seen {
                        // The window may ask for something meanwhile.
                        drop(w);
                        renderer.iter_mut().for_each(Renderer::rest);
                        resting = true;
                        w = lock(&shared.want);
                    }
                } else {
                    w = shared.bell.wait_timeout(w, SHARPER).unwrap_or_else(|e| e.into_inner()).0;
                    break;
                }
            }
            let asked = w.n != seen;
            seen = w.n;
            (w.project.clone(), w.heard.clone(), w.at, (w.size, w.quality), w.playing, w.jump, asked || rough == 0, w.quit)
        };
        if quit {
            return;
        }
        if let Some(p) = &project {
            if drawn.as_ref().is_none_or(|d| !Arc::ptr_eq(d, p)) {
                match &mut renderer {
                    Some(r) => r.set(p),
                    None => renderer = Some(Renderer::new(p)),
                }
                drawn = Some(p.clone());
            }
        }
        let (Some(r), Some(p)) = (renderer.as_mut(), drawn.as_ref()) else { continue };
        // The window has not said how big it is yet.
        if size.0 == 0 || size.1 == 0 {
            continue;
        }
        let started = Instant::now();
        let mut ended = false;
        if play {
            let long = cut::length(p);
            let same = |h: &Arc<Project>, tape: &Tape| Arc::ptr_eq(h, &tape.project) || alike(h, &tape.project);
            let stale = match (&playing, &heard) {
                (Some(tape), Some(h)) => tape.jump != jump || tape.clean != clean::done() || !same(h, tape),
                _ => true,
            };
            if stale {
                // Only the sound changed: it goes on from here.
                if let Some(tape) = playing.take().filter(|tape| tape.jump == jump) {
                    at = tape.now(long);
                    lock(&shared.want).at = at;
                }
                let project = heard.clone().unwrap_or_else(|| p.clone());
                let clean = clean::done();
                playing = Some(Tape { player: Player::start(&project, at), from: at, project, jump, clean, since: Instant::now() });
            }
            if let Some(tape) = &playing {
                if tape.player.elapsed().is_none() && tape.since.elapsed() > PATIENCE {
                    tape.player.give_up();
                }
                at = tape.now(long);
                ended = at >= long;
            }
        } else {
            playing = None;
        }
        if ended {
            playing = None;
            let mut w = lock(&shared.want);
            // Unless it was told something else meanwhile.
            if w.n == seen {
                (w.playing, w.at) = (false, at);
            }
        }
        let t = at.max(0.0) as u64;
        r.set_quality(quality);
        let pm = if quality == Quality::Light { grown(r.frame(t, (size.0.div_ceil(2), size.1.div_ceil(2))), size) } else { r.frame(t, size) };
        let worded = r.worded();
        resting = false;
        let placed = r.placed(t);
        if times {
            eprintln!("nosbar: preview: {at:.0} ms in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
        // Not for ever: a file that cannot be read is never ready.
        rough = match (r.settled(), asked) {
            (true, _) => 0,
            (_, true) => 50,
            _ => rough - 1,
        };
        {
            let mut s = lock(&shared.shot);
            // The same picture (what changed is elsewhere on the timeline) is
            // not drawn again.
            let same = s.0.take().filter(|s| s.pm.width() == pm.width() && s.pm.data() == pm.data());
            let pm = same.map_or_else(
                || {
                    id += 1;
                    Arc::new(pm)
                },
                |s| s.pm,
            );
            s.0 = Some(Shot { pm, at, id, placed, worded });
            s.1 |= ended;
        }
        if !shared.told.swap(true, Ordering::Relaxed) {
            super::wake();
        }
        if playing.is_some() {
            let left = Duration::from_secs_f64(1.0 / RATE).saturating_sub(started.elapsed());
            let w = lock(&shared.want);
            if w.n == seen && !left.is_zero() {
                let _ = shared.bell.wait_timeout(w, left);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_frame_is_as_big_as_the_others() {
        let pm = |w, h| Pixmap::new(w, h).unwrap();
        let size = |pm: Pixmap| (pm.width(), pm.height());
        assert_eq!(size(grown(pm(100, 50), (200, 120))), (200, 100));
        assert_eq!(size(grown(pm(90, 160), (300, 319))), (179, 319));
        // Each pixel where it was, and half of each between two.
        let mut small = pm(3, 2);
        small.data_mut().copy_from_slice(&[0, 40, 80, 120, 160, 200].map(|v: u8| [v, 255 - v, v / 2, 255]).concat());
        let red = |pm: &Pixmap| pm.data().chunks(4).map(|p| p[0]).collect::<Vec<_>>();
        assert_eq!(red(&grown(small.clone(), (6, 4))), [0, 20, 40, 60, 80, 80, 60, 80, 100, 120, 140, 140, 120, 140, 160, 180, 200, 200, 120, 140, 160, 180, 200, 200]);
        assert_eq!(red(&grown(small, (5, 4))), [0, 20, 40, 60, 80, 60, 80, 100, 120, 140, 120, 140, 160, 180, 200]);
        // As big as the video gets: it stays.
        assert_eq!(size(grown(pm(100, 50), (100, 50))), (100, 50));
    }
}
