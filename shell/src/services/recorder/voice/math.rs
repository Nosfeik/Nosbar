//! The threads and the few matrix operations the speech model needs. AVX2
//! where there is, plain loops where not. A matrix is a slice of rows.

use std::cell::{RefCell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};

// ------------------------------------------------------------------ threads

type Job = *const (dyn Fn(usize) + Sync);

struct Shared {
    job: UnsafeCell<Option<Job>>,
    total: AtomicUsize,
    next: AtomicUsize,
    /// There is a job that can be joined, and how many are in it.
    open: AtomicBool,
    inside: AtomicUsize,
    /// Goes up with each job.
    turn: AtomicUsize,
    asleep: AtomicUsize,
    quit: AtomicBool,
    broken: AtomicBool,
    lock: Mutex<()>,
    bell: Condvar,
}
// SAFETY: `job` is written only while nobody is inside (see `Pool::run`).
unsafe impl Sync for Shared {}
unsafe impl Send for Shared {}

/// Workers for as long as one transcription lasts.
pub struct Pool {
    shared: Arc<Shared>,
    workers: Vec<std::thread::JoinHandle<()>>,
    /// Not `Sync`: one job at a time, never from inside another.
    _mine: std::marker::PhantomData<std::cell::Cell<()>>,
}

/// How long a worker looks for more before it sleeps: the steps of the
/// decoder come microseconds apart.
const LOOKS: u32 = 4000;

impl Pool {
    /// `threads` counts the caller. Each worker runs `setup` first.
    pub fn new(threads: usize, setup: fn()) -> Pool {
        let shared = Arc::new(Shared {
            job: UnsafeCell::new(None),
            total: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            open: AtomicBool::new(false),
            inside: AtomicUsize::new(0),
            turn: AtomicUsize::new(0),
            asleep: AtomicUsize::new(0),
            quit: AtomicBool::new(false),
            broken: AtomicBool::new(false),
            lock: Mutex::new(()),
            bell: Condvar::new(),
        });
        let workers = (1..threads.max(1))
            // Fewer threads than asked for are slower, not wrong.
            .filter_map(|_| {
                let s = shared.clone();
                std::thread::Builder::new()
                    .name("captions".into())
                    .spawn(move || {
                        setup();
                        work(&s);
                    })
                    .ok()
            })
            .collect();
        Pool { shared, workers, _mine: std::marker::PhantomData }
    }

    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// `f(0..total)`, shared out one by one: the cores are not all as fast.
    pub fn run(&self, total: usize, f: impl Fn(usize) + Sync) {
        if total <= 1 || self.workers.is_empty() {
            (0..total).for_each(f);
            return;
        }
        let s = &*self.shared;
        let job: &(dyn Fn(usize) + Sync) = &f;
        // SAFETY: the job is closed and empty (end of the last `run`, and
        // there is no other: the pool isn't `Sync`), and this call doesn't
        // return until it is again, so `f` outlives every use.
        unsafe { *s.job.get() = Some(std::mem::transmute::<&(dyn Fn(usize) + Sync), Job>(job)) };
        s.total.store(total, SeqCst);
        s.next.store(0, SeqCst);
        s.open.store(true, SeqCst);
        s.turn.fetch_add(1, SeqCst);
        if s.asleep.load(SeqCst) > 0 {
            drop(s.lock.lock());
            s.bell.notify_all();
        }
        let close = Close(s);
        take(s, &f);
        drop(close);
        if s.broken.swap(false, SeqCst) {
            panic!("a worker of the captions failed");
        }
    }
}

/// Nobody else joins, and everyone has left.
struct Close<'a>(&'a Shared);
impl Drop for Close<'_> {
    fn drop(&mut self) {
        self.0.open.store(false, SeqCst);
        let mut n = 0u32;
        while self.0.inside.load(SeqCst) != 0 {
            n += 1;
            if n < 2000 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }
}

fn take(s: &Shared, f: &(dyn Fn(usize) + Sync)) {
    let total = s.total.load(SeqCst);
    loop {
        let i = s.next.fetch_add(1, SeqCst);
        if i >= total {
            return;
        }
        f(i);
    }
}

fn work(s: &Shared) {
    let mut seen = 0;
    loop {
        let mut looks = 0;
        while s.turn.load(SeqCst) == seen && !s.quit.load(SeqCst) {
            looks += 1;
            if looks < LOOKS {
                std::hint::spin_loop();
                continue;
            }
            let mut g = s.lock.lock().unwrap_or_else(|e| e.into_inner());
            s.asleep.fetch_add(1, SeqCst);
            while s.turn.load(SeqCst) == seen && !s.quit.load(SeqCst) {
                g = s.bell.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            s.asleep.fetch_sub(1, SeqCst);
        }
        if s.quit.load(SeqCst) {
            return;
        }
        seen = s.turn.load(SeqCst);
        s.inside.fetch_add(1, SeqCst);
        if s.open.load(SeqCst) {
            // SAFETY: open and with this one inside, `run` is waiting.
            let job = unsafe { (*s.job.get()).map(|j| &*j) };
            if let Some(job) = job {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| take(s, job))).is_err() {
                    s.broken.store(true, SeqCst);
                }
            }
        }
        s.inside.fetch_sub(1, SeqCst);
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        drop(self.shared.lock.lock());
        self.shared.bell.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

/// A slice several workers write to, each in its own places.
#[derive(Clone, Copy)]
pub struct Shares<T>(*mut T, usize);
unsafe impl<T: Send> Sync for Shares<T> {}
unsafe impl<T: Send> Send for Shares<T> {}
impl<T> Shares<T> {
    pub fn new(v: &mut [T]) -> Self {
        Shares(v.as_mut_ptr(), v.len())
    }
    pub fn len(&self) -> usize {
        self.1
    }
    /// # Safety
    /// Nobody else has any of `at..at + len` meanwhile.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn part(&self, at: usize, len: usize) -> &mut [T] {
        assert!(at.checked_add(len).is_some_and(|end| end <= self.1));
        std::slice::from_raw_parts_mut(self.0.add(at), len)
    }
    fn at(&self, at: usize) -> *mut T {
        debug_assert!(at < self.1);
        self.0.wrapping_add(at)
    }
}

