//! The network, run on one thread: the few kinds of layers that the model of
//! `mod.rs` has. Pictures are rows of pixels, each with its channels
//! together.

use super::file::{self, Layer, Tensor};

/// Pixels and channels worked on at a time.
const PIXELS: usize = 6;
const LANES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum One {
    Relu,
    Swish,
    Logistic,
}

/// Where a tensor is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// It comes with the model.
    Fixed(usize),
    /// In one of the pieces of memory, that others use before and after.
    Slot(usize),
}

/// Height, width, channels.
type Size = [usize; 3];

/// How a filter goes over a picture.
#[derive(Clone, Copy, Debug)]
struct Walk {
    size: [usize; 2],
    step: [usize; 2],
    /// Above and on the left, of what is not there.
    pad: [usize; 2],
}

enum Do {
    /// `weights`: `LANES` filters together, all of one group after another.
    Conv { walk: Walk, weights: Vec<f32>, bias: Vec<f32>, most: Option<f32> },
    Each { walk: Walk, weights: Vec<f32>, bias: Vec<f32>, most: Option<f32> },
    /// The other way: each pixel becomes several.
    Spread { walk: Walk, weights: Vec<f32>, bias: Vec<f32> },
    One(One),
    Two { times: bool, with: At, steps: [[usize; 4]; 2] },
    /// The mean of an axis or two.
    Mean { axes: [bool; 4], by: f32 },
    Bilinear,
}

struct Step {
    what: Do,
    x: At,
    from: [usize; 4],
    /// A slot.
    to: usize,
    shape: [usize; 4],
}

pub struct Net {
    fixed: Vec<Vec<f32>>,
    steps: Vec<Step>,
    slots: Vec<usize>,
    input: usize,
    output: usize,
    /// Of the picture it wants.
    pub w: usize,
    pub h: usize,
}

/// What a thread needs to run it.
#[derive(Default)]
pub struct Room {
    slots: Vec<Vec<f32>>,
    patch: Vec<f32>,
}

fn four(shape: &[usize]) -> Option<[usize; 4]> {
    let mut s = [1; 4];
    s.get_mut(4usize.checked_sub(shape.len())?..)?.copy_from_slice(shape);
    Some(s)
}

fn count(s: &[usize; 4]) -> usize {
    s.iter().product()
}

/// As much on each side as it takes for the picture to end the size it says.
fn walk(size: [usize; 2], step: [i32; 2], same: bool, from: Size, to: Size) -> Option<Walk> {
    let step = step.map(|s| s.max(0) as usize);
    let mut pad = [0; 2];
    for i in 0..2 {
        if step[i] == 0 || size[i] == 0 || to[i] == 0 {
            return None;
        }
        let reach = (to[i] - 1) * step[i] + size[i];
        let all = reach.saturating_sub(from[i]);
        let right = if same { from[i].div_ceil(step[i]) } else { (from[i] + 1).saturating_sub(size[i]).div_ceil(step[i]) };
        if right != to[i] || all > 0 && !same {
            return None;
        }
        pad[i] = all / 2;
    }
    Some(Walk { size, step, pad })
}

/// Filter after filter to `LANES` of them side by side.
fn pack(weights: &[f32], filters: usize) -> Vec<f32> {
    let deep = weights.len() / filters.max(1);
    let mut out = vec![0.0; filters.div_ceil(LANES) * LANES * deep];
    for (i, f) in weights.chunks_exact(deep.max(1)).enumerate() {
        let group = &mut out[i / LANES * LANES * deep..];
        for (k, w) in f.iter().enumerate() {
            group[k * LANES + i % LANES] = *w;
        }
    }
    out
}

fn padded(mut bias: Vec<f32>, n: usize) -> Vec<f32> {
    bias.resize(n.next_multiple_of(LANES), 0.0);
    bias
}

/// The limits a layer puts to what comes out of it: from 0 to this.
fn limit(kind: u8) -> Option<Option<f32>> {
    match kind {
        0 => Some(None),
        1 => Some(Some(f32::INFINITY)),
        3 => Some(Some(6.0)),
        _ => None,
    }
}

