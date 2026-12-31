//! What is behind the glass where there are no windows (`ui::glass`): the
//! wallpaper, which is the shell's own (`wallpaper_wl`), frosted and toned once
//! for each output that shows it. Only while the theme is of glass.
//!
//! It takes the time of many frames, so a thread of its own makes it, that
//! sleeps the rest of the time: when the wallpaper, the outputs or the theme
//! change, it makes the last one that was asked for and forgets the others. The
//! pixels are the ones that are up: to read the file again took a second and more,
//! and a change of theme waited for it. What does not depend on the theme is made once
//! for each wallpaper (`Ground`): from dark to light is the light of a few cells.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use crate::ui::glass::{self, Behind, Ground, Recipe};

/// An output that shows the wallpaper: its name, its size in pixels, and how many
/// of them a logical one is.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub output: String,
    pub size: (u32, u32),
    pub scale: f32,
    /// None: they have to be read from the file.
    pub px: Option<Pixels>,
}

/// The memory it is shown from, `[b, g, r, _]` for each pixel, row after row.
#[derive(Clone, Debug)]
pub struct Pixels {
    pub fd: Arc<OwnedFd>,
    /// Of the picture: at the start it is half as big as the output, for the moment that
    /// it takes to read the file.
    pub size: (u32, u32),
}
impl PartialEq for Pixels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.fd, &other.fd)
    }
}
impl Pixels {
    /// As a pane wants them. From wherever they are: nobody else's place in it moves.
    fn read(&self, size: (u32, u32)) -> Option<Vec<u32>> {
        let px = self.own()?;
        if size == self.size {
            return Some(px);
        }
        let (w, h) = (size.0 as usize, self.size.0 as usize);
        let of = |i: usize, n: u32, m: u32| (i * m as usize / n as usize).min(m as usize - 1);
        let mut out = vec![0u32; w * size.1 as usize];
        glass::rows(&mut out, w, |y, row| {
            let from = &px[of(y, size.1, self.size.1) * h..][..h];
            row.iter_mut().enumerate().for_each(|(x, p)| *p = from[of(x, size.0, self.size.0)]);
        });
        Some(out)
    }
    fn own(&self) -> Option<Vec<u32>> {
        let (w, h) = self.size;
        let file = File::from(self.fd.try_clone().ok()?);
        let mut px = vec![0u32; w as usize * h as usize];
        let each = w as usize * 128;
        glass::rows(&mut px, each, |i, part| {
            // SAFETY: any four bytes are a pixel, and the other way around.
            let bytes = unsafe { std::slice::from_raw_parts_mut(part.as_mut_ptr().cast::<u8>(), part.len() * 4) };
            if file.read_exact_at(bytes, (i * each * 4) as u64).is_ok() {
                part.iter_mut().for_each(|p| *p = glass::swapped(*p) | 0xff00_0000);
            }
        });
        // It was shorter than it says.
        px.last().is_some_and(|p| *p != 0).then_some(px)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Asked {
    path: Option<PathBuf>,
    outputs: Vec<Shown>,
    /// None: the theme is ink, or nobody asked yet.
    recipe: Option<Recipe>,
}

impl Asked {
    /// All that is new in it is that the whole picture came, after a smaller one of the
    /// same: what was made of that is as good, frosted.
    fn better(&self, was: &Self) -> bool {
        let small = |s: &Shown| s.px.as_ref().is_some_and(|px| px.size != s.size);
        (&self.path, self.recipe, self.outputs.len()) == (&was.path, was.recipe, was.outputs.len())
            && self.outputs.iter().zip(&was.outputs).all(|(a, b)| (&a.output, a.size, a.scale) == (&b.output, b.size, b.scale) && (a.px == b.px || small(b) && !small(a)))
    }
}

struct State {
    asked: Asked,
    /// One more each time that something of it changes.
    turn: u64,
    /// Not before: the new wallpaper is on its way in.
    from: Option<Instant>,
    /// Its recipe is a step of a glass that is being made, with the pointer down (`step`).
    moves: bool,
}
static STATE: Mutex<State> = Mutex::new(State { asked: Asked { path: None, outputs: Vec::new(), recipe: None }, turn: 0, from: None, moves: false });
static NEWS: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn change(f: impl FnOnce(&mut State)) {
    let mut s = state();
    let was = s.asked.clone();
    f(&mut s);
    if s.asked == was || s.asked.better(&was) {
        return;
    }
    s.turn += 1;
    // Nothing to do, and never was: no thread.
    let starts = s.asked.recipe.is_some();
    drop(s);
    NEWS.notify_all();
    if starts {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let _ = std::thread::Builder::new().name("glass-wall".into()).spawn(run);
        });
    }
}

