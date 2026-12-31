//! The halo of the webcam: a band around it where what is behind is out of
//! focus, more and more towards it, and its own edge let go little by
//! little. What is behind is made small first and blurred there, so it costs
//! about the same at any size and looks the same at all of them.

use super::back::grain;
use super::scene::Shape;

/// Part of the band, from the webcam out, that is all out of focus.
const FULL: f32 = 0.3;
/// How wide the blur is, in widths of the band and in short sides.
const BLUR: f32 = 0.17;
const LEAST: f32 = 0.0055;
/// How much of the edge of the webcam is let go, in widths of the band and
/// at most in halves of the webcam.
const FEATHER: f32 = 0.16;
const EDGE: f32 = 0.12;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where it is and how it is drawn, in pixels of a `w` x `h` picture.
#[derive(Clone, Copy)]
pub struct Halo {
    shape: Shape,
    /// How far out it goes.
    band: f32,
    sigma: f32,
    /// How far in the edge of the webcam goes.
    feather: f32,
    /// What is drawn: x and y from and to.
    x: (usize, usize),
    y: (usize, usize),
    wide: usize,
    /// Its small picture: of how many pixels each one is made, and which
    /// columns and rows go in it.
    step: usize,
    columns: (usize, usize),
    pub rows: (usize, usize),
}

impl Halo {
    /// Around `shape`, `width` short sides wide. None if it is not seen.
    pub fn new(shape: Shape, width: f32, (w, h): (usize, usize)) -> Option<Halo> {
        let short = w.min(h) as f32;
        let band = if width.is_finite() { width.clamp(0.0, 0.5) * short } else { 0.0 };
        if band < 0.5 {
            return None;
        }
        let span = |c: f32, half: f32, side: usize| {
            let from = (c - half - band).floor().max(0.0) as usize;
            (from, ((c + half + band).ceil().max(0.0) as usize).min(side))
        };
        let (x, y) = (span(shape.cx, shape.hw, w), span(shape.cy, shape.hh, h));
        if x.0 >= x.1 || y.0 >= y.1 {
            return None;
        }
        let feather = (band * FEATHER).min(shape.hw.min(shape.hh) * EDGE).max(1.0);
        let sigma = band * BLUR + short * LEAST;
        // Two of its pixels are the width of the blur: enough, and few.
        let step = ((sigma / 2.0) as usize).max(1);
        // Some more on each side than what is seen, or its edge would be.
        let more = (sigma * 3.0).ceil() as usize + step;
        let range = |(a, b): (usize, usize), side: usize| (a.saturating_sub(more), (b + more).min(side));
        Some(Halo { shape, band, sigma, feather, x, y, wide: w, step, columns: range(x, w), rows: range(y, h) })
    }

    /// How much out of focus it is at a distance from the webcam.
    fn haze(&self, away: f32) -> f32 {
        1.0 - smooth((away / self.band - FULL) / (1.0 - FULL))
    }

    /// How much there is of the webcam at a pixel.
    pub fn cover(&self, x: usize, y: usize) -> f32 {
        smooth((0.5 - self.shape.away(x as f32 + 0.5, y as f32 + 0.5)) / self.feather)
    }

    /// The pixels of row `y` where there is nothing but the webcam.
    pub fn whole(&self, y: usize) -> (usize, usize) {
        self.shape.smaller(self.feather - 0.5).whole(y, self.wide)
    }

    /// A band has this many rows, or some times it.
    pub fn step(&self) -> usize {
        self.step
    }