impl Net {
    pub fn read(bytes: &[u8]) -> Result<Net, String> {
        let file = file::read(bytes).ok_or("not a network")?;
        Net::new(file).ok_or_else(|| "a network of another kind".into())
    }

    fn new(mut f: file::File) -> Option<Net> {
        let shapes: Vec<[usize; 4]> = f.tensors.iter().map(|t| four(&t.shape)).collect::<Option<_>>()?;
        // Who is the last one to need each.
        let mut last = vec![0; f.tensors.len()];
        for (i, l) in f.layers.iter().enumerate() {
            l.from.iter().filter(|t| **t >= 0).for_each(|t| last[*t as usize] = i);
        }
        last[f.output] = usize::MAX;
        let mut net = Net { fixed: vec![], steps: vec![], slots: vec![], input: 0, output: 0, w: shapes[f.input][2], h: shapes[f.input][1] };
        if shapes[f.input] != [1, net.h, net.w, 3] || shapes[f.output] != [1, net.h, net.w, 1] || net.w * net.h == 0 {
            return None;
        }
        let mut at: Vec<Option<At>> = vec![None; f.tensors.len()];
        let mut free: Vec<usize> = vec![];
        let slot = |net: &mut Net, free: &mut Vec<usize>, n: usize| {
            // The one that fits best, or the one that grows the least.
            let best = (0..free.len()).min_by_key(|i| (net.slots[free[*i]] < n, net.slots[free[*i]].abs_diff(n)));
            let s = best.map_or_else(
                || {
                    net.slots.push(0);
                    net.slots.len() - 1
                },
                |i| free.swap_remove(i),
            );
            net.slots[s] = net.slots[s].max(n);
            s
        };
        net.input = slot(&mut net, &mut free, count(&shapes[f.input]));
        at[f.input] = Some(At::Slot(net.input));
        for (i, l) in f.layers.iter().enumerate() {
            let (x, with) = args(l)?;
            let (from, shape) = (shapes[x], shapes[l.to]);
            let what = layer(l, &f.tensors, from, shape)?;
            let mut find = |t: usize, net: &mut Net, tensors: &mut Vec<Tensor>| -> Option<At> {
                if at[t].is_none() {
                    net.fixed.push(tensors[t].fixed.take()?);
                    at[t] = Some(At::Fixed(net.fixed.len() - 1));
                }
                at[t]
            };
            let here = find(x, &mut net, &mut f.tensors)?;
            let what = match (what, with) {
                (Do::Two { times, steps, .. }, Some(w)) => Do::Two { times, steps, with: find(w, &mut net, &mut f.tensors)? },
                (what, _) => what,
            };
            // One number after another can be done where they are.
            let alone = matches!(what, Do::One(_)) && last[x] == i;
            let to = match here {
                At::Slot(s) if alone => s,
                _ => slot(&mut net, &mut free, count(&shape)),
            };
            for t in [Some(x), with].into_iter().flatten() {
                if let (true, Some(At::Slot(s))) = (last[t] == i, at[t]) {
                    if s != to && !free.contains(&s) {
                        free.push(s);
                    }
                }
            }
            if at[l.to].is_some() {
                return None;
            }
            at[l.to] = Some(At::Slot(to));
            net.steps.push(Step { what, x: here, from, to, shape });
        }
        let Some(At::Slot(out)) = at[f.output] else { return None };
        net.output = out;
        Some(net)
    }

    /// `fill` puts the picture where it goes: `w * h` pixels of red, green
    /// and blue, 0..1. What comes out is how much of a person each one is.
    pub fn run<'a>(&self, room: &'a mut Room, fill: impl FnOnce(&mut [f32])) -> &'a [f32] {
        if room.slots.len() != self.slots.len() {
            room.slots = self.slots.iter().map(|n| vec![0.0; *n]).collect();
        }
        fill(&mut room.slots[self.input][..self.w * self.h * 3]);
        for s in &self.steps {
            let mut out = std::mem::take(&mut room.slots[s.to]);
            let get = |at: At| -> &[f32] {
                match at {
                    At::Fixed(i) => &self.fixed[i],
                    At::Slot(i) => &room.slots[i],
                }
            };
            let to = &mut out[..count(&s.shape)];
            if s.x != At::Slot(s.to) {
                let x = &get(s.x)[..count(&s.from)];
                s.run(x, to, &get, &mut room.patch);
            } else if let Do::One(one) = s.what {
                each(one, to);
            }
            room.slots[s.to] = out;
        }
        &room.slots[self.output][..self.w * self.h]
    }
}

