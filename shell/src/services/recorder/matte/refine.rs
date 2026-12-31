//! From what the network says of each picture, small and by itself, to a
//! matte that holds still: what did not move between a few pictures is worth
//! the same in all of them, and its edge goes where the picture has one.

use super::net::{Net, Room};

/// Pictures looked at on each side.
pub const REACH: usize = 5;
/// How much each one still counts, by how far it is.
const FAR: f32 = 2.6;
/// A change of light that is no longer noise, 0..1.
const MOVED: f32 = 0.022;
/// Below and above: nobody, somebody.
const CURVE: (f32, f32) = (0.22, 0.80);

/// How far the light can take the matte from what the network said.
const TRUST: f32 = 0.3;

/// A picture as planes, 4:2:0.
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub w: usize,
    pub h: usize,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub full: bool,
    pub sd: bool,
}

/// What the network said of a picture, and the picture as small as it saw it.
pub struct Said {
    mask: Vec<f32>,
    luma: Vec<f32>,
}

/// The averages of the pixels that end up in each of `n`.
fn shrink(from: &[u8], (w, h): (usize, usize), (tw, th): (usize, usize)) -> Vec<f32> {
    let cut = |i: usize, from: usize, to: usize| {
        let a = i * from / to;
        (a, ((i + 1) * from).div_ceil(to).clamp(a + 1, from.max(a + 1)))
    };
    let across: Vec<_> = (0..tw).map(|i| cut(i, w, tw)).collect();
    let mut out = Vec::with_capacity(tw * th);
    let mut sums = vec![0u32; w];
    for y in 0..th {
        let (a, b) = cut(y, h, th);
        sums.fill(0);
        for row in from[a * w..b * w].chunks_exact(w) {
            sums.iter_mut().zip(row).for_each(|(s, v)| *s += *v as u32);
        }
        out.extend(across.iter().map(|(l, r)| sums[*l..*r].iter().sum::<u32>() as f32 / ((r - l) * (b - a)) as f32));
    }
    out
}

pub fn say(net: &Net, room: &mut Room, p: Planes) -> Said {
    let size = (net.w, net.h);
    let half = (p.w.div_ceil(2), p.h.div_ceil(2));
    let (y0, ky, kc) = if p.full { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
    let mut luma = shrink(p.y, (p.w, p.h), size);
    luma.iter_mut().for_each(|v| *v = (*v - y0) * ky / 255.0);
    let (u, v) = (shrink(p.u, half, size), shrink(p.v, half, size));
    let (kr, kb) = if p.sd { (0.299, 0.114) } else { (0.2126, 0.0722) };
    let kg = 1.0 - kr - kb;
    let got = net.run(room, |x| {
        for (i, px) in x.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (y, u, v) = (luma[i], (u[i] - 128.0) * kc / 255.0, (v[i] - 128.0) * kc / 255.0);
            let (r, b) = (y + 2.0 * (1.0 - kr) * v, y + 2.0 * (1.0 - kb) * u);
            *px = [r, (y - kr * r - kb * b) / kg, b].map(|c: f32| c.clamp(0.0, 1.0));
        }
    });
    Said { mask: got.to_vec(), luma }
}

/// The mean of a window of `2r + 1`, that ends with the picture.
fn mean(x: &mut [f32], w: usize, h: usize, r: usize, line: &mut Vec<f32>) {
    line.resize(w.max(h * w), 0.0);
    for row in x.chunks_exact_mut(w) {
        let mut sum: f32 = row[..r.min(w)].iter().sum();
        for i in 0..w {
            if i + r < w {
                sum += row[i + r];
            }
            if i > r {
                sum -= row[i - r - 1];
            }
            line[i] = sum / ((i + r).min(w - 1) - i.saturating_sub(r) + 1) as f32;
        }
        row.copy_from_slice(&line[..w]);
    }
    let mut sums = vec![0.0f32; w];
    for row in x.chunks_exact(w).take(r.min(h)) {
        sums.iter_mut().zip(row).for_each(|(s, v)| *s += v);
    }
    for y in 0..h {
        if y + r < h {
            sums.iter_mut().zip(&x[(y + r) * w..][..w]).for_each(|(s, v)| *s += v);
        }
        if y > r {
            sums.iter_mut().zip(&x[(y - r - 1) * w..][..w]).for_each(|(s, v)| *s -= v);
        }
        let by = 1.0 / ((y + r).min(h - 1) - y.saturating_sub(r) + 1) as f32;
        line[y * w..][..w].iter_mut().zip(&sums).for_each(|(o, s)| *o = s * by);
    }
    x.copy_from_slice(&line[..w * h]);
}