/// From when a picture is there until the panes set off for it: each of them is painted with it
/// before. Waiting for the wallpaper to be half way in and then for that, they went once it was
/// all there.
const LATE: Duration = Duration::from_millis(140);

/// The wallpaper that is up from now on, and where; it takes `comes` to come in.
/// None: another program draws it, and nobody knows what is there.
pub fn shows(path: Option<&Path>, outputs: Vec<Shown>, comes: Duration) {
    let recipe = Recipe::now();
    // The panes go where the wave of it is: they have to be painted before it gets there.
    let waves = outputs.iter().any(|o| crate::ui::wave::at(&o.output, Instant::now()).is_some());
    change(|s| {
        // With what is in front of it half way in, they are one change.
        s.from = (!waves).then(|| Instant::now() + comes.mul_f32(0.4).saturating_sub(LATE));
        s.asked = Asked { path: path.map(Path::to_owned), outputs, recipe };
        s.moves = false;
    });
}

/// All that is of glass is painted for the wallpaper that comes: it may.
pub fn ready() {
    super::wallpaper_wl::go();
}

/// What was made last, of `State::turn`.
static DONE: AtomicU64 = AtomicU64::new(0);

/// There is another one to come: of a theme or a wallpaper that is new.
pub fn pending() -> bool {
    let s = state();
    !s.moves && s.asked.recipe.is_some() && s.asked.path.is_some() && !s.asked.outputs.is_empty() && s.turn != DONE.load(Ordering::Acquire)
}

/// The theme may be another one.
pub fn look() {
    step(false);
}
/// The same. `moves`: the pointer has not let go of it, and there is another one to come
/// after it. Each that is made shows, or nothing would until the hand rests; and nobody
/// waits for the last.
pub fn step(moves: bool) {
    let recipe = Recipe::now();
    change(|s| (s.asked.recipe, s.moves) = (recipe, moves));
}
/// What comes is a step of something on the move: it is followed, with no change of colors.
pub fn moves() -> bool {
    state().moves
}

/// Its pixels at that size, for a while: a theme that is being made asks many
/// times for the same ones.
type Kept = Option<(PathBuf, (u32, u32), Vec<u32>)>;
const KEEP: Duration = Duration::from_secs(20);

