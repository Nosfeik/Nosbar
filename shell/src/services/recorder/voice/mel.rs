//! What the model hears: 30 s of sound as 3000 columns of 80 loudnesses, one
//! each 10 ms (a log-mel spectrogram, made the way Whisper was trained with).

use super::math::{linear, Data, Mat, Pool, Shares};

pub const RATE: usize = 16_000;
/// Samples of one column's step and of the stretch it looks at.
pub const HOP: usize = 160;
pub const SPAN: usize = 400;
/// Columns of a window.
pub const COLS: usize = 3000;
pub const BINS: usize = SPAN / 2 + 1;

pub struct Mel {
    window: Vec<f32>,
    /// The even and the odd half of a Fourier transform of `SPAN`, as matrices:
    /// it is a fraction of the encoder's work and has nothing of its own to tune.
    cos: Mat,
    sin: Mat,
    /// `bands` rows of `BINS`.
    filters: Mat,
    /// The loudest so far (log10), which says what is quiet.
    top: f32,
}

impl Mel {
    pub fn new(bands: usize, filters: Vec<f32>) -> Mel {
        let turn = |i: usize| (i % SPAN) as f64 * std::f64::consts::TAU / SPAN as f64;
        let half = SPAN / 2;
        let table = |inp: usize, from: usize, f: fn(f64) -> f64| {
            let data = (0..BINS).flat_map(|b| (0..inp).map(move |i| f(turn(b * (i + from))) as f32)).collect();
            Mat::new(BINS, inp, Data::F32(data))
        };
        Mel {
            window: (0..SPAN).map(|i| (0.5 - 0.5 * turn(i).cos()) as f32).collect(),
            cos: table(half + 1, 0, f64::cos),
            sin: table(half - 1, 1, f64::sin),
            filters: Mat::new(bands, BINS, Data::F32(filters)),
            top: f32::NEG_INFINITY,
        }
    }

    pub fn bands(&self) -> usize {
        self.filters.out
    }

    /// The columns of the window that starts at `from` in `sound`: the
    /// sample `from - back` is `sound[0]`, and after the end there is silence.
    /// `COLS` rows of `bands`.
    pub fn window(&mut self, pool: &Pool, sound: &[f32], back: usize) -> Vec<f32> {
        let half = SPAN / 2;
        let (mut even, mut odd) = (vec![0.0f32; COLS * (half + 1)], vec![0.0f32; COLS * (half - 1)]);
        let (se, so) = (Shares::new(&mut even), Shares::new(&mut odd));
        let window = &self.window;
        const STEP: usize = 250;
        pool.run(COLS / STEP, |p| {
            let mut x = [0.0f32; SPAN];
            for c in p * STEP..(p + 1) * STEP {
                let first = (back + c * HOP) as isize - half as isize;
                for (i, x) in x.iter_mut().enumerate() {
                    // Before the beginning, what comes after it, mirrored.
                    let at = (first + i as isize).unsigned_abs();
                    *x = sound.get(at).map_or(0.0, |s| s * window[i]);
                }
                // SAFETY: each column is of one piece.
                let (e, o) = unsafe { (se.part(c * (half + 1), half + 1), so.part(c * (half - 1), half - 1)) };
                e[0] = x[0];
                e[half] = x[half];
                for i in 1..half {
                    e[i] = x[i] + x[SPAN - i];
                    o[i - 1] = x[i] - x[SPAN - i];
                }
            }
        });
        let (mut re, mut im) = (vec![0.0f32; COLS * BINS], vec![0.0f32; COLS * BINS]);
        linear(pool, &even, &self.cos, None, &mut re);
        linear(pool, &odd, &self.sin, None, &mut im);
        for (r, i) in re.iter_mut().zip(&im) {
            *r = *r * *r + i * i;
        }
        let mut mel = vec![0.0f32; COLS * self.bands()];
        linear(pool, &re, &self.filters, None, &mut mel);
        for v in &mut mel {
            *v = v.max(1e-10).log10();
        }
        self.top = mel.iter().copied().fold(self.top, f32::max);
        let floor = self.top - 8.0;
        for v in &mut mel {
            *v = (v.max(floor) + 4.0) / 4.0;
        }
        mel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whisper's filters are Slaney's (librosa's default); made here from the
    /// formula, the model's file brings its own.
    fn slaney(bands: usize) -> Vec<f32> {
        let hz = |m: f64| if m < 15.0 { m * 200.0 / 3.0 } else { 1000.0 * ((m - 15.0) * (6.4f64).ln() / 27.0).exp() };
        let top = 15.0 + (8.0f64).ln() / (6.4f64).ln() * 27.0;
        let edge: Vec<f64> = (0..bands + 2).map(|i| hz(top * i as f64 / (bands + 1) as f64)).collect();
        (0..bands)
            .flat_map(|b| {
                let (l, c, r) = (edge[b], edge[b + 1], edge[b + 2]);
                (0..BINS).map(move |i| {
                    let f = i as f64 * RATE as f64 / SPAN as f64;
                    (((f - l) / (c - l)).min((r - f) / (r - c)).max(0.0) * 2.0 / (r - l)) as f32
                })
            })
            .collect()
    }

    /// Two tones and a ramp of loudness: the same every time.
    fn sound(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let loud = 0.1 + 0.5 * i as f64 / n as f64;
                (loud * ((std::f64::consts::TAU * 440.0 * t).sin() + 0.3 * (std::f64::consts::TAU * 3000.0 * t).cos())) as f32
            })
            .collect()
    }

    #[test]
    fn a_column_is_what_its_definition_says() {
        // Made apart, in Python: a plain transform in doubles, the same
        // filters from the formula.
        const BANDS: [usize; 7] = [0, 5, 11, 12, 40, 50, 79];
        let want: [(usize, [f32; 7]); 6] = [
            // The first looks at what comes before the sound, mirrored.
            (0, [0.63384, 0.69867, 0.76626, 0.99298, 0.06879, -0.10195, -0.43104]),
            (1, [0.12216, 0.15101, 1.09483, 0.95669, -0.43986, -0.52491, -0.52491]),
            (60, [-0.52491, -0.52491, 1.35446, 1.20978, -0.52491, -0.52491, -0.52491]),
            // The end of the sound, and past it.
            (124, [0.36619, 0.39571, 1.47509, 1.3337, -0.278, -0.07786, -0.49586]),
            (125, [0.87782, 0.94139, 1.33213, 1.28156, 0.27327, 0.43611, 0.00374]),
            (2000, [-0.52491; 7]),
        ];
        let pool = Pool::new(3, || {});
        let mut mel = Mel::new(80, slaney(80));
        let x = mel.window(&pool, &sound(20_000), 0);
        assert_eq!(x.len(), COLS * 80);
        for (c, want) in want {
            for (b, want) in BANDS.into_iter().zip(want) {
                let got = x[c * 80 + b];
                assert!((got - want).abs() < 2e-4, "column {c}, band {b}: {got} {want}");
            }
        }
        // The same moment, seen from a later window.
        let mut mel = Mel::new(80, slaney(80));
        let y = mel.window(&pool, &sound(20_000)[HOP * 10 - SPAN..], SPAN);
        for b in BANDS {
            assert!((y[50 * 80 + b] - x[60 * 80 + b]).abs() < 2e-3, "band {b}");
        }
    }
}