    /// The rows of the small picture that some of `rows` make.
    pub fn gather(&self, band: &[u8]) -> Vec<[f32; 3]> {
        let ((x0, x1), step) = (self.columns, self.step);
        let sw = (x1 - x0).div_ceil(step);
        let mut small = vec![];
        let mut sums = vec![[0u32; 3]; sw];
        for rows in band.chunks(self.wide * 4 * step) {
            sums.fill([0; 3]);
            for row in rows.chunks_exact(self.wide * 4) {
                let line = row[x0 * 4..x1 * 4].as_chunks::<4>().0;
                for (sum, some) in sums.iter_mut().zip(line.chunks(step)) {
                    for p in some {
                        for c in 0..3 {
                            sum[c] += p[c] as u32;
                        }
                    }
                }
            }
            let high = rows.len() / (self.wide * 4);
            small.extend(sums.iter().enumerate().map(|(i, sum)| {
                let n = (high * step.min(x1 - x0 - i * step)) as f32;
                sum.map(|v| v as f32 / n)
            }));
        }
        small
    }

    /// All of the small picture, out of focus.
    pub fn blur(&self, mut small: Vec<[f32; 3]>) -> Haze {
        let step = self.step;
        let sw = (self.columns.1 - self.columns.0).div_ceil(step);
        let sh = small.len() / sw;
        // Being made small and big again blurs it too.
        let step_f = step as f32;
        let own = if step > 1 { (step_f * step_f - 1.0) / 12.0 + step_f * step_f / 6.0 } else { 0.0 };
        let sigma = (self.sigma * self.sigma - own).max(0.01).sqrt() / step_f;
        let kernel = bell(sigma);
        let mut next = vec![[0f32; 3]; sw * sh];
        soften(&small, &mut next, sw, &kernel);
        // The columns, as rows of what is lying on its side.
        let mut side = vec![[0f32; 3]; sw * sh];
        turned(&next, sw, &mut side);
        let mut last = vec![[0f32; 3]; sw * sh];
        soften(&side, &mut last, sh, &kernel);
        turned(&last, sh, &mut small);
        Haze { small, sw, sh, step: step_f, x0: self.columns.0 as f32, y0: self.rows.0 as f32 }
    }

    /// Row `y` of the picture with the halo on it.
    pub fn row(&self, haze: &Haze, y: usize, row: &mut [u8]) {
        if y < self.y.0 || y >= self.y.1 {
            return;
        }
        let skip = self.whole(y);
        let (i, k) = place(y, haze.y0, haze.step, haze.sh);
        let (up, down) = (&haze.small[i * haze.sw..][..haze.sw], &haze.small[(i + 1).min(haze.sh - 1) * haze.sw..][..haze.sw]);
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate().take(self.x.1).skip(self.x.0) {
            if x >= skip.0 && x < skip.1 {
                continue;
            }
            let much = self.haze(self.shape.away(x as f32 + 0.5, y as f32 + 0.5));
            if much <= 0.002 {
                continue;
            }
            let (j, l) = place(x, haze.x0, haze.step, haze.sw);
            let j1 = (j + 1).min(haze.sw - 1);
            let g = grain(x, y);
            for c in 0..3 {
                let (a, b) = (up[j][c] + (up[j1][c] - up[j][c]) * l, down[j][c] + (down[j1][c] - down[j][c]) * l);
                let soft = a + (b - a) * k;
                px[c] = (px[c] as f32 + (soft - px[c] as f32) * much + g).min(255.0) as u8;
            }
        }
    }
}

/// The small picture of what is behind.
pub struct Haze {
    small: Vec<[f32; 3]>,
    sw: usize,
    sh: usize,
    step: f32,
    x0: f32,
    y0: f32,
}

/// Between which two of the small picture a pixel is, and how far.
fn place(at: usize, from: f32, step: f32, n: usize) -> (usize, f32) {
    let u = ((at as f32 + 0.5 - from) / step - 0.5).clamp(0.0, n as f32 - 1.0);
    (u as usize, u.fract())
}

/// Half of a bell and its middle, that adds up to 1 with the other half.
fn bell(sigma: f32) -> Vec<f32> {
    let n = (sigma * 3.0).ceil() as usize;
    let mut k: Vec<f32> = (0..=n).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let all = k[0] + 2.0 * k[1..].iter().sum::<f32>();
    k.iter_mut().for_each(|v| *v /= all);
    k
}