/// The mask of `all[at]`, with what the ones around it say of what is the
/// same in them.
fn hold(all: &[&Said], at: usize, (w, h): (usize, usize)) -> Vec<f32> {
    let me = all[at];
    let mut sum = me.mask.clone();
    let mut much = vec![1.0f32; w * h];
    let mut line = vec![];
    for (i, other) in all.iter().enumerate().filter(|o| o.0 != at) {
        let far = i.abs_diff(at) as f32 / FAR;
        let near = (-0.5 * far * far).exp();
        let mut odd: Vec<f32> = me.luma.iter().zip(&other.luma).map(|(a, b)| (a - b).abs()).collect();
        mean(&mut odd, w, h, 1, &mut line);
        for ((s, m), (odd, v)) in sum.iter_mut().zip(&mut much).zip(odd.iter().zip(&other.mask)) {
            let same = near / (1.0 + (odd / MOVED).powi(4));
            *s += same * v;
            *m += same;
        }
    }
    sum.iter_mut().zip(&much).for_each(|(s, m)| *s /= m);
    sum
}

/// `x` at another size, in between its pixels.
fn grow(x: &[f32], (w, h): (usize, usize), (tw, th): (usize, usize), mut each: impl FnMut(usize, &[f32])) {
    let along = |to: usize, from: usize| -> Vec<(usize, usize, f32)> {
        (0..to)
            .map(|i| {
                let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, (from - 1) as f32);
                (at as usize, (at as usize + 1).min(from - 1), at.fract())
            })
            .collect()
    };
    let cols = along(tw, w);
    let mut tall = vec![0.0f32; w];
    let mut row = vec![0.0f32; tw];
    for (y, (a, b, k)) in along(th, h).into_iter().enumerate() {
        for (o, (p, q)) in tall.iter_mut().zip(x[a * w..][..w].iter().zip(&x[b * w..][..w])) {
            *o = p + (q - p) * k;
        }
        for (o, (l, r, k)) in row.iter_mut().zip(&cols) {
            *o = tall[*l] + (tall[*r] - tall[*l]) * k;
        }
        each(y, &row);
    }
}