/// `f(first row, rows)` over `v` in pieces, on all threads.
pub fn rows(pool: &Pool, v: &mut [f32], width: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    let n = v.len() / width;
    let step = n.div_ceil(pool.threads() * 4).max(8);
    let all = Shares::new(v);
    pool.run(n.div_ceil(step), |i| {
        let from = i * step;
        // SAFETY: pieces don't overlap.
        f(from, unsafe { all.part(from * width, step.min(n - from) * width) });
    });
}

// ----------------------------------------------------------------- matrices

/// The weights of a layer as they come in the file.
pub enum Data {
    F16(Vec<u16>),
    F32(Vec<f32>),
    /// In blocks of `BLOCK`, with how much one is in each of them.
    I8(Vec<f32>, Vec<i8>),
}
pub const BLOCK: usize = 32;

/// `out` rows of `inp` numbers.
pub struct Mat {
    pub out: usize,
    pub inp: usize,
    pub data: Data,
}

impl Mat {
    pub fn new(out: usize, inp: usize, data: Data) -> Mat {
        let len = match &data {
            Data::F16(v) => v.len(),
            Data::F32(v) => v.len(),
            Data::I8(by, v) => {
                assert!(inp.is_multiple_of(BLOCK) && by.len() * BLOCK == v.len());
                v.len()
            }
        };
        assert_eq!(len, out * inp);
        Mat { out, inp, data }
    }

    /// `to.len()` numbers of a row, from `from`.
    pub fn read(&self, row: usize, from: usize, to: &mut [f32]) {
        let at = row * self.inp + from;
        match &self.data {
            Data::F16(v) => widen(&v[at..at + to.len()], to),
            Data::F32(v) => to.copy_from_slice(&v[at..at + to.len()]),
            Data::I8(by, v) => {
                // From the middle of a block, if it is asked for so.
                for (i, (t, v)) in to.iter_mut().zip(&v[at..]).enumerate() {
                    *t = by[(at + i) / BLOCK] * f32::from(*v);
                }
            }
        }
    }
}

/// Columns done at once: two AVX registers.
pub const WIDE: usize = 16;
/// Rows done at once.
const TALL: usize = 6;
/// Inputs per round, so that they and their weights stay in the L1.
const DEEP: usize = 256;

thread_local! {
    static SCRATCH: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static SCRATCH2: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}
fn scratch<R>(which: &'static std::thread::LocalKey<RefCell<Vec<f32>>>, len: usize, f: impl FnOnce(&mut [f32]) -> R) -> R {
    which.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() < len {
            s.resize(len, 0.0);
        }
        f(&mut s[..len])
    })
}

/// `y = x · wᵀ + bias` for each of the rows of `x`.
pub fn linear(pool: &Pool, x: &[f32], w: &Mat, bias: Option<&[f32]>, y: &mut [f32]) {
    let n = x.len() / w.inp;
    assert!(x.len() == n * w.inp && y.len() == n * w.out && bias.is_none_or(|b| b.len() == w.out));
    if n == 0 {
        return;
    }
    let out = Shares::new(y);
    if n < TALL {
        // Few rows: the weights go by once, straight from memory.
        let step = (200_000 / (w.inp * n)).clamp(8, 4096);
        pool.run(w.out.div_ceil(step), |i| {
            let mut dots = [0.0f32; TALL];
            for o in i * step..((i + 1) * step).min(w.out) {
                match &w.data {
                    Data::F16(v) => dots_f16(&v[o * w.inp..(o + 1) * w.inp], x, &mut dots[..n]),
                    Data::I8(by, v) => {
                        let row = o * w.inp..(o + 1) * w.inp;
                        dots_i8(&by[row.start / BLOCK..row.end / BLOCK], &v[row], x, &mut dots[..n]);
                    }
                    Data::F32(v) => {
                        for (r, d) in dots[..n].iter_mut().enumerate() {
                            *d = dot(&v[o * w.inp..(o + 1) * w.inp], &x[r * w.inp..(r + 1) * w.inp]);
                        }
                    }
                }
                let b = bias.map_or(0.0, |b| b[o]);
                for (r, d) in dots[..n].iter().enumerate() {
                    // SAFETY: each output belongs to one piece.
                    unsafe { *out.at(r * w.out + o) = d + b };
                }
            }
        });
        return;
    }
    pool.run(w.out.div_ceil(WIDE), |p| {
        let from = p * WIDE;
        let cols = WIDE.min(w.out - from);
        scratch(&SCRATCH, DEEP * (WIDE + 1), |s| {
            let (panel, row) = s.split_at_mut(DEEP * WIDE);
            for k in (0..w.inp).step_by(DEEP) {
                let deep = DEEP.min(w.inp - k);
                if cols < WIDE {
                    panel.fill(0.0);
                }
                for c in 0..cols {
                    w.read(from + c, k, &mut row[..deep]);
                    for (i, v) in row[..deep].iter().enumerate() {
                        panel[i * WIDE + c] = *v;
                    }
                }
                // SAFETY: this panel's columns are written by nobody else.
                unsafe { tile(&x[k..], w.inp, n, &panel[..deep * WIDE], out, from, w.out, cols, k > 0) };
            }
        });
        if let Some(b) = bias {
            for r in 0..n {
                // SAFETY: as above.
                let y = unsafe { out.part(r * w.out + from, cols) };
                for (y, b) in y.iter_mut().zip(&b[from..]) {
                    *y += b;
                }
            }
        }
    });
}