/// Each row of `from` blurred along itself; past its ends, its ends.
fn soften(from: &[[f32; 3]], to: &mut [[f32; 3]], w: usize, k: &[f32]) {
    for (a, o) in from.chunks_exact(w).zip(to.chunks_exact_mut(w)) {
        for (i, o) in o.iter_mut().enumerate() {
            *o = a[i].map(|v| v * k[0]);
            for (d, k) in k.iter().enumerate().skip(1) {
                let (l, r) = (&a[i.saturating_sub(d)], &a[(i + d).min(w - 1)]);
                for c in 0..3 {
                    o[c] += (l[c] + r[c]) * k;
                }
            }
        }
    }
}

fn turned(from: &[[f32; 3]], w: usize, to: &mut [[f32; 3]]) {
    let h = from.len() / w;
    for (y, row) in from.chunks_exact(w).enumerate() {
        for (x, p) in row.iter().enumerate() {
            to[x * h + y] = *p;
        }
    }
}

#[cfg(test)]
mod tests {
    use tiny_skia::Pixmap;

    use super::super::camera::Card;
    use super::*;

    const SIZE: (usize, usize) = (640, 400);

    fn picture((w, h): (usize, usize), f: impl Fn(usize, usize) -> [u8; 3]) -> Pixmap {
        let mut pm = Pixmap::new(w as u32, h as u32).unwrap();
        for (i, p) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [r, g, b] = f(i % w, i / w);
            *p = [r, g, b, 255];
        }
        pm
    }

    fn drawn(halo: &Halo, pm: &Pixmap) -> Pixmap {
        let stride = pm.width() as usize * 4;
        // In two bands, as the threads do.
        let near = &pm.data()[halo.rows.0 * stride..halo.rows.1 * stride];
        let (a, b) = near.split_at((halo.step() * stride).min(near.len()));
        let haze = halo.blur([halo.gather(a), halo.gather(b)].concat());
        let mut out = pm.clone();
        for (y, row) in out.data_mut().chunks_exact_mut(stride).enumerate() {
            halo.row(&haze, y, row);
        }
        out
    }

    /// A circle, a rounded one, corners, over an edge, over all of them.
    fn shapes() -> Vec<Shape> {
        let of = |x: f64, y: f64, w: f64, h: f64, r: f64| Shape::new(Card { x, y, w, h }, r);
        vec![
            of(250.0, 120.0, 140.0, 140.0, 70.0),
            of(200.0, 100.0, 240.0, 135.0, 22.0),
            of(200.0, 100.0, 240.0, 135.0, 0.0),
            of(570.0, 330.0, 140.0, 140.0, 70.0),
            of(-60.0, -30.0, 240.0, 135.0, 22.0),
            of(0.0, 0.0, 640.0, 200.0, 0.0),
            of(-20.0, -20.0, 680.0, 440.0, 30.0),
            of(300.0, 200.0, 8.0, 8.0, 4.0),
        ]
    }

    #[test]
    fn it_goes_as_far_as_it_says_whatever_the_shape() {
        let pm = picture(SIZE, |x, _| if x / 4 % 2 == 0 { [0; 3] } else { [255; 3] });
        for shape in shapes() {
            for width in [0.015f32, 0.05, 0.15] {
                let halo = Halo::new(shape, width, SIZE).unwrap();
                let band = width * SIZE.1 as f32;
                let out = drawn(&halo, &pm);
                for y in 0..SIZE.1 {
                    let (a, b) = halo.whole(y);
                    for x in 0..SIZE.0 {
                        let away = shape.away(x as f32 + 0.5, y as f32 + 0.5);
                        let (was, is) = (pm.pixel(x as u32, y as u32).unwrap().red(), out.pixel(x as u32, y as u32).unwrap().red());
                        if away >= band {
                            assert_eq!(was, is, "it goes too far at {x},{y}");
                        }
                        // Up against the webcam no stripe is left. (Near the
                        // edge of the picture its last one counts for more.)
                        if width == 0.15 && (0.0..band * 0.2).contains(&away) && (40..SIZE.0 - 40).contains(&x) {
                            assert!(is.abs_diff(127) < 24, "{is} at {x},{y}");
                        }
                        // Where the webcam covers all, all of it is the webcam.
                        if x >= a && x < b {
                            assert!(halo.cover(x, y) > 0.995, "{x},{y}: {}", halo.cover(x, y));
                        }
                        // And outside of its shape there is none of it.
                        if away >= 0.5 {
                            assert_eq!(halo.cover(x, y), 0.0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn it_fades_out_and_the_edge_goes_in_bit_by_bit() {
        let halo = Halo::new(shapes()[0], 0.1, SIZE).unwrap();
        let out: Vec<f32> = (0..=40).map(|i| halo.haze(i as f32)).collect();
        assert_eq!((out[0], out[40]), (1.0, 0.0));
        assert!(out.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] < 0.08), "{out:?}");
        // Along the row of its middle, from its left edge.
        let edge: Vec<f32> = (245..262).map(|x| halo.cover(x, 190)).collect();
        assert!(edge[0] == 0.0 && edge[16] == 1.0 && edge.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.4), "{edge:?}");
    }

    #[test]
    fn what_is_flat_stays_as_it_is() {
        let pm = picture(SIZE, |_, _| [37, 120, 201]);
        for shape in shapes() {
            let out = drawn(&Halo::new(shape, 0.08, SIZE).unwrap(), &pm);
            let off = out.data().iter().zip(pm.data()).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(off <= Some(1), "{off:?}");
        }
    }

    #[test]
    fn it_looks_the_same_at_every_size() {
        // The same drawing at the size of an export and at the one of the
        // editor: made as small, the big one is the small one.
        let at = |k: usize| {
            let size = (SIZE.0 * k, SIZE.1 * k);
            let pm = picture(size, |x, y| if (x / (20 * k) + y / (20 * k)).is_multiple_of(2) { [230, 40, 40] } else { [30, 60, 220] });
            let kf = k as f64;
            let shape = Shape::new(Card { x: 250.0 * kf, y: 120.0 * kf, w: 140.0 * kf, h: 140.0 * kf }, 70.0 * kf);
            drawn(&Halo::new(shape, 0.08, size).unwrap(), &pm)
        };
        let (big, small) = (at(4), at(1));
        let shape = shapes()[0];
        let (mut sum, mut most) = (0.0, 0.0f32);
        for y in 0..SIZE.1 {
            // Under the webcam nobody sees it, and it is not drawn.
            for x in (0..SIZE.0).filter(|x| shape.away(*x as f32 + 0.5, y as f32 + 0.5) >= 0.0) {
                let mean = |c: usize| {
                    let all = (0..16).map(|i| big.data()[((y * 4 + i / 4) * SIZE.0 * 4 + x * 4 + i % 4) * 4 + c] as f32);
                    all.sum::<f32>() / 16.0
                };
                let far = (0..3).map(|c| (mean(c) - small.data()[(y * SIZE.0 + x) * 4 + c] as f32).abs()).fold(0.0, f32::max);
                sum += far;
                most = most.max(far);
            }
        }
        let mean = sum / (SIZE.0 * SIZE.1) as f32;
        assert!(mean < 0.5 && most < 14.0, "{mean} on the whole, {most} at most");
    }

    #[test]
    fn nothing_to_see_is_none() {
        let shape = shapes()[0];
        for width in [0.0, -1.0, f32::NAN, 0.001] {
            assert!(Halo::new(shape, width, SIZE).is_none(), "{width}");
        }
        assert!(Halo::new(Shape::new(Card { x: 900.0, y: 900.0, w: 100.0, h: 100.0 }, 50.0), 0.1, SIZE).is_none());
    }
}