/// What a layer works on, and the other one if there are two.
fn args(l: &Layer) -> Option<(usize, Option<usize>)> {
    let of = |i: usize| l.from.get(i).and_then(|t| usize::try_from(*t).ok());
    Some(match l.what {
        ADD | MUL => (of(0)?, Some(of(1)?)),
        _ => (of(0)?, None),
    })
}

const ADD: u32 = 0;
const CONV: u32 = 3;
const DEPTHWISE: u32 = 4;
const LOGISTIC: u32 = 14;
const MUL: u32 = 18;
const RELU: u32 = 19;
const BILINEAR: u32 = 23;
const OWN: u32 = 32;
const MEAN: u32 = 40;
const HARD_SWISH: u32 = 117;

/// None: one we do not know, or that does not add up.
fn layer(l: &Layer, all: &[Tensor], from: [usize; 4], to: [usize; 4]) -> Option<Do> {
    let given = |i: usize| l.from.get(i).and_then(|t| all.get(usize::try_from(*t).ok()?));
    let weights = |i: usize| given(i).and_then(|t| Some((four(&t.shape)?, t.fixed.clone()?)));
    let bias = |i: usize, n: usize| match given(i) {
        Some(t) => t.fixed.clone().filter(|b| b.len() == n),
        None => Some(vec![0.0; n]),
    };
    let ([n, h, w, c], [tn, th, tw, tc]) = (from, to);
    let (small, big): (Size, Size) = ([h, w, c], [th, tw, tc]);
    let one = n == 1 && tn == 1;
    let same = |k: usize| l.byte(k) == 0;
    Some(match l.what {
        CONV if one => {
            let ([f, kh, kw, kc], k) = weights(1)?;
            if (f, kc) != (tc, c) || l.int(4, 1) != 1 || l.int(5, 1) != 1 {
                return None;
            }
            let walk = walk([kh, kw], [l.int(2, 1), l.int(1, 1)], same(0), small, big)?;
            Do::Conv { walk, weights: pack(&k, f), bias: padded(bias(2, f)?, f), most: limit(l.byte(3))? }
        }
        DEPTHWISE if one => {
            let ([f, kh, kw, kc], k) = weights(1)?;
            if f != 1 || kc != c || tc != c || l.int(5, 1) != 1 || l.int(6, 1) != 1 {
                return None;
            }
            let walk = walk([kh, kw], [l.int(2, 1), l.int(1, 1)], same(0), small, big)?;
            Do::Each { walk, weights: k, bias: bias(2, c)?, most: limit(l.byte(4))? }
        }
        OWN if one && l.own == "Convolution2DTransposeBias" => {
            let step = [*l.more.get(2)?, *l.more.get(1)?];
            let ([f, kh, kw, kc], k) = weights(1)?;
            // Side by side, one for each pixel: all there is in ours.
            if (f, kc) != (tc, c) || step != [kh as i32, kw as i32] || [th, tw] != [small[0] * kh, small[1] * kw] {
                return None;
            }
            Do::Spread { walk: Walk { size: [kh, kw], step: [kh, kw], pad: [0; 2] }, weights: k, bias: bias(2, f)? }
        }
        LOGISTIC | RELU | HARD_SWISH if from == to => Do::One(match l.what {
            LOGISTIC => One::Logistic,
            RELU => One::Relu,
            _ => One::Swish,
        }),
        ADD | MUL if l.byte(0) == 0 => {
            let with = four(&given(1)?.shape)?;
            let steps = [spread(from, to)?, spread(with, to)?];
            Do::Two { times: l.what == MUL, with: At::Fixed(0), steps }
        }
        MEAN => {
            let wide = given(0)?.shape.len() as i32;
            let mut axes = [false; 4];
            let mut n = 1;
            for a in &given(1)?.ints {
                let a = usize::try_from(if *a < 0 { a + 4 } else { a + 4 - wide }).ok().filter(|a| *a < 4)?;
                axes[a] = true;
                n *= from[a];
            }
            if (0..4).any(|i| to[i] != if axes[i] { 1 } else { from[i] }) {
                return None;
            }
            Do::Mean { axes, by: 1.0 / n as f32 }
        }
        BILINEAR if one && c == tc && l.byte(2) == 0 && l.byte(3) == 1 => Do::Bilinear,
        _ => return None,
    })
}