/// `y[r][from + c] = Σ x[r·xs + k] · panel[k][c]`, on top of what is there
/// with `more`.
///
/// # Safety
/// Nobody else touches those columns of `y`, `ys` apart, in its `n` rows.
#[allow(clippy::too_many_arguments)]
unsafe fn tile(x: &[f32], xs: usize, n: usize, panel: &[f32], y: Shares<f32>, from: usize, ys: usize, cols: usize, more: bool) {
    let deep = panel.len() / WIDE;
    assert!(n > 0 && x.len() >= (n - 1) * xs + deep && y.1 >= (n - 1) * ys + from + cols);
    let mut edge = [0.0f32; TALL * WIDE];
    for r in (0..n).step_by(TALL) {
        let m = TALL.min(n - r);
        let xp = x.as_ptr().add(r * xs);
        if cols == WIDE {
            kernel(m, deep, xp, xs, panel.as_ptr(), y.at(r * ys + from), ys, more);
        } else {
            kernel(m, deep, xp, xs, panel.as_ptr(), edge.as_mut_ptr(), WIDE, false);
            for i in 0..m {
                let to = y.part((r + i) * ys + from, cols);
                for (t, e) in to.iter_mut().zip(&edge[i * WIDE..]) {
                    *t = if more { *t + e } else { *e };
                }
            }
        }
    }
}

/// Columns of a matrix in groups of `WIDE`, for `tile`. `n` by `d`: with
/// `turn` the `n` rows are the columns.
pub fn pack(x: &[f32], stride: usize, n: usize, d: usize, turn: bool, to: &mut Vec<f32>) {
    let (cols, deep) = if turn { (n, d) } else { (d, n) };
    to.clear();
    to.resize(cols.div_ceil(WIDE) * WIDE * deep, 0.0);
    for (p, panel) in to.chunks_exact_mut(deep * WIDE).enumerate() {
        let from = p * WIDE;
        let wide = WIDE.min(cols - from);
        if turn {
            for c in 0..wide {
                for (k, v) in x[(from + c) * stride..][..d].iter().enumerate() {
                    panel[k * WIDE + c] = *v;
                }
            }
        } else {
            for (k, row) in panel.chunks_exact_mut(WIDE).enumerate() {
                row[..wide].copy_from_slice(&x[k * stride + from..][..wide]);
            }
        }
    }
}

/// What one head looks at: its keys and values, packed.
#[derive(Default)]
pub struct Head {
    pub keys: Vec<f32>,
    pub values: Vec<f32>,
    /// How many of them.
    pub n: usize,
}

/// One head for some rows. `q`: rows `qs` apart, of `d` numbers, already
/// scaled. The answers go to `y`, `ys` apart, from column `from`. `look` gets the scores
/// before the softmax.
///
/// # Safety
/// Nobody else touches those columns of `y` in its `m` rows.
#[allow(clippy::too_many_arguments)]
pub unsafe fn attend(q: &[f32], qs: usize, m: usize, d: usize, h: &Head, y: Shares<f32>, from: usize, ys: usize, look: Option<&mut [f32]>) {
    let wide = h.n.div_ceil(WIDE) * WIDE;
    scratch(&SCRATCH2, wide * m, |s| {
        let all = Shares::new(s);
        for (p, panel) in h.keys.chunks_exact(d * WIDE).enumerate() {
            tile(q, qs, m, panel, all, p * WIDE, wide, WIDE, false);
        }
        if let Some(look) = look {
            for (r, to) in look.chunks_exact_mut(h.n).enumerate() {
                to.copy_from_slice(&s[r * wide..][..h.n]);
            }
        }
        for r in 0..m {
            softmax(&mut s[r * wide..][..h.n]);
        }
        for k in (0..h.n).step_by(DEEP) {
            let deep = DEEP.min(h.n - k);
            for (p, panel) in h.values.chunks_exact(h.n * WIDE).enumerate() {
                let cols = WIDE.min(d - p * WIDE);
                tile(&s[k..], wide, m, &panel[k * WIDE..(k + deep) * WIDE], y, from + p * WIDE, ys, cols, k > 0);
            }
        }
    });
}

// ------------------------------------------------------------- the machine's

fn avx() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c")
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// Calls the AVX2 version if there is, or the plain one.
macro_rules! best {
    ($avx:expr, $plain:expr) => {{
        #[cfg(target_arch = "x86_64")]
        {
            if avx() { $avx } else { $plain }
        }
        #[cfg(not(target_arch = "x86_64"))]
        $plain
    }};
}

