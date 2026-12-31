//! DeepFilterNet3, 10 ms at a time: a network says how much of each of 32
//! bands of the sound is a voice, and for the 96 lowest frequencies (up to
//! 4.8 kHz) how to put it back together from five moments of it.
//!
//! Written after libDF, by Hendrik Schröter (MIT or Apache-2.0), which
//! needs a runtime almost as big as nosbar for this. That one leaves parts
//! out of the moments with little noise or no voice, to be quicker; heard
//! from start to end that costs the voice more than it saves (3 to 10 dB of
//! what is not it), and here nobody waits: all of it runs, always.

use std::collections::VecDeque;
use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::super::voice::math::{add, dot};
use super::file::{self, Conv, Graph, Gru, Tensor};

/// 10 ms.
pub const HOP: usize = 480;
const WINDOW: usize = HOP * 2;
const FREQS: usize = HOP + 1;
const BANDS: usize = 32;
const LOW: usize = 96;
/// Moments that make one, for the low frequencies.
const TAPS: usize = 5;
/// Channels of the network, and of what goes between its three parts.
const WIDE: usize = 64;
const EMB: usize = 512;
/// How fast it gets used to how loud each frequency is: a second.
const SLOW: f32 = 0.99;
/// Nothing at all for this many hops: it waits as it is.
const STILL: usize = 12;

pub struct Net {
    enc: Graph,
    erb: Graph,
    low: Graph,
    /// Hops it hears after the one it answers for.
    ahead: usize,
}

impl Net {
    /// From the archive it comes in.
    pub fn read(archive: &[u8], ahead: usize) -> Result<Net, String> {
        let files = file::unpack(archive)?;
        let graph = |name: &str| file::graph(files.get(name).ok_or_else(|| format!("no {name}"))?).map_err(|e| format!("{name}: {e}"));
        let net = Net { enc: graph("enc.onnx")?, erb: graph("erb_dec.onnx")?, low: graph("df_dec.onnx")?, ahead };
        let size = |g: &Graph| (g.convs.len(), g.grus.len(), g.lines.len());
        match (size(&net.enc), size(&net.erb), size(&net.low)) {
            ((11, 1, 3), (11, 2, 2), (2, 2 | 3, 3)) => Ok(net),
            other => Err(format!("another network: {other:?}")),
        }
    }

    /// How late it answers, in hops: its own window and what it waits for.
    pub fn late(&self) -> usize {
        1 + self.ahead
    }
}

// --------------------------------------------------------------- the layers