/// How far to go in one of `from` for a step in each axis of `to`: 0 where
/// it says the same all along.
fn spread(from: [usize; 4], to: [usize; 4]) -> Option<[usize; 4]> {
    let mut steps = [0; 4];
    let mut size = 1;
    for i in (0..4).rev() {
        if from[i] != 1 {
            if from[i] != to[i] {
                return None;
            }
            steps[i] = size;
        }
        size *= from[i];
    }
    Some(steps)
}

impl Step {
    fn run<'a>(&self, x: &[f32], out: &mut [f32], get: &dyn Fn(At) -> &'a [f32], patch: &mut Vec<f32>) {
        let ([_, h, w, c], [_, th, tw, tc]) = (self.from, self.shape);
        let (small, big): (Size, Size) = ([h, w, c], [th, tw, tc]);
        match &self.what {
            Do::Conv { walk, weights, bias, most } => {
                conv(x, small, out, big, walk, weights, bias, patch);
                clamp(out, *most);
            }
            Do::Each { walk, weights, bias, most } => {
                depthwise(x, small, out, big, walk, weights, bias);
                clamp(out, *most);
            }
            Do::Spread { walk, weights, bias } => spread_out(x, small, out, big, walk, weights, bias),
            Do::One(one) => {
                out.copy_from_slice(x);
                each(*one, out);
            }
            Do::Two { times, with, steps } => two(*times, x, get(*with), steps, out, self.shape),
            Do::Mean { axes, by } => {
                out.fill(0.0);
                let steps = spread(self.shape, self.from).unwrap_or_default();
                let n = self.from[3];
                along(self.from, |i, [a, b, d]| {
                    let to = a * steps[0] + b * steps[1] + d * steps[2];
                    let row = &x[i * n..][..n];
                    if axes[3] {
                        out[to] += row.iter().sum::<f32>();
                    } else {
                        out[to..][..n].iter_mut().zip(row).for_each(|(o, v)| *o += v);
                    }
                });
                out.iter_mut().for_each(|o| *o *= by);
            }
            Do::Bilinear => bilinear(x, small, out, big),
        }
    }
}

/// Every place of the first three axes, in order.
fn along([a, b, c, _]: [usize; 4], mut f: impl FnMut(usize, [usize; 3])) {
    for i in 0..a * b * c {
        f(i, [i / (b * c), i / c % b, i % c]);
    }
}

fn clamp(x: &mut [f32], most: Option<f32>) {
    match most {
        Some(f32::INFINITY) => x.iter_mut().for_each(|v| *v = v.max(0.0)),
        Some(m) => x.iter_mut().for_each(|v| *v = v.clamp(0.0, m)),
        None => {}
    }
}

fn each(one: One, x: &mut [f32]) {
    match one {
        One::Relu => clamp(x, Some(f32::INFINITY)),
        One::Swish => x.iter_mut().for_each(|v| *v *= (*v + 3.0).clamp(0.0, 6.0) / 6.0),
        One::Logistic => x.iter_mut().for_each(|v| *v = 1.0 / (1.0 + (-*v).exp())),
    }
}