/// # Safety
/// `m` rows of `k` numbers in `x`, `k` of `WIDE` in `b`, `m` rows of `WIDE` in `y`.
#[allow(clippy::too_many_arguments)]
unsafe fn kernel(m: usize, k: usize, x: *const f32, xs: usize, b: *const f32, y: *mut f32, ys: usize, more: bool) {
    best!(
        match m {
            1 => x86::kernel::<1>(k, x, xs, b, y, ys, more),
            2 => x86::kernel::<2>(k, x, xs, b, y, ys, more),
            3 => x86::kernel::<3>(k, x, xs, b, y, ys, more),
            4 => x86::kernel::<4>(k, x, xs, b, y, ys, more),
            5 => x86::kernel::<5>(k, x, xs, b, y, ys, more),
            _ => x86::kernel::<6>(k, x, xs, b, y, ys, more),
        },
        plain::kernel(m, k, x, xs, b, y, ys, more)
    )
}

pub fn widen(from: &[u16], to: &mut [f32]) {
    assert_eq!(from.len(), to.len());
    // SAFETY: same lengths, and the instructions are there.
    best!(unsafe { x86::widen(from, to) }, plain::widen(from, to));
}

/// One row of weights with each row of `x`.
fn dots_f16(w: &[u16], x: &[f32], to: &mut [f32]) {
    assert_eq!(x.len(), w.len() * to.len());
    // SAFETY: as above.
    best!(unsafe { x86::dots_f16(w, x, to) }, plain::dots_f16(w, x, to));
}

/// The same with weights in blocks.
fn dots_i8(by: &[f32], w: &[i8], x: &[f32], to: &mut [f32]) {
    assert!(x.len() == w.len() * to.len() && by.len() * BLOCK == w.len());
    // SAFETY: as above.
    best!(unsafe { x86::dots_i8(by, w, x, to) }, plain::dots_i8(by, w, x, to));
}

/// A number of 16 bits.
pub fn half(h: u16) -> f32 {
    plain::half(h)
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    // SAFETY: as above.
    best!(unsafe { x86::dot(a, b) }, plain::dot(a, b))
}

/// `y += a · x`.
pub fn add(y: &mut [f32], a: f32, x: &[f32]) {
    assert_eq!(y.len(), x.len());
    // SAFETY: as above.
    best!(unsafe { x86::add(y, a, x) }, plain::add(y, a, x));
}

pub fn softmax(x: &mut [f32]) {
    if x.is_empty() {
        return;
    }
    // SAFETY: the instructions are there.
    best!(unsafe { x86::softmax(x) }, plain::softmax(x));
}

pub fn gelu(x: &mut [f32]) {
    // SAFETY: as above.
    best!(unsafe { x86::gelu(x) }, plain::gelu(x));
}

/// Each row to mean 0 and variance 1, then `· scale + shift`.
pub fn norm(x: &[f32], scale: &[f32], shift: &[f32], y: &mut [f32]) {
    let d = scale.len();
    assert!(shift.len() == d && x.len() == y.len() && x.len() % d == 0);
    for (x, y) in x.chunks_exact(d).zip(y.chunks_exact_mut(d)) {
        // SAFETY: as above, all of `d`.
        best!(unsafe { x86::norm(x, scale, shift, y) }, plain::norm(x, scale, shift, y));
    }
}

mod plain {
    use super::WIDE;

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn kernel(m: usize, k: usize, x: *const f32, xs: usize, b: *const f32, y: *mut f32, ys: usize, more: bool) {
        for r in 0..m {
            let mut sum = [0.0f32; WIDE];
            for i in 0..k {
                let a = *x.add(r * xs + i);
                let b = &*b.add(i * WIDE).cast::<[f32; WIDE]>();
                for (s, b) in sum.iter_mut().zip(b) {
                    *s += a * b;
                }
            }
            let y = &mut *y.add(r * ys).cast::<[f32; WIDE]>();
            for (y, s) in y.iter_mut().zip(sum) {
                *y = if more { *y + s } else { s };
            }
        }
    }

    pub fn half(h: u16) -> f32 {
        let (sign, exp, man) = ((h >> 15) as u32, (h >> 10 & 31) as u32, (h & 1023) as u32);
        let v = match exp {
            // 2⁻²⁴ each: exact in an f32.
            0 => man as f32 * f32::from_bits(0x3380_0000),
            31 => f32::from_bits(0x7f80_0000 | man << 13),
            _ => f32::from_bits((exp + 112) << 23 | man << 13),
        };
        if sign == 1 { -v } else { v }
    }

    pub fn widen(from: &[u16], to: &mut [f32]) {
        for (f, t) in from.iter().zip(to) {
            *t = half(*f);
        }
    }

    pub fn dots_f16(w: &[u16], x: &[f32], to: &mut [f32]) {
        for (x, t) in x.chunks_exact(w.len()).zip(to) {
            *t = w.iter().zip(x).map(|(w, x)| half(*w) * x).sum();
        }
    }

    pub fn dots_i8(by: &[f32], w: &[i8], x: &[f32], to: &mut [f32]) {
        for (x, t) in x.chunks_exact(w.len()).zip(to) {
            let block = |((by, w), x): ((&f32, &[i8]), &[f32])| by * w.iter().zip(x).map(|(w, x)| f32::from(*w) * x).sum::<f32>();
            *t = by.iter().zip(w.chunks_exact(super::BLOCK)).zip(x.chunks_exact(super::BLOCK)).map(block).sum();
        }
    }