/// The matte of `all[at]`, as big as `p`, which is its picture: 0..255.
pub fn matte(all: &[&Said], at: usize, small: (usize, usize), p: Planes) -> Vec<u8> {
    let (w, h) = small;
    let held = hold(all, at, small);
    // The matte as something the light of the picture explains around each
    // pixel (a guided filter): worked out small, used at the size of it.
    let light = &all[at].luma;
    let (r, least) = ((w / 80).max(2), 4e-4);
    let mut line = vec![];
    let smooth = |mut v: Vec<f32>, line: &mut Vec<f32>| {
        mean(&mut v, w, h, r, line);
        v
    };
    let mi = smooth(light.clone(), &mut line);
    let mp = smooth(held.clone(), &mut line);
    let ip = smooth(light.iter().zip(&held).map(|(a, b)| a * b).collect(), &mut line);
    let ii = smooth(light.iter().map(|a| a * a).collect(), &mut line);
    let a: Vec<f32> = (0..w * h).map(|i| (ip[i] - mi[i] * mp[i]) / (ii[i] - mi[i] * mi[i] + least)).collect();
    let b: Vec<f32> = (0..w * h).map(|i| mp[i] - a[i] * mi[i]).collect();
    let (a, b) = (smooth(a, &mut line), smooth(b, &mut line));
    let mut out = vec![0u8; p.w * p.h];
    let (y0, ky) = if p.full { (0.0, 1.0) } else { (16.0, 255.0 / 219.0) };
    let whole = |x: &[f32]| {
        let mut big = vec![0.0f32; p.w * p.h];
        grow(x, small, (p.w, p.h), |y, row| big[y * p.w..][..p.w].copy_from_slice(row));
        big
    };
    let (slopes, sure) = (whole(&a), whole(&held));
    grow(&b, small, (p.w, p.h), |y, row| {
        let line = &p.y[y * p.w..][..p.w];
        let known = slopes[y * p.w..].iter().zip(&sure[y * p.w..]);
        for (((o, l), (a, s)), b) in out[y * p.w..][..p.w].iter_mut().zip(line).zip(known).zip(row) {
            // It moves the edge, it does not find people nor take them away.
            let m = (a * (*l as f32 - y0) * ky / 255.0 + b).clamp(s - TRUST, s + TRUST);
            let t = ((m - CURVE.0) / (CURVE.1 - CURVE.0)).clamp(0.0, 1.0);
            *o = (t * t * (3.0 - 2.0 * t) * 255.0 + 0.5) as u8;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: (usize, usize) = (16, 9);

    /// Somebody on the right half, brighter than the room, as sure as `much`
    /// in the column of the edge.
    fn said(much: f32) -> Said {
        let of = |f: &dyn Fn(usize) -> f32| (0..SMALL.0 * SMALL.1).map(|i| f(i % SMALL.0)).collect();
        Said { mask: of(&|x| if x == 8 { much } else { f32::from(x > 8) }), luma: of(&|x| if x >= 8 { 0.8 } else { 0.2 }) }
    }

    #[test]
    fn a_picture_made_small_keeps_its_light() {
        let from: Vec<u8> = (0..32 * 18).map(|i| if i % 32 < 16 { 10 } else { 200 }).collect();
        let to = shrink(&from, (32, 18), SMALL);
        assert!(to.len() == 144 && to[7] == 10.0 && to[8] == 200.0);
        // To one that does not go into it, all of it still counts.
        assert!(shrink(&from, (32, 18), (7, 5)).iter().all(|v| (10.0..=200.0).contains(v)));
    }

    #[test]
    fn a_mean_ends_with_the_picture() {
        let mut x = vec![0.0; 25];
        x[0] = 9.0;
        mean(&mut x, 5, 5, 1, &mut vec![]);
        assert!((x[0] - 9.0 / 4.0).abs() < 1e-5 && (x[6] - 1.0).abs() < 1e-5 && x[12].abs() < 1e-5);
        let mut same = vec![3.0; 25];
        mean(&mut same, 5, 5, 9, &mut vec![]);
        assert!(same.iter().all(|v| (v - 3.0).abs() < 1e-5));
    }

    /// Where nothing moved, a picture that says another thing is outvoted;
    /// where something did, it is on its own.
    #[test]
    fn what_does_not_move_holds_still() {
        let (a, b) = (said(1.0), said(0.0));
        let one = hold(&[&a, &a, &b, &a, &a], 2, SMALL);
        assert!(one[8] > 0.7, "{}", one[8]);
        let mut lit = said(0.0);
        lit.luma.iter_mut().for_each(|v| *v += 0.15);
        let one = hold(&[&a, &a, &lit, &a, &a], 2, SMALL);
        assert!(one[8] < 0.05, "{}", one[8]);
    }

    /// At the size of the picture, with its edge where the light changes.
    #[test]
    fn the_edge_is_the_one_of_the_picture() {
        let (w, h) = (160, 90);
        let y: Vec<u8> = (0..w * h).map(|i| if i % w >= 84 { 204 } else { 51 }).collect();
        let c = vec![128; w * h / 4];
        let a = said(0.5);
        let m = matte(&[&a], 0, SMALL, Planes { w, h, y: &y, u: &c, v: &c, full: true, sd: false });
        let row = &m[45 * w..][..w];
        assert!(row[..70].iter().all(|v| *v < 8) && row[100..].iter().all(|v| *v > 247), "{row:?}");
        // It changes at once there, and not little by little.
        assert!(row[84] as i32 - row[83] as i32 > 60, "{:?}", &row[76..92]);
    }
}