fn two(times: bool, a: &[f32], b: &[f32], steps: &[[usize; 4]; 2], out: &mut [f32], shape: [usize; 4]) {
    let n = shape[3];
    let go = |s: &[usize; 4], [i, j, k]: [usize; 3]| i * s[0] + j * s[1] + k * s[2];
    along(shape, |i, at| {
        let (a, b) = (&a[go(&steps[0], at)..], &b[go(&steps[1], at)..]);
        let out = &mut out[i * n..][..n];
        let f = |a: f32, b: f32| if times { a * b } else { a + b };
        match (steps[0][3], steps[1][3]) {
            (0, 0) => out.fill(f(a[0], b[0])),
            (0, _) => out.iter_mut().zip(b).for_each(|(o, b)| *o = f(a[0], *b)),
            (_, 0) => out.iter_mut().zip(a).for_each(|(o, a)| *o = f(*a, b[0])),
            _ => out.iter_mut().zip(a.iter().zip(b)).for_each(|(o, (a, b))| *o = f(*a, *b)),
        }
    });
}

/// The two pixels each one is between, and how near the second.
fn between(from: usize, to: usize) -> Vec<(usize, usize, f32)> {
    (0..to)
        .map(|i| {
            let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.0);
            let a = (at as usize).min(from - 1);
            (a, (a + 1).min(from - 1), at - a as f32)
        })
        .collect()
}

fn bilinear(x: &[f32], [h, w, c]: Size, out: &mut [f32], [th, tw, _]: Size) {
    let (rows, cols) = (between(h, th), between(w, tw));
    let px = |y: usize, i: usize| &x[(y * w + i) * c..][..c];
    for (row, (y0, y1, fy)) in out.chunks_exact_mut(tw * c).zip(rows) {
        for (o, (x0, x1, fx)) in row.chunks_exact_mut(c).zip(&cols) {
            let k = [(1.0 - fy) * (1.0 - fx), (1.0 - fy) * fx, fy * (1.0 - fx), fy * fx];
            let (p, q, r, s) = (px(y0, *x0), px(y0, *x1), px(y1, *x0), px(y1, *x1));
            for i in 0..c {
                o[i] = p[i] * k[0] + q[i] * k[1] + r[i] * k[2] + s[i] * k[3];
            }
        }
    }
}

fn spread_out(x: &[f32], [_, w, c]: Size, out: &mut [f32], [_, tw, tc]: Size, k: &Walk, weights: &[f32], bias: &[f32]) {
    let [kh, kw] = k.size;
    for (i, px) in x.chunks_exact(c).enumerate() {
        for (f, own) in weights.chunks_exact(kh * kw * c).enumerate() {
            for (j, ws) in own.chunks_exact(c).enumerate() {
                let (y, x) = (i / w * kh + j / kw, i % w * kw + j % kw);
                out[(y * tw + x) * tc + f] = bias[f] + dot(px, ws);
            }
        }
    }
}

/// In groups, so that it can be done several at a time.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0.0; 8];
    for (a, b) in a.chunks(8).zip(b.chunks(8)) {
        sum.iter_mut().zip(a.iter().zip(b)).for_each(|(s, (a, b))| *s += a * b);
    }
    sum.iter().sum()
}