    pub fn dot(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(a, b)| a * b).sum()
    }

    pub fn add(y: &mut [f32], a: f32, x: &[f32]) {
        for (y, x) in y.iter_mut().zip(x) {
            *y += a * x;
        }
    }

    pub fn softmax(x: &mut [f32]) {
        let top = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut sum = 0.0;
        for v in x.iter_mut() {
            *v = (*v - top).exp();
            sum += *v;
        }
        for v in x {
            *v /= sum;
        }
    }

    /// Abramowitz and Stegun 7.1.26: off by 1.5e-7 at most.
    pub fn erf(x: f32) -> f32 {
        let a = x.abs();
        let t = 1.0 / (1.0 + super::ERF_P * a);
        let p = super::ERF.iter().fold(0.0, |p, c| p * t + c) * t;
        (1.0 - p * (-a * a).exp()).copysign(x)
    }

    pub fn gelu(x: &mut [f32]) {
        for v in x {
            *v *= 0.5 * (1.0 + erf(*v * std::f32::consts::FRAC_1_SQRT_2));
        }
    }

    pub fn norm(x: &[f32], scale: &[f32], shift: &[f32], y: &mut [f32]) {
        let n = x.len() as f32;
        let mean = x.iter().sum::<f32>() / n;
        let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
        let by = 1.0 / (var + super::TINY).sqrt();
        for i in 0..x.len() {
            y[i] = (x[i] - mean) * by * scale[i] + shift[i];
        }
    }
}