fn relu(mut x: Vec<f32>) -> Vec<f32> {
    x.iter_mut().for_each(|v| *v = v.max(0.0));
    x
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// `[channel][frequency]` to `[frequency][channel]`, or back.
fn turn(x: &[f32], rows: usize) -> Vec<f32> {
    let cols = x.len() / rows;
    let mut y = vec![0.0; x.len()];
    for (r, row) in x.chunks_exact(cols).enumerate() {
        for (c, v) in row.iter().enumerate() {
            y[c * rows + r] = *v;
        }
    }
    y
}

fn sum(mut a: Vec<f32>, b: &[f32]) -> Vec<f32> {
    add(&mut a, 1.0, b);
    a
}

/// `old`: the moments before this one that it also sees.
fn conv(l: &Conv, old: &mut Vec<f32>, x: &[f32]) -> Vec<f32> {
    let [outs, per, times, taps] = [0, 1, 2, 3].map(|i| l.w.sides[i]);
    if l.up {
        // A channel each, twice as long.
        let from = x.len() / outs;
        let to = from * l.stride;
        let mut y = vec![0.0; outs * to];
        for ((y, x), w) in y.chunks_exact_mut(to).zip(x.chunks_exact(from)).zip(l.w.all.chunks_exact(taps)) {
            for (f, v) in x.iter().enumerate() {
                for (k, w) in w.iter().enumerate() {
                    if let Some(y) = (f * l.stride + k).checked_sub(taps / 2).and_then(|i| y.get_mut(i)) {
                        *y += v * w;
                    }
                }
            }
        }
        return y;
    }
    let ins = per * l.groups;
    let from = x.len() / ins;
    if (l.groups, times, taps) == (1, 1, 1) {
        // Only from channel to channel, and there are more of those than
        // frequencies: whole rows of weights at a time.
        let x = turn(x, ins);
        let mut y = vec![0.0; outs * from];
        for ((y, w), bias) in y.chunks_exact_mut(from).zip(l.w.all.chunks_exact(ins)).zip(&l.bias) {
            y.iter_mut().zip(x.chunks_exact(ins)).for_each(|(y, x)| *y = dot(w, x) + bias);
        }
        return y;
    }
    let (pad, to) = (taps / 2, from.div_ceil(l.stride));
    let wide = from + 2 * pad;
    // With a rim of zeros, the newest at the end.
    let one = ins * wide;
    old.resize(times * one, 0.0);
    old.copy_within(one.., 0);
    for (row, x) in old[(times - 1) * one..].chunks_exact_mut(wide).zip(x.chunks_exact(from)) {
        row[pad..pad + from].copy_from_slice(x);
    }
    let mut y = vec![0.0; outs * to];
    let mut w = l.w.all.iter();
    for (o, y) in y.chunks_exact_mut(to).enumerate() {
        y.fill(l.bias.get(o).copied().unwrap_or(0.0));
        let first = o * l.groups / outs * per;
        for i in first..first + per {
            for t in 0..times {
                let x = &old[t * one + i * wide..][..wide];
                for (k, w) in w.by_ref().take(taps).enumerate() {
                    if l.stride == 1 {
                        add(y, *w, &x[k..k + to]);
                    } else {
                        y.iter_mut().zip(x[k..].iter().step_by(l.stride)).for_each(|(y, x)| *y += w * x);
                    }
                }
            }
        }
    }
    y
}

fn line(w: &Tensor, x: &[f32]) -> Vec<f32> {
    let [groups, ins, outs] = [0, 1, 2].map(|i| w.sides[i]);
    let mut y = vec![0.0; groups * outs];
    for ((y, x), w) in y.chunks_exact_mut(outs).zip(x.chunks_exact(ins)).zip(w.all.chunks_exact(ins * outs)) {
        for (x, w) in x.iter().zip(w.chunks_exact(outs)) {
            add(y, *x, w);
        }
    }
    y
}

/// `h` is what it remembers, and what it says.
fn gru(l: &Gru, h: &mut Vec<f32>, x: &[f32]) {
    let n = l.r.sides[2];
    h.resize(n, 0.0);
    // The three gates, one after the other.
    let row = |i: usize| dot(&l.w.all[i * x.len()..][..x.len()], x) + l.b[i];
    let back = |i: usize, h: &[f32]| dot(&l.r.all[i * n..][..n], h) + l.b[3 * n + i];
    let new: Vec<f32> = (0..n)
        .map(|i| {
            let z = sigmoid(row(i) + back(i, h));
            let r = sigmoid(row(n + i) + back(n + i, h));
            let new = (row(2 * n + i) + r * back(2 * n + i, h)).tanh();
            (1.0 - z) * new + z * h[i]
        })
        .collect();
    *h = new;
}

// ---------------------------------------------------------------- one channel

/// What a part of the network keeps from one moment to the next.
#[derive(Clone, Default)]
struct Part {
    convs: Vec<Vec<f32>>,
    grus: Vec<Vec<f32>>,
}

impl Part {
    fn new(g: &Graph) -> Part {
        Part { convs: vec![vec![]; g.convs.len()], grus: vec![vec![]; g.grus.len()] }
    }
    fn conv(&mut self, g: &Graph, i: usize, x: &[f32]) -> Vec<f32> {
        conv(&g.convs[i], &mut self.convs[i], x)
    }
    /// Those one after the other, and what is under zero is zero.
    fn convs(&mut self, g: &Graph, all: std::ops::Range<usize>, x: &[f32]) -> Vec<f32> {
        let first = self.conv(g, all.start, x);
        relu((all.start + 1..all.end).fold(first, |x, i| self.conv(g, i, &x)))
    }
    /// All of its GRUs, after the first of its lines.
    fn remember(&mut self, g: &Graph, x: &[f32], first: usize) -> Vec<f32> {
        g.grus.iter().zip(&mut self.grus).fold(relu(line(&g.lines[first], x)), |x, (l, h)| {
            gru(l, h, &x);
            h.clone()
        })
    }
}

/// What the first part tells the other two.
struct Heard {
    e: [Vec<f32>; 4],
    c0: Vec<f32>,
    emb: Vec<f32>,
}

type Spectrum = Vec<Complex32>;

#[derive(Clone)]
pub struct Ear {
    net: Arc<Net>,
    fft: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Arc<[f32]>,
    bands: Arc<[usize]>,
    enc: Part,
    erb: Part,
    low: Part,
    /// The last hop as it came, and what the one that came out left for the next.
    before: Vec<f32>,
    after: Vec<f32>,
    /// How loud each band and each low frequency has been.
    loud: Vec<f32>,
    size: Vec<f32>,
    /// As they came, the newest last.
    seen: VecDeque<Spectrum>,
    /// Hops of nothing so far.
    still: usize,
}

/// Bands as wide as the ear's (ERB), of two frequencies at least.
fn bands() -> Vec<usize> {
    let erb = |hz: f32| 9.265 * (hz / (24.7 * 9.265)).ln_1p();
    let hz = |erb: f32| 24.7 * 9.265 * ((erb / 9.265).exp() - 1.0);
    let step = erb(24000.0) / BANDS as f32;
    let (mut all, mut last, mut over) = (vec![], 0i32, 0i32);
    for i in 1..=BANDS {
        let to = (hz(i as f32 * step) / 50.0).round() as i32;
        let n = to - last - over;
        over = (2 - n).max(0);
        all.push(n.max(2) as usize);
        last = to;
    }
    let short = FREQS - all[..BANDS - 1].iter().sum::<usize>();
    all[BANDS - 1] = short;
    all
}

impl Ear {
    pub fn new(net: Arc<Net>) -> Ear {
        let mut plan = RealFftPlanner::new();
        let half = std::f64::consts::FRAC_PI_2;
        let window = (0..WINDOW).map(|i| {
            let s = (half * (i as f64 + 0.5) / HOP as f64).sin();
            (half * s * s).sin() as f32
        });
        let slope = |from: f32, to: f32, n: usize| (0..n).map(|i| from + i as f32 * (to - from) / (n - 1) as f32).collect::<Vec<_>>();
        let part = |g| Part::new(g);
        let moments = TAPS.max(net.ahead + 1);
        Ear {
            fft: plan.plan_fft_forward(WINDOW),
            back: plan.plan_fft_inverse(WINDOW),
            window: window.collect(),
            bands: bands().into(),
            enc: part(&net.enc),
            erb: part(&net.erb),
            low: part(&net.low),
            before: vec![0.0; HOP],
            after: vec![0.0; HOP],
            loud: slope(-60.0, -90.0, BANDS),
            size: slope(0.001, 0.0001, LOW),
            seen: vec![vec![Complex32::default(); FREQS]; moments].into(),
            still: 0,
            net,
        }
    }

    /// The hop that came in `Net::late` hops ago, without its noise.
    pub fn hear(&mut self, x: &[f32; HOP]) -> [f32; HOP] {
        let now = self.spectrum(x);
        self.seen.pop_front();
        self.seen.push_back(now);
        let quiet = x.iter().map(|v| v * v).sum::<f32>() < 1e-7 * HOP as f32;
        self.still = if quiet { self.still + 1 } else { 0 };
        let clean = if self.still > STILL { vec![Complex32::default(); FREQS] } else { self.clean() };
        self.sound(clean)
    }

    fn spectrum(&mut self, x: &[f32; HOP]) -> Spectrum {
        let mut all: Vec<f32> = self.before.iter().chain(x).zip(&*self.window).map(|(x, w)| x * w).collect();
        self.before.copy_from_slice(x);
        let mut to = self.fft.make_output_vec();
        // The sizes are its own.
        let _ = self.fft.process(&mut all, &mut to);
        to.iter_mut().for_each(|v| *v /= WINDOW as f32);
        to
    }

    fn sound(&mut self, mut s: Spectrum) -> [f32; HOP] {
        // A real sound has nothing there.
        (s[0].im, s[HOP].im) = (0.0, 0.0);
        let mut x = self.back.make_output_vec();
        let _ = self.back.process(&mut s, &mut x);
        x.iter_mut().zip(&*self.window).for_each(|(x, w)| *x *= w);
        let out = std::array::from_fn(|i| x[i] + self.after[i]);
        self.after.copy_from_slice(&x[HOP..]);
        out
    }

    fn clean(&mut self) -> Spectrum {
        let net = self.net.clone();
        let heard = self.listen(&net);
        // The moment it answers for: as it came, and what is left of it.
        let mut out = self.seen[self.seen.len() - 1 - net.ahead].clone();
        let much = self.voice(&net.erb, &heard);
        let mut f = out.iter_mut();
        for (n, much) in self.bands.iter().zip(much) {
            f.by_ref().take(*n).for_each(|v| *v *= much);
        }
        let how = self.rebuild(&net.low, &heard);
        for (f, (out, how)) in out.iter_mut().zip(how.chunks_exact(TAPS * 2)).enumerate() {
            let last = self.seen.iter().skip(self.seen.len() - TAPS);
            *out = last.zip(how.as_chunks::<2>().0).map(|(s, c)| s[f] * Complex32::new(c[0], c[1])).sum();
        }
        out
    }

    fn listen(&mut self, net: &Net) -> Heard {
        let now = &self.seen[self.seen.len() - 1];
        let mut from = 0;
        let mut erb = vec![0.0; BANDS];
        for ((e, n), loud) in erb.iter_mut().zip(&*self.bands).zip(&mut self.loud) {
            let power = now[from..from + n].iter().map(Complex32::norm_sqr).sum::<f32>() / *n as f32;
            from += n;
            let db = (power + 1e-10).log10() * 10.0;
            *loud = db * (1.0 - SLOW) + *loud * SLOW;
            *e = (db - *loud) / 40.0;
        }
        let mut low = vec![0.0; LOW * 2];
        for (i, (v, size)) in now.iter().zip(&mut self.size).enumerate() {
            *size = (v.norm() * (1.0 - SLOW) + *size * SLOW).max(1e-12);
            let v = v / size.sqrt();
            (low[i], low[LOW + i]) = (v.re, v.im);
        }
        let (g, enc) = (&net.enc, &mut self.enc);
        let e0 = enc.convs(g, 0..1, &erb);
        let e1 = enc.convs(g, 1..3, &e0);
        let e2 = enc.convs(g, 3..5, &e1);
        let e3 = enc.convs(g, 5..7, &e2);
        let c0 = enc.convs(g, 7..9, &low);
        let c1 = enc.convs(g, 9..11, &c0);
        let both = sum(relu(line(&g.lines[0], &turn(&c1, WIDE))), &turn(&e3, WIDE));
        let emb = relu(line(&g.lines[2], &enc.remember(g, &both, 1)));
        Heard { e: [e0, e1, e2, e3], c0, emb }
    }

    /// How much of each band is a voice.
    fn voice(&mut self, g: &Graph, h: &Heard) -> Vec<f32> {
        let erb = &mut self.erb;
        let x = relu(line(&g.lines[1], &erb.remember(g, &h.emb, 0)));
        let mut x = turn(&x, EMB / WIDE);
        for (i, e) in [(0, 3), (3, 2), (6, 1)] {
            x = sum(erb.convs(g, i..i + 1, &h.e[e]), &x);
            x = erb.convs(g, i + 1..i + 3, &x);
        }
        x = sum(erb.convs(g, 9..10, &h.e[0]), &x);
        erb.conv(g, 10, &x).into_iter().map(sigmoid).collect()
    }

    /// `[frequency][moment]`, the two halves of each number together.
    fn rebuild(&mut self, g: &Graph, h: &Heard) -> Vec<f32> {
        let low = &mut self.low;
        let x = sum(low.remember(g, &h.emb, 0), &line(&g.lines[1], &h.emb));
        let mut how = line(&g.lines[2], &x);
        how.iter_mut().for_each(|v| *v = v.tanh());
        let near = low.convs(g, 0..2, &h.c0);
        sum(how, &turn(&near, TAPS * 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nobody(ahead: usize) -> Ear {
        Ear::new(Arc::new(Net { enc: Graph::default(), erb: Graph::default(), low: Graph::default(), ahead }))
    }

    /// To frequencies and back is the same sound, a hop later.
    #[test]
    fn a_sound_comes_back_from_its_frequencies() {
        let x: Vec<f32> = (0..HOP * 6).map(|i| (i as f32 * 0.07).sin() * 0.4 + (i as f32 * 0.9).cos() * 0.1).collect();
        let mut ear = nobody(0);
        let y: Vec<f32> = x.as_chunks::<HOP>().0.iter().flat_map(|x| { let s = ear.spectrum(x); ear.sound(s) }).collect();
        assert!(x.iter().zip(&y[HOP..]).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn the_bands_are_the_ones_it_was_taught_with() {
        let b = bands();
        assert_eq!((b.len(), b.iter().sum::<usize>()), (BANDS, FREQS));
        assert_eq!((b[..4].to_vec(), b[28..].to_vec()), (vec![2, 2, 2, 2], vec![42, 50, 56, 67]));
    }

    /// After a second of nothing it does not even think, and it wakes up in time.
    #[test]
    fn nothing_costs_nothing() {
        let mut ear = nobody(2);
        ear.still = STILL;
        assert_eq!(ear.hear(&[0.0; HOP]), [0.0; HOP]);
        assert_eq!((ear.still, ear.seen.len(), ear.net.late()), (STILL + 1, TAPS, 3));
    }

    /// Against sums made by hand.
    #[test]
    fn the_layers() {
        let layer = |sides: [usize; 4], w: &[f32], bias: &[f32], groups, stride, up| Conv { w: Tensor { sides: sides.into(), all: w.into() }, bias: bias.into(), groups, stride, up };
        // Two moments and three frequencies, every other one.
        let c = layer([1, 1, 2, 3], &[0.0, 1.0, 0.0, 1.0, 2.0, 3.0], &[0.5], 1, 2, false);
        let mut old = vec![];
        assert_eq!(conv(&c, &mut old, &[1.0, 2.0, 3.0, 4.0]), [8.5, 20.5]);
        assert_eq!(conv(&c, &mut old, &[0.0; 4]), [1.5, 3.5], "it remembers the one before");
        // From channel to channel.
        let c = layer([2, 2, 1, 1], &[1.0, 10.0, 0.0, 1.0], &[0.0, 1.0], 1, 1, false);
        assert_eq!(conv(&c, &mut vec![], &[1.0, 2.0, 3.0, 4.0]), [31.0, 42.0, 4.0, 5.0]);
        // Each channel on its own, twice as long.
        let c = layer([1, 1, 1, 3], &[1.0, 2.0, 3.0], &[], 1, 2, true);
        assert_eq!(conv(&c, &mut vec![], &[1.0, 10.0]), [2.0, 13.0, 20.0, 30.0]);
        assert_eq!(line(&Tensor { sides: vec![2, 1, 2], all: vec![1.0, 2.0, 3.0, 4.0] }, &[1.0, 10.0]), [1.0, 2.0, 30.0, 40.0]);
        // With no weights at all it goes half way to what the bias says.
        let g = Gru { w: Tensor { sides: vec![1, 3, 1], all: vec![0.0; 3] }, r: Tensor { sides: vec![1, 3, 1], all: vec![0.0; 3] }, b: vec![0.0, 0.0, 9.0, 0.0, 0.0, 0.0] };
        let mut h = vec![];
        gru(&g, &mut h, &[1.0]);
        gru(&g, &mut h, &[1.0]);
        assert!((h[0] - 0.75).abs() < 1e-4, "{h:?}");
    }
}