#[allow(clippy::too_many_arguments)]
fn conv(x: &[f32], [h, w, c]: Size, out: &mut [f32], [th, tw, tc]: Size, k: &Walk, weights: &[f32], bias: &[f32], patch: &mut Vec<f32>) {
    let [kh, kw] = k.size;
    let deep = kh * kw * c;
    // Each pixel alone: there is nothing to gather.
    let plain = [kh, kw] == [1, 1];
    patch.resize(patch.len().max(deep * PIXELS), 0.0);
    let mut got = [[0.0; LANES]; PIXELS];
    for y in 0..th {
        for x0 in (0..tw).step_by(PIXELS) {
            let n = PIXELS.min(tw - x0);
            let (from, apart) = if plain {
                (&x[(y * k.step[0] * w + x0 * k.step[1]) * c..], k.step[1] * c)
            } else {
                for i in 0..n {
                    let mine = &mut patch[i * deep..][..deep];
                    for (j, row) in mine.chunks_exact_mut(kw * c).enumerate() {
                        let sy = (y * k.step[0] + j).wrapping_sub(k.pad[0]);
                        for (l, px) in row.chunks_exact_mut(c).enumerate() {
                            let sx = ((x0 + i) * k.step[1] + l).wrapping_sub(k.pad[1]);
                            if sy < h && sx < w {
                                px.copy_from_slice(&x[(sy * w + sx) * c..][..c]);
                            } else {
                                px.fill(0.0);
                            }
                        }
                    }
                }
                (&patch[..], deep)
            };
            for (g, (ws, b)) in weights.chunks_exact(deep * LANES).zip(bias.as_chunks::<LANES>().0).enumerate() {
                kernel(n, from, apart, ws, b, &mut got);
                let some = LANES.min(tc - g * LANES);
                for (i, got) in got[..n].iter().enumerate() {
                    out[(y * tw + x0 + i) * tc + g * LANES..][..some].copy_from_slice(&got[..some]);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn fast() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
}

/// `n` pixels, `apart` from each other in `x`, through `LANES` filters.
fn kernel(n: usize, x: &[f32], apart: usize, ws: &[f32], bias: &[f32; LANES], out: &mut [[f32; LANES]; PIXELS]) {
    let deep = ws.len() / LANES;
    assert!((1..=PIXELS).contains(&n) && x.len() >= (n - 1) * apart + deep);
    #[cfg(target_arch = "x86_64")]
    if fast() {
        // SAFETY: AVX2 and FMA are there; the assert keeps the reads inside.
        return unsafe {
            match n {
                1 => avx::kernel::<1>(x, apart, ws, bias, out),
                2 => avx::kernel::<2>(x, apart, ws, bias, out),
                3 => avx::kernel::<3>(x, apart, ws, bias, out),
                4 => avx::kernel::<4>(x, apart, ws, bias, out),
                5 => avx::kernel::<5>(x, apart, ws, bias, out),
                _ => avx::kernel::<6>(x, apart, ws, bias, out),
            }
        };
    }
    slow(n, x, apart, ws, bias, out);
}

fn slow(n: usize, x: &[f32], apart: usize, ws: &[f32], bias: &[f32; LANES], out: &mut [[f32; LANES]; PIXELS]) {
    for (i, out) in out[..n].iter_mut().enumerate() {
        *out = *bias;
        for (v, w) in x[i * apart..].iter().zip(ws.as_chunks::<LANES>().0) {
            out.iter_mut().zip(w).for_each(|(o, w)| *o += v * w);
        }
    }
}

/// Every channel by itself.
fn depthwise(x: &[f32], [h, w, c]: Size, out: &mut [f32], [th, tw, _]: Size, k: &Walk, weights: &[f32], bias: &[f32]) {
    let mut taps: Vec<(usize, usize)> = Vec::with_capacity(k.size[0] * k.size[1]);
    for y in 0..th {
        for i in 0..tw {
            taps.clear();
            for j in 0..k.size[0] {
                let sy = (y * k.step[0] + j).wrapping_sub(k.pad[0]);
                for l in 0..k.size[1] {
                    let sx = (i * k.step[1] + l).wrapping_sub(k.pad[1]);
                    if sy < h && sx < w {
                        taps.push(((sy * w + sx) * c, (j * k.size[1] + l) * c));
                    }
                }
            }
            let to = &mut out[(y * tw + i) * c..][..c];
            let mut from = 0;
            #[cfg(target_arch = "x86_64")]
            if fast() {
                assert!(bias.len() >= c && taps.iter().all(|t| t.0 + c <= x.len() && t.1 + c <= weights.len()));
                // SAFETY: AVX2 and FMA are there; the assert keeps the reads
                // inside.
                from = unsafe { avx::depthwise(x, weights, &taps, bias, to) };
            }
            for (n, o) in to.iter_mut().enumerate().skip(from) {
                *o = bias[n] + taps.iter().map(|t| x[t.0 + n] * weights[t.1 + n]).sum::<f32>();
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod avx {
    use super::{LANES, PIXELS};
    use std::arch::x86_64::*;

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn kernel<const N: usize>(x: &[f32], apart: usize, ws: &[f32], bias: &[f32; LANES], out: &mut [[f32; LANES]; PIXELS]) {
        let deep = ws.len() / LANES;
        let (x, w) = (x.as_ptr(), ws.as_ptr());
        let mut a = [_mm256_loadu_ps(bias.as_ptr()); N];
        let mut b = [_mm256_loadu_ps(bias.as_ptr().add(8)); N];
        for d in 0..deep {
            let (wa, wb) = (_mm256_loadu_ps(w.add(d * LANES)), _mm256_loadu_ps(w.add(d * LANES + 8)));
            let mut i = 0;
            while i < N {
                let v = _mm256_broadcast_ss(&*x.add(i * apart + d));
                a[i] = _mm256_fmadd_ps(v, wa, a[i]);
                b[i] = _mm256_fmadd_ps(v, wb, b[i]);
                i += 1;
            }
        }
        for i in 0..N {
            _mm256_storeu_ps(out[i].as_mut_ptr(), a[i]);
            _mm256_storeu_ps(out[i].as_mut_ptr().add(8), b[i]);
        }
    }

    /// Whole groups of 8 channels; how many that was.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn depthwise(x: &[f32], ws: &[f32], taps: &[(usize, usize)], bias: &[f32], out: &mut [f32]) -> usize {
        let (x, w) = (x.as_ptr(), ws.as_ptr());
        let mut n = 0;
        while n + 16 <= out.len() {
            let (mut a, mut b) = (_mm256_loadu_ps(bias.as_ptr().add(n)), _mm256_loadu_ps(bias.as_ptr().add(n + 8)));
            for (i, k) in taps {
                a = _mm256_fmadd_ps(_mm256_loadu_ps(x.add(i + n)), _mm256_loadu_ps(w.add(k + n)), a);
                b = _mm256_fmadd_ps(_mm256_loadu_ps(x.add(i + n + 8)), _mm256_loadu_ps(w.add(k + n + 8)), b);
            }
            _mm256_storeu_ps(out.as_mut_ptr().add(n), a);
            _mm256_storeu_ps(out.as_mut_ptr().add(n + 8), b);
            n += 16;
        }
        while n + 8 <= out.len() {
            let mut a = _mm256_loadu_ps(bias.as_ptr().add(n));
            for (i, k) in taps {
                a = _mm256_fmadd_ps(_mm256_loadu_ps(x.add(i + n)), _mm256_loadu_ps(w.add(k + n)), a);
            }
            _mm256_storeu_ps(out.as_mut_ptr().add(n), a);
            n += 8;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that are always the same and look like none in particular.
    fn some(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % 2001) as f32 / 1000.0 - 1.0
        };
        (0..n).map(|_| next()).collect()
    }

    fn near(a: &[f32], b: &[f32]) {
        assert_eq!(a.len(), b.len());
        let far = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 1e-4, "{far}");
    }

    /// `x` at a place that may not be in it.
    fn px(x: &[f32], [h, w, c]: Size, y: isize, i: isize, k: usize) -> f32 {
        let there = (0..h as isize).contains(&y) && (0..w as isize).contains(&i);
        if there { x[(y as usize * w + i as usize) * c + k] } else { 0.0 }
    }

    /// The fast ways say what the books say.
    #[test]
    fn filters_by_the_book() {
        // Pixels and channels that do not fill the last group of either.
        let all: [(Size, usize, [usize; 2], [usize; 2]); 4] = [([7, 9, 5], 19, [3, 3], [2, 2]), ([5, 7, 3], 16, [1, 1], [1, 1]), ([6, 8, 4], 7, [1, 1], [2, 2]), ([4, 13, 2], 33, [5, 3], [1, 1])];
        for (small, tc, size, step) in all {
            let [h, w, c] = small;
            let big = [h.div_ceil(step[0]), w.div_ceil(step[1]), tc];
            let k = walk(size, step.map(|s| s as i32), true, small, big).unwrap();
            let at = |y: usize, i: usize, j: usize, l: usize| ((y * step[0] + j) as isize - k.pad[0] as isize, (i * step[1] + l) as isize - k.pad[1] as isize);
            let [kh, kw] = size;
            let x = some(h * w * c, 1);

            let (weights, bias) = (some(tc * kh * kw * c, 2), some(tc, 3));
            let mut out = vec![9.0; big.iter().product()];
            conv(&x, small, &mut out, big, &k, &pack(&weights, tc), &padded(bias.clone(), tc), &mut vec![]);
            let mut want = vec![];
            along([big[0], big[1], tc, 1], |_, [y, i, f]| {
                let mut sum = bias[f];
                along([kh, kw, c, 1], |n, [j, l, d]| {
                    let (sy, sx) = at(y, i, j, l);
                    sum += px(&x, small, sy, sx, d) * weights[f * kh * kw * c + n];
                });
                want.push(sum);
            });
            near(&out, &want);

            // Each channel by itself: 19 of them are 16 and some.
            let (c, small, big) = (tc, [h, w, tc], big);
            let x = some(h * w * c, 4);
            let (weights, bias) = (some(kh * kw * c, 5), some(c, 6));
            let mut out = vec![9.0; big.iter().product()];
            depthwise(&x, small, &mut out, big, &k, &weights, &bias);
            let mut want = vec![];
            along([big[0], big[1], c, 1], |_, [y, i, d]| {
                let mut sum = bias[d];
                along([kh, kw, 1, 1], |n, [j, l, _]| {
                    let (sy, sx) = at(y, i, j, l);
                    sum += px(&x, small, sy, sx, d) * weights[n * c + d];
                });
                want.push(sum);
            });
            near(&out, &want);
        }
    }

    /// With and without the instructions of this computer.
    #[test]
    fn as_slow_as_it_gets() {
        let (x, ws, bias) = (some(6 * 11, 7), some(11 * LANES, 8), some(LANES, 9));
        let bias: &[f32; LANES] = bias.as_slice().try_into().unwrap();
        for n in 1..=PIXELS {
            let (mut a, mut b) = ([[0.0; LANES]; PIXELS], [[0.0; LANES]; PIXELS]);
            kernel(n, &x, 11, &ws, bias, &mut a);
            slow(n, &x, 11, &ws, bias, &mut b);
            near(a.as_flattened(), b.as_flattened());
        }
    }

    #[test]
    fn the_small_ones() {
        let mut x = [-4.0, -1.0, 0.0, 1.0, 5.0];
        each(One::Swish, &mut x);
        near(&x, &[0.0, -1.0 / 3.0, 0.0, 2.0 / 3.0, 5.0]);
        // In between the pixels, and nothing new at the edges.
        let mut out = [0.0; 4];
        bilinear(&[0.0, 1.0], [1, 2, 1], &mut out, [1, 4, 1]);
        near(&out, &[0.0, 0.25, 0.75, 1.0]);
        // One pixel into four, by two filters of two channels.
        let k = Walk { size: [2, 2], step: [2, 2], pad: [0; 2] };
        let (ws, mut out) = (some(16, 10), [0.0; 8]);
        spread_out(&[1.0, 2.0], [1, 1, 2], &mut out, [2, 2, 2], &k, &ws, &[0.5, 0.0]);
        near(&out[2..4], &[0.5 + ws[2] + 2.0 * ws[3], ws[10] + 2.0 * ws[11]]);
        // A number for each channel along a picture, and the same for all.
        assert_eq!(spread([1, 1, 1, 8], [1, 4, 5, 8]), Some([0, 0, 0, 1]));
        assert_eq!(spread([1, 1, 1, 1], [1, 4, 5, 8]), Some([0; 4]));
        assert_eq!(spread([1, 4, 5, 8], [1, 4, 5, 8]), Some([0, 40, 8, 1]));
        assert_eq!(spread([1, 3, 1, 1], [1, 4, 5, 8]), None);
        // A filter that does not fit how it is said to.
        assert!(walk([3, 3], [2, 2], true, [8, 8, 1], [5, 4, 1]).is_none() && walk([3, 3], [0, 1], true, [8, 8, 1], [8, 8, 1]).is_none());
    }
}