const TINY: f32 = 1e-5;
const ERF_P: f32 = 0.327_591_1;
const ERF: [f32; 5] = [1.061_405_4, -1.453_152_1, 1.421_413_8, -0.284_496_72, 0.254_829_6];

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{plain, WIDE};
    use std::arch::x86_64::*;

    #[target_feature(enable = "avx2,fma")]
    #[allow(clippy::needless_range_loop)]
    pub unsafe fn kernel<const M: usize>(k: usize, x: *const f32, xs: usize, b: *const f32, y: *mut f32, ys: usize, more: bool) {
        let mut l = [_mm256_setzero_ps(); M];
        let mut h = [_mm256_setzero_ps(); M];
        for i in 0..k {
            let bl = _mm256_loadu_ps(b.add(i * WIDE));
            let bh = _mm256_loadu_ps(b.add(i * WIDE + 8));
            for r in 0..M {
                let a = _mm256_set1_ps(*x.add(r * xs + i));
                l[r] = _mm256_fmadd_ps(a, bl, l[r]);
                h[r] = _mm256_fmadd_ps(a, bh, h[r]);
            }
        }
        for r in 0..M {
            let y = y.add(r * ys);
            if more {
                l[r] = _mm256_add_ps(l[r], _mm256_loadu_ps(y));
                h[r] = _mm256_add_ps(h[r], _mm256_loadu_ps(y.add(8)));
            }
            _mm256_storeu_ps(y, l[r]);
            _mm256_storeu_ps(y.add(8), h[r]);
        }
    }

    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn widen(from: &[u16], to: &mut [f32]) {
        let n = from.len() / 8 * 8;
        for i in (0..n).step_by(8) {
            _mm256_storeu_ps(to.as_mut_ptr().add(i), _mm256_cvtph_ps(_mm_loadu_si128(from.as_ptr().add(i).cast())));
        }
        plain::widen(&from[n..], &mut to[n..]);
    }

    #[target_feature(enable = "avx2,fma")]
    unsafe fn total(v: __m256) -> f32 {
        let v = _mm_add_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v));
        let v = _mm_add_ps(v, _mm_movehl_ps(v, v));
        _mm_cvtss_f32(_mm_add_ss(v, _mm_movehdup_ps(v)))
    }

    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn dots_f16(w: &[u16], x: &[f32], to: &mut [f32]) {
        match to.len() {
            1 => dots::<1>(w, x, to),
            2 => dots::<2>(w, x, to),
            3 => dots::<3>(w, x, to),
            4 => dots::<4>(w, x, to),
            5 => dots::<5>(w, x, to),
            _ => plain::dots_f16(w, x, to),
        }
    }

    #[target_feature(enable = "avx2,fma,f16c")]
    #[allow(clippy::needless_range_loop)]
    unsafe fn dots<const M: usize>(w: &[u16], x: &[f32], to: &mut [f32]) {
        let d = w.len();
        let n = d / 16 * 16;
        let mut l = [_mm256_setzero_ps(); M];
        let mut h = [_mm256_setzero_ps(); M];
        for i in (0..n).step_by(16) {
            let wl = _mm256_cvtph_ps(_mm_loadu_si128(w.as_ptr().add(i).cast()));
            let wh = _mm256_cvtph_ps(_mm_loadu_si128(w.as_ptr().add(i + 8).cast()));
            for r in 0..M {
                l[r] = _mm256_fmadd_ps(wl, _mm256_loadu_ps(x.as_ptr().add(r * d + i)), l[r]);
                h[r] = _mm256_fmadd_ps(wh, _mm256_loadu_ps(x.as_ptr().add(r * d + i + 8)), h[r]);
            }
        }
        for r in 0..M {
            to[r] = total(_mm256_add_ps(l[r], h[r]));
            for i in n..d {
                to[r] += plain::half(w[i]) * x[r * d + i];
            }
        }
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn dots_i8(by: &[f32], w: &[i8], x: &[f32], to: &mut [f32]) {
        match to.len() {
            1 => blocks::<1>(by, w, x, to),
            2 => blocks::<2>(by, w, x, to),
            3 => blocks::<3>(by, w, x, to),
            4 => blocks::<4>(by, w, x, to),
            5 => blocks::<5>(by, w, x, to),
            _ => plain::dots_i8(by, w, x, to),
        }
    }

    #[target_feature(enable = "avx2,fma")]
    #[allow(clippy::needless_range_loop)]
    unsafe fn blocks<const M: usize>(by: &[f32], w: &[i8], x: &[f32], to: &mut [f32]) {
        let d = w.len();
        let mut sum = [_mm256_setzero_ps(); M];
        for (b, by) in by.iter().enumerate() {
            let at = b * super::BLOCK;
            let wide = |i: usize| _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(w.as_ptr().add(at + i * 8).cast())));
            let four = [wide(0), wide(1), wide(2), wide(3)];
            let by = _mm256_set1_ps(*by);
            for r in 0..M {
                let x = x.as_ptr().add(r * d + at);
                let mut t = _mm256_mul_ps(four[0], _mm256_loadu_ps(x));
                for i in 1..4 {
                    t = _mm256_fmadd_ps(four[i], _mm256_loadu_ps(x.add(i * 8)), t);
                }
                sum[r] = _mm256_fmadd_ps(t, by, sum[r]);
            }
        }
        for r in 0..M {
            to[r] = total(sum[r]);
        }
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn dot(a: &[f32], b: &[f32]) -> f32 {
        let n = a.len() / 16 * 16;
        let (mut l, mut h) = (_mm256_setzero_ps(), _mm256_setzero_ps());
        let (pa, pb) = (a.as_ptr(), b.as_ptr());
        for i in (0..n).step_by(16) {
            l = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), l);
            h = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i + 8)), _mm256_loadu_ps(pb.add(i + 8)), h);
        }
        total(_mm256_add_ps(l, h)) + plain::dot(&a[n..], &b[n..])
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn add(y: &mut [f32], a: f32, x: &[f32]) {
        let n = y.len() / 8 * 8;
        let by = _mm256_set1_ps(a);
        for i in (0..n).step_by(8) {
            let p = y.as_mut_ptr().add(i);
            _mm256_storeu_ps(p, _mm256_fmadd_ps(by, _mm256_loadu_ps(x.as_ptr().add(i)), _mm256_loadu_ps(p)));
        }
        plain::add(&mut y[n..], a, &x[n..]);
    }

    /// eˣ, off by a few units in the last place.
    #[target_feature(enable = "avx2,fma")]
    unsafe fn exp(x: __m256) -> __m256 {
        let x = _mm256_max_ps(_mm256_min_ps(x, _mm256_set1_ps(88.0)), _mm256_set1_ps(-87.0));
        let n = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(_mm256_mul_ps(x, _mm256_set1_ps(std::f32::consts::LOG2_E)));
        // ln 2 in two parts, so that nothing is lost in the difference.
        let r = _mm256_fnmadd_ps(n, _mm256_set1_ps(0.693_359_4), x);
        let r = _mm256_fnmadd_ps(n, _mm256_set1_ps(-2.121_944_4e-4), r);
        let mut p = _mm256_set1_ps(1.0 / 720.0);
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.0 / 120.0));
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.0 / 24.0));
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.0 / 6.0));
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(0.5));
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.0));
        p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.0));
        let e = _mm256_slli_epi32::<23>(_mm256_add_epi32(_mm256_cvtps_epi32(n), _mm256_set1_epi32(127)));
        _mm256_mul_ps(p, _mm256_castsi256_ps(e))
    }

    /// Eight at a time, the last ones through a full register.
    #[target_feature(enable = "avx2,fma")]
    unsafe fn each(x: &mut [f32], fill: f32, f: unsafe fn(__m256, __m256) -> __m256, with: __m256) {
        let n = x.len() / 8 * 8;
        for i in (0..n).step_by(8) {
            let p = x.as_mut_ptr().add(i);
            _mm256_storeu_ps(p, f(_mm256_loadu_ps(p), with));
        }
        if n < x.len() {
            let mut last = [fill; 8];
            last[..x.len() - n].copy_from_slice(&x[n..]);
            _mm256_storeu_ps(last.as_mut_ptr(), f(_mm256_loadu_ps(last.as_ptr()), with));
            let m = x.len() - n;
            x[n..].copy_from_slice(&last[..m]);
        }
    }

    #[target_feature(enable = "avx2,fma")]
    unsafe fn exp_less(x: __m256, top: __m256) -> __m256 {
        exp(_mm256_sub_ps(x, top))
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn softmax(x: &mut [f32]) {
        let n = x.len() / 8 * 8;
        let mut top = _mm256_set1_ps(f32::NEG_INFINITY);
        for i in (0..n).step_by(8) {
            top = _mm256_max_ps(top, _mm256_loadu_ps(x.as_ptr().add(i)));
        }
        let mut tops = [0.0f32; 8];
        _mm256_storeu_ps(tops.as_mut_ptr(), top);
        let top = tops.iter().chain(&x[n..]).copied().fold(f32::NEG_INFINITY, f32::max);
        each(x, f32::NEG_INFINITY, exp_less, _mm256_set1_ps(top));
        let mut sum = _mm256_setzero_ps();
        for i in (0..n).step_by(8) {
            sum = _mm256_add_ps(sum, _mm256_loadu_ps(x.as_ptr().add(i)));
        }
        let sum = total(sum) + x[n..].iter().sum::<f32>();
        let by = _mm256_set1_ps(1.0 / sum);
        for i in (0..n).step_by(8) {
            let p = x.as_mut_ptr().add(i);
            _mm256_storeu_ps(p, _mm256_mul_ps(_mm256_loadu_ps(p), by));
        }
        for v in &mut x[n..] {
            *v /= sum;
        }
    }

    #[target_feature(enable = "avx2,fma")]
    unsafe fn gelu8(x: __m256, _: __m256) -> __m256 {
        let sign = _mm256_set1_ps(-0.0);
        let one = _mm256_set1_ps(1.0);
        let a = _mm256_mul_ps(_mm256_andnot_ps(sign, x), _mm256_set1_ps(std::f32::consts::FRAC_1_SQRT_2));
        let t = _mm256_div_ps(one, _mm256_fmadd_ps(_mm256_set1_ps(super::ERF_P), a, one));
        let mut p = _mm256_setzero_ps();
        for c in super::ERF {
            p = _mm256_fmadd_ps(p, t, _mm256_set1_ps(c));
        }
        let e = exp(_mm256_xor_ps(_mm256_mul_ps(a, a), sign));
        let erf = _mm256_fnmadd_ps(_mm256_mul_ps(p, t), e, one);
        let erf = _mm256_or_ps(erf, _mm256_and_ps(x, sign));
        _mm256_mul_ps(_mm256_mul_ps(x, _mm256_set1_ps(0.5)), _mm256_add_ps(one, erf))
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn gelu(x: &mut [f32]) {
        each(x, 0.0, gelu8, _mm256_setzero_ps());
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn norm(x: &[f32], scale: &[f32], shift: &[f32], y: &mut [f32]) {
        let d = x.len();
        let n = d / 8 * 8;
        let px = x.as_ptr();
        let mut sum = _mm256_setzero_ps();
        for i in (0..n).step_by(8) {
            sum = _mm256_add_ps(sum, _mm256_loadu_ps(px.add(i)));
        }
        let mean = (total(sum) + x[n..].iter().sum::<f32>()) / d as f32;
        let m = _mm256_set1_ps(mean);
        let mut sum = _mm256_setzero_ps();
        for i in (0..n).step_by(8) {
            let v = _mm256_sub_ps(_mm256_loadu_ps(px.add(i)), m);
            sum = _mm256_fmadd_ps(v, v, sum);
        }
        let var = (total(sum) + x[n..].iter().map(|v| (v - mean) * (v - mean)).sum::<f32>()) / d as f32;
        let by = 1.0 / (var + super::TINY).sqrt();
        let b = _mm256_set1_ps(by);
        for i in (0..n).step_by(8) {
            let v = _mm256_mul_ps(_mm256_sub_ps(_mm256_loadu_ps(px.add(i)), m), b);
            let v = _mm256_fmadd_ps(v, _mm256_loadu_ps(scale.as_ptr().add(i)), _mm256_loadu_ps(shift.as_ptr().add(i)));
            _mm256_storeu_ps(y.as_mut_ptr().add(i), v);
        }
        for i in n..d {
            y[i] = (x[i] - mean) * by * scale[i] + shift[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
            })
            .collect()
    }
    fn close(a: &[f32], b: &[f32], by: f32) {
        assert_eq!(a.len(), b.len());
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            assert!((a - b).abs() <= by, "{i}: {a} {b}");
        }
    }

    #[test]
    fn a_layer_is_the_product_whatever_its_size() {
        let pool = Pool::new(3, || {});
        for (n, inp, out) in [(1, 7, 5), (3, 64, 33), (5, 40, 16), (6, 16, 16), (7, 300, 17), (20, 513, 40)] {
            let (x, w, b) = (some(n * inp, 1), some(out * inp, 2), some(out, 3));
            let mut want = vec![0.0; n * out];
            for r in 0..n {
                for o in 0..out {
                    want[r * out + o] = b[o] + (0..inp).map(|k| x[r * inp + k] * w[o * inp + k]).sum::<f32>();
                }
            }
            let mut got = vec![9.0; n * out];
            linear(&pool, &x, &Mat::new(out, inp, Data::F32(w)), Some(&b), &mut got);
            close(&got, &want, 1e-4);
        }
    }

    #[test]
    fn a_machine_without_avx_gets_the_same() {
        let (x, b) = (some(6 * 40, 1), some(37 * WIDE, 2));
        for m in 1..=TALL {
            for more in [false, true] {
                let (mut fast, mut slow) = (some(6 * 20, 3), some(6 * 20, 3));
                // SAFETY: 37 of the 40 in each row of `x`, 16 of the 20 in `y`.
                unsafe {
                    kernel(m, 37, x.as_ptr(), 40, b.as_ptr(), fast.as_mut_ptr(), 20, more);
                    plain::kernel(m, 37, x.as_ptr(), 40, b.as_ptr(), slow.as_mut_ptr(), 20, more);
                }
                close(&fast, &slow, 1e-5);
            }
        }
        let (mut fast, mut slow) = (some(29, 4), some(29, 4));
        add(&mut fast, 0.3, &x[..29]);
        plain::add(&mut slow, 0.3, &x[..29]);
        close(&fast, &slow, 1e-6);
        assert!((dot(&x[..45], &b[..45]) - plain::dot(&x[..45], &b[..45])).abs() < 1e-5);
    }

    #[test]
    fn weights_in_blocks_are_the_same_product() {
        let v: Vec<i8> = (0..96 * 20).map(|i: i32| (i * 37 % 255 - 127) as i8).collect();
        let by = some(3 * 20, 5);
        let full: Vec<f32> = v.iter().enumerate().map(|(i, v)| by[i / BLOCK] * f32::from(*v)).collect();
        let (small, full) = (Mat::new(20, 96, Data::I8(by, v)), Mat::new(20, 96, Data::F32(full)));
        let (mut a, mut b) = ([0.0; 10], [0.0; 10]);
        small.read(3, 30, &mut a);
        full.read(3, 30, &mut b);
        assert_eq!(a, b);
        let pool = Pool::new(2, || {});
        // One by one from memory, and many at once.
        for n in [1, 2, 3, 4, 5, 9] {
            let x = some(96 * n, 6);
            let (mut a, mut b) = (vec![0.0; 20 * n], vec![0.0; 20 * n]);
            linear(&pool, &x, &small, None, &mut a);
            linear(&pool, &x, &full, None, &mut b);
            close(&a, &b, 2e-3);
        }
    }

    #[test]
    fn half_floats() {
        let all: Vec<u16> = (0..=u16::MAX).collect();
        let mut fast = vec![0.0; all.len()];
        widen(&all, &mut fast);
        for (h, f) in all.iter().zip(fast) {
            let p = plain::half(*h);
            assert!(p == f || p.is_nan() && f.is_nan(), "{h:#x}: {p} {f}");
        }
        assert_eq!([plain::half(0x3c00), plain::half(0xc000), plain::half(0x3555), plain::half(1)], [1.0, -2.0, 0.333_251_95, 5.960_464_5e-8]);
        let (w, x) = (vec![0x3c00u16; 37], some(37 * 3, 4));
        let mut dots = [0.0; 3];
        dots_f16(&w, &x, &mut dots);
        close(&dots, &[x[..37].iter().sum(), x[37..74].iter().sum(), x[74..].iter().sum()], 1e-5);
    }

    #[test]
    fn the_curves() {
        // Φ(x)·x from tables: exact to seven figures.
        let mut x = [-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 10.0, -10.0];
        let want = [-0.004_049_69, -0.158_655_25, -0.154_268_77, 0.0, 0.345_731_23, 0.841_344_75, 1.954_499_7, 2.995_950_3, 10.0, 0.0];
        let mut slow = x;
        gelu(&mut x);
        close(&x, &want, 2e-6);
        plain::gelu(&mut slow);
        close(&slow, &want, 2e-6);

        let mut x = some(29, 5).iter().map(|v| v * 12.0).collect::<Vec<_>>();
        let mut slow = x.clone();
        softmax(&mut x);
        plain::softmax(&mut slow);
        close(&x, &slow, 1e-6);
        assert!((x.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        let mut far = [0.0, -1000.0, f32::NEG_INFINITY];
        softmax(&mut far);
        close(&far, &[1.0, 0.0, 0.0], 1e-30);

        let (x, scale, shift) = (some(21, 6), some(21, 7), some(21, 8));
        let (mut a, mut b) = (vec![0.0; 21], vec![0.0; 21]);
        norm(&x, &scale, &shift, &mut a);
        plain::norm(&x, &scale, &shift, &mut b);
        close(&a, &b, 1e-6);
    }

    #[test]
    fn a_head_is_a_weighted_mean_of_its_values() {
        let (m, n, d) = (8, 35, 20);
        let (q, k, v) = (some(m * d, 1), some(n * d, 2), some(n * d, 3));
        let mut h = Head { n, ..Head::default() };
        pack(&k, d, n, d, true, &mut h.keys);
        pack(&v, d, n, d, false, &mut h.values);
        let (mut y, mut look) = (vec![0.0; m * d], vec![0.0; m * n]);
        unsafe { attend(&q, d, m, d, &h, Shares::new(&mut y), 0, d, Some(&mut look)) };
        for r in 0..m {
            let mut w: Vec<f32> = (0..n).map(|i| (0..d).map(|c| q[r * d + c] * k[i * d + c]).sum()).collect();
            close(&look[r * n..][..n], &w, 1e-5);
            plain::softmax(&mut w);
            let want: Vec<f32> = (0..d).map(|c| (0..n).map(|i| w[i] * v[i * d + c]).sum()).collect();
            close(&y[r * d..][..d], &want, 1e-5);
        }
    }

    #[test]
    fn everything_is_done_once_and_the_pool_can_go() {
        let pool = Pool::new(4, || {});
        for total in [0, 1, 2, 3, 50, 1000] {
            let done: Vec<AtomicUsize> = (0..total).map(|_| AtomicUsize::new(0)).collect();
            pool.run(total, |i| {
                done[i].fetch_add(1, SeqCst);
            });
            assert!(done.iter().all(|d| d.load(SeqCst) == 1));
        }
        // Asleep and back.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let n = AtomicUsize::new(0);
        pool.run(9, |i| {
            n.fetch_add(i, SeqCst);
        });
        assert_eq!(n.load(SeqCst), 36);
        // One that fails doesn't leave the rest waiting.
        let bad = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pool.run(64, |i| assert!(i != 40))));
        assert!(bad.is_err());
        pool.run(4, |_| {});
    }
}