fn run() {
    // As urgent as the UI: a change of theme waits for it.
    let mut done = 0;
    let mut kept: Kept = None;
    let mut put: Vec<String> = Vec::new();
    let mut grounds: Vec<(PathBuf, Shown, Ground)> = Vec::new();
    loop {
        let (asked, turn, from) = {
            let mut s = state();
            while s.turn == done {
                if kept.is_none() {
                    s = NEWS.wait(s).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                let (now, late) = NEWS.wait_timeout(s, KEEP).unwrap_or_else(|e| e.into_inner());
                s = now;
                if late.timed_out() {
                    kept = None;
                    drop(s);
                    super::wallpaper::trim();
                    s = state();
                }
            }
            (s.asked.clone(), s.turn, s.from)
        };
        done = turn;
        let began = Instant::now();
        let mut made: Vec<(&Shown, Arc<Behind>)> = Vec::new();
        if let (Some(path), Some(recipe)) = (&asked.path, &asked.recipe) {
            for out in &asked.outputs {
                let s = state();
                if s.turn != turn && !s.moves {
                    break;
                }
                drop(s);
                let same = made.iter().find(|(o, _)| (o.size, o.scale) == (out.size, out.scale)).map(|m| m.1.clone());
                let one = same.or_else(|| {
                    let size = (out.size.0 as usize, out.size.1 as usize);
                    let px = || out.px.as_ref().and_then(|px| px.read(out.size));
                    let i = grounds.iter().position(|(p, o, g)| p == path && (o.size, &o.px) == (out.size, &out.px) && g.fits(recipe, size, out.scale));
                    if let Some(i) = i.filter(|_| out.px.is_some()) {
                        return Some(Arc::new(grounds[i].2.glass(recipe, Some(&px))));
                    }
                    if let Some(px) = px() {
                        let mut ground = Ground::of(&px, size, (0, 0), out.scale, recipe, None);
                        let b = Arc::new(ground.glass(recipe, None));
                        grounds.retain(|(_, o, _)| o.output != out.output);
                        grounds.push((path.clone(), out.clone(), ground));
                        return Some(b);
                    }
                    let of = |px: &[u32]| Arc::new(Behind::of(px, size, (0, 0), out.scale, recipe, None));
                    if kept.as_ref().is_none_or(|(p, size, _)| (p, *size) != (path, out.size)) {
                        kept = pixels(path, out.size).map(|px| (path.clone(), out.size, px));
                    }
                    Some(of(&kept.as_ref()?.2))
                });
                made.extend(one.map(|b| (out, b)));
            }
        }
        crate::ui::frames::step("glass-wall", "-", began);
        // Not of a wallpaper that went, nor its pixels; and once the ink is back, only what
        // takes little.
        grounds.retain(|(p, o, _)| asked.path.as_ref() == Some(p) && asked.outputs.iter().any(|n| (&n.output, &n.px) == (&o.output, &o.px)));
        if asked.recipe.is_none() {
            grounds.iter_mut().for_each(|g| g.2.rest());
        }
        let mut s = state();
        // The new wallpaper is still behind the old one.
        while let Some(left) = from.map(|t| t.saturating_duration_since(Instant::now())).filter(|d| !d.is_zero() && s.turn == turn) {
            s = NEWS.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let along = s.moves && !made.is_empty() && (&s.asked.path, &s.asked.outputs) == (&asked.path, &asked.outputs);
        if s.turn != turn && !along {
            // Another one was asked for meanwhile: that one.
            continue;
        }
        drop(s);
        for old in put.iter().filter(|o| !made.iter().any(|(m, _)| m.output == **o)) {
            glass::swap(old, None, None).into_iter().for_each(super::memory::let_go);
        }
        put = made.iter().map(|(o, _)| o.output.clone()).collect();
        let all: Vec<_> = made.iter().map(|(_, b)| b.clone()).collect();
        for (out, b) in made {
            // (32 MB that nobody may touch the memory of the process while they go: not now, and
            // not by who paints, that has it too.)
            glass::swap(&out.output, None, Some(b)).into_iter().for_each(super::memory::let_go);
        }
        DONE.store(turn, Ordering::Release);
        crate::bus::wake_ui();
        // The first pane that is painted over it asks for these: here, and not in its turn.
        all.iter().for_each(|b| drop(b.cells().clone()));
        super::behind::look();
        super::wallpaper::trim();
    }
}

/// As `wallpaper_wl` puts it on an output of that size: it covers it all, cut in
/// the middle.
fn pixels(path: &Path, (w, h): (u32, u32)) -> Option<Vec<u32>> {
    let img = super::wallpaper::open(path).map_err(|e| eprintln!("nosbar: glass: {e}")).ok()?;
    if img.width() < w || img.height() < h {
        // It gets bigger: between its pixels.
        let fit = img.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgb8();
        return Some(fit.pixels().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect());
    }
    Some(fitted(&img.into_rgb8(), (w as usize, h as usize)))
}

/// `img` over all of `w`x`h`, cut in the middle: each pixel is the mean of the ones
/// it covers. It is seen softened: what a better filter keeps would be lost, and
/// that takes longer than all the rest.
fn fitted(img: &image::RgbImage, (w, h): (usize, usize)) -> Vec<u32> {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let mut out = vec![0xff00_0000u32; w * h];
    if iw == 0 || ih == 0 || w == 0 {
        return out;
    }
    let step = (iw as f32 / w as f32).min(ih as f32 / h as f32);
    let from = ((iw as f32 - w as f32 * step) / 2.0, (ih as f32 - h as f32 * step) / 2.0);
    // From which to which, one at least.
    let part = |i: usize, from: f32, most: usize| {
        let a = ((from + i as f32 * step + 0.01) as usize).min(most - 1);
        (a, ((from + (i + 1) as f32 * step - 0.01).ceil() as usize).clamp(a + 1, most))
    };
    let across: Vec<(usize, usize)> = (0..w).map(|x| part(x, from.0, iw)).collect();
    let px = img.as_raw();
    glass::rows(&mut out, w, |y, row| {
        let (y0, y1) = part(y, from.1, ih);
        for (to, &(x0, x1)) in row.iter_mut().zip(&across) {
            let mut sum = [0u32; 3];
            for y in y0..y1 {
                for p in px[(y * iw + x0) * 3..(y * iw + x1) * 3].as_chunks::<3>().0 {
                    (0..3).for_each(|i| sum[i] += u32::from(p[i]));
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            let c = sum.map(|s| (s + n / 2) / n);
            *to = c[0] | c[1] << 8 | c[2] << 16 | 0xff00_0000;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_the_pixels_that_are_up() {
        use std::io::Write;
        let (w, h) = (300u32, 200u32);
        let mut file = tempfile();
        let bytes: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, (i >> 8) as u8, 7, 0]).collect();
        file.write_all(&bytes).unwrap();
        let px = Pixels { fd: Arc::new(file.into()), size: (w, h) };
        let got = px.read((w, h)).unwrap();
        for i in [0u32, 1, 299, 300, 40_001, w * h - 1] {
            assert_eq!(got[i as usize], u32::from_le_bytes([7, (i >> 8) as u8, i as u8, 255]), "{i}");
        }
        // It is of that size and no other.
        assert_eq!(px.read((w, h)).unwrap(), got);
        assert!(Pixels { size: (w, h + 200), ..px.clone() }.read((w, h + 200)).is_none());
        // One half as big is as big as it.
        let twice = px.read((2 * w, 2 * h)).unwrap();
        for (x, y) in [(0, 0), (1, 1), (2, 0), (599, 399), (301, 77)] {
            assert_eq!(twice[y * 600 + x], got[y / 2 * 300 + x / 2], "{x} {y}");
        }
        // And the whole one that comes later changes nothing; another wallpaper does.
        let of = |path: &str, px: &Pixels| Asked { path: Some(path.into()), outputs: vec![Shown { output: "eDP-1".into(), size: (600, 400), scale: 1.25, px: Some(px.clone()) }], recipe: Some(Recipe::default()) };
        let whole = Pixels { fd: Arc::new(tempfile().into()), size: (600, 400) };
        assert!(of("a", &whole).better(&of("a", &px)) && !of("b", &whole).better(&of("a", &px)));
        assert!(!of("a", &px).better(&of("a", &whole)) && !of("a", &whole).better(&of("a", &Pixels { fd: Arc::new(tempfile().into()), size: (600, 400) })));
    }
    fn tempfile() -> File {
        // SAFETY: a new descriptor, that is only ours.
        unsafe { std::os::fd::FromRawFd::from_raw_fd(libc::memfd_create(c"test".as_ptr(), libc::MFD_CLOEXEC)) }
    }

    #[test]
    fn it_covers_an_output_as_the_wallpaper_does() {
        let dir = std::env::temp_dir().join(format!("nosbar-glass-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("w.png");
        // Twice as wide as the output: its sides are cut.
        image::RgbImage::from_fn(400, 100, |x, _| if (100..300).contains(&x) { image::Rgb([200, 40, 40]) } else { image::Rgb([0, 0, 255]) }).save(&file).unwrap();
        let px = pixels(&file, (200, 100)).unwrap();
        assert_eq!(px.len(), 200 * 100);
        assert!(px.iter().all(|p| *p == u32::from_le_bytes([200, 40, 40, 255])));
        // Bigger than the picture, and smaller by no whole number.
        for size in [(300, 260), (71, 53)] {
            let px = pixels(&file, size).unwrap();
            assert_eq!(px.len(), (size.0 * size.1) as usize);
            assert!(px.iter().all(|p| *p == u32::from_le_bytes([200, 40, 40, 255])), "{size:?}");
        }
        assert!(pixels(&dir.join("no.png"), (10, 10)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
