//! A Whisper model as whisper.cpp keeps it on disk (`ggml-*.bin`): sizes, mel
//! filters, the text of each token and the weights.

use super::math::{Data, Mat, BLOCK};
use std::collections::HashMap;
use std::io::Read;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sizes {
    pub vocab: usize,
    pub audio_ctx: usize,
    pub audio_state: usize,
    pub audio_heads: usize,
    pub audio_layers: usize,
    pub text_ctx: usize,
    pub text_state: usize,
    pub text_heads: usize,
    pub text_layers: usize,
    pub bands: usize,
}

pub struct File {
    pub sizes: Sizes,
    pub filters: Vec<f32>,
    pub words: Vec<Vec<u8>>,
    tensors: HashMap<String, (Vec<usize>, Data)>,
}

const MAGIC: u32 = 0x6767_6d6c;
/// No tensor of a model that is used here comes near it.
const MOST: usize = 1 << 28;

struct In<R>(R);
impl<R: Read> In<R> {
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut v = vec![0; n];
        self.0.read_exact(&mut v).map_err(|e| e.to_string())?;
        Ok(v)
    }
    fn int(&mut self) -> Result<usize, String> {
        let b = self.bytes(4)?;
        let v = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        usize::try_from(v).map_err(|_| "negative size".into())
    }
    /// In pieces: twice a tensor is never in memory.
    fn numbers<T: Copy, const N: usize>(&mut self, n: usize, f: fn([u8; N]) -> T) -> Result<Vec<T>, String> {
        let mut to = Vec::with_capacity(n);
        let mut buf = vec![0u8; (1 << 16) / N * N];
        while to.len() < n {
            let most = buf.len();
            let b = &mut buf[..((n - to.len()) * N).min(most)];
            self.0.read_exact(b).map_err(|e| e.to_string())?;
            to.extend(b.chunks_exact(N).map(|c| f(c.try_into().unwrap_or([0; N]))));
        }
        Ok(to)
    }
    /// `n` blocks of numbers with their size in common: of 5 bits (`q5_0`, the
    /// highest of each apart) or of 8.
    fn small(&mut self, n: usize, five: bool) -> Result<Data, String> {
        let (mut by, mut v) = (Vec::with_capacity(n), Vec::with_capacity(n * BLOCK));
        if five {
            for b in self.numbers(n, |b: [u8; 22]| b)? {
                by.push(super::math::half(u16::from_le_bytes([b[0], b[1]])));
                let high = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
                let one = |i: usize| {
                    let low = if i < 16 { b[6 + i] & 15 } else { b[6 + i - 16] >> 4 };
                    (low | ((high >> i & 1) as u8) << 4) as i8 - 16
                };
                v.extend((0..BLOCK).map(one));
            }
        } else {
            for b in self.numbers(n, |b: [u8; 34]| b)? {
                by.push(super::math::half(u16::from_le_bytes([b[0], b[1]])));
                v.extend(b[2..].iter().map(|x| *x as i8));
            }
        }
        Ok(Data::I8(by, v))
    }
}

impl File {
    pub fn read(from: impl Read) -> Result<File, String> {
        let mut f = In(from);
        if f.int()? != MAGIC as usize {
            return Err("not a model".into());
        }
        let mut h = [0usize; 11];
        for v in &mut h {
            *v = f.int()?;
        }
        let sizes = Sizes {
            vocab: h[0],
            audio_ctx: h[1],
            audio_state: h[2],
            audio_heads: h[3],
            audio_layers: h[4],
            text_ctx: h[5],
            text_state: h[6],
            text_heads: h[7],
            text_layers: h[8],
            bands: h[9],
        };
        let sane = |v: usize, most: usize| (1..=most).contains(&v);
        if !(sane(h[0], 60_000) && h[1] == super::mel::COLS / 2 && sane(h[2], 4096) && sane(h[3], 64) && sane(h[4], 64))
            || !(sane(h[5], 4096) && h[6] == h[2] && sane(h[7], 64) && sane(h[8], 64) && sane(h[9], 256))
            || h[2] % h[3] != 0
            || h[6] % h[7] != 0
        {
            return Err("odd sizes in the model".into());
        }
        let (bands, bins) = (f.int()?, f.int()?);
        if bands != sizes.bands || bins != super::mel::BINS {
            return Err("odd filters in the model".into());
        }
        let filters = f.numbers(bands * bins, f32::from_le_bytes)?;
        let n = f.int()?;
        if n > sizes.vocab {
            return Err("odd vocabulary in the model".into());
        }
        let mut words = Vec::with_capacity(n);
        for _ in 0..n {
            let len = f.int()?;
            if len > 4096 {
                return Err("odd vocabulary in the model".into());
            }
            words.push(f.bytes(len)?);
        }
        let mut tensors = HashMap::new();
        loop {
            let mut first = [0u8; 4];
            // The end is only right here.
            match f.0.read(&mut first[..1]) {
                Ok(0) => break,
                Ok(_) => f.0.read_exact(&mut first[1..]).map_err(|e| e.to_string())?,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
            let (dims, name, kind) = (u32::from_le_bytes(first) as usize, f.int()?, f.int()?);
            if dims > 4 || name > 256 {
                return Err("odd tensor in the model".into());
            }
            let mut shape = Vec::new();
            let mut len = 1usize;
            for _ in 0..dims {
                let d = f.int()?;
                len = len.checked_mul(d).filter(|l| *l <= MOST).ok_or("odd tensor in the model")?;
                shape.push(d);
            }
            let name = String::from_utf8(f.bytes(name)?).map_err(|e| e.to_string())?;
            let data = match kind {
                0 => Data::F32(f.numbers(len, f32::from_le_bytes)?),
                1 => Data::F16(f.numbers(len, u16::from_le_bytes)?),
                6 | 8 if len % BLOCK == 0 && shape.first().is_some_and(|d| d % BLOCK == 0) => f.small(len / BLOCK, kind == 6)?,
                k => return Err(format!("{name}: kind {k} is not read")),
            };
            tensors.insert(name, (shape, data));
        }
        Ok(File { sizes, filters, words, tensors })
    }

    /// Weights with `out` rows of `inp` numbers.
    pub fn mat(&mut self, name: &str, out: usize, inp: usize) -> Result<Mat, String> {
        let (shape, data) = self.tensors.remove(name).ok_or_else(|| format!("the model has no {name}"))?;
        // The file has the innermost first, and a convolution's three as well.
        if shape.last() != Some(&out) || shape[..shape.len() - 1].iter().product::<usize>() != inp {
            return Err(format!("{name}: {shape:?} instead of {out}×{inp}"));
        }
        Ok(Mat::new(out, inp, data))
    }

    pub fn list(&mut self, name: &str, n: usize) -> Result<Vec<f32>, String> {
        let (shape, data) = self.tensors.remove(name).ok_or_else(|| format!("the model has no {name}"))?;
        if shape.iter().product::<usize>() != n {
            return Err(format!("{name}: {shape:?} instead of {n}"));
        }
        Ok(match data {
            Data::I8(..) => return Err(format!("{name}: it is not read in blocks")),
            Data::F32(v) => v,
            Data::F16(v) => {
                let mut to = vec![0.0; n];
                super::math::widen(&v, &mut to);
                to
            }
        })
    }
}

/// The tokens that are not text. In the many-language models they come after
/// the 50257 of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marks {
    pub end: u32,
    pub start: u32,
    /// First language, and how many.
    pub lang: u32,
    pub langs: u32,
    /// To say it in English, and to write what is said.
    pub translate: u32,
    pub transcribe: u32,
    pub nothing: u32,
    pub no_times: u32,
    /// `<|0.00|>`; one each 20 ms after it.
    pub times: u32,
}

pub const TIMES: u32 = 1501;

impl Marks {
    pub fn of(vocab: usize) -> Result<Marks, String> {
        // The end, the start, the languages, and 6 more before the times.
        let langs = (vocab as u32).checked_sub(50_257 + 2 + 6 + TIMES).filter(|n| *n >= 99).ok_or("the model knows only English")?;
        let lang = 50_259;
        let after = lang + langs;
        Ok(Marks {
            end: 50_257,
            start: 50_258,
            lang,
            langs,
            translate: after,
            transcribe: after + 1,
            nothing: after + 4,
            no_times: after + 5,
            times: after + 6,
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn int(to: &mut Vec<u8>, v: i32) {
        to.extend(v.to_le_bytes());
    }
    /// The smallest file with all its parts: two words and two tensors.
    pub fn small() -> Vec<u8> {
        let mut b = Vec::new();
        int(&mut b, MAGIC as i32);
        for v in [51_865, 1500, 8, 2, 1, 448, 8, 2, 1, 80, 1] {
            int(&mut b, v);
        }
        int(&mut b, 80);
        int(&mut b, 201);
        for i in 0..80 * 201 {
            b.extend((i as f32).to_le_bytes());
        }
        int(&mut b, 2);
        for w in ["hola", " mundo"] {
            int(&mut b, w.len() as i32);
            b.extend(w.as_bytes());
        }
        for (name, kind, shape) in [("half", 1, vec![3, 2]), ("full", 0, vec![1, 2])] {
            int(&mut b, shape.len() as i32);
            int(&mut b, name.len() as i32);
            int(&mut b, kind);
            shape.iter().for_each(|d| int(&mut b, *d));
            b.extend(name.as_bytes());
            for i in 0..shape.iter().product::<i32>() {
                if kind == 1 {
                    b.extend((0x3c00u16 + i as u16).to_le_bytes());
                } else {
                    b.extend((i as f32).to_le_bytes());
                }
            }
        }
        b
    }

    #[test]
    fn a_model_is_read_with_its_words_and_weights() {
        let mut f = File::read(&small()[..]).unwrap();
        assert_eq!((f.sizes.audio_state, f.sizes.text_ctx, f.sizes.bands), (8, 448, 80));
        assert_eq!(f.words, [b"hola".to_vec(), b" mundo".to_vec()]);
        assert_eq!((f.filters.len(), f.filters[7]), (80 * 201, 7.0));
        assert!(f.mat("half", 3, 2).is_err());
        assert_eq!(f.list("full", 2).unwrap(), [0.0, 1.0]);
        assert!(f.list("full", 2).is_err(), "taken already");
        let mut f = File::read(&small()[..]).unwrap();
        let m = f.mat("half", 2, 3).unwrap();
        let mut row = [0.0; 2];
        m.read(1, 1, &mut row);
        assert_eq!(row, [1.0 + 4.0 / 1024.0, 1.0 + 5.0 / 1024.0]);
    }

    /// The two kinds of small numbers, block by block as ggml writes them.
    #[test]
    fn small_weights_are_what_they_were() {
        let want: Vec<i8> = (0..32).map(|i| (i * 7 % 32) as i8 - 16).collect();
        let mut five = vec![0x00, 0x38];
        let all: Vec<u8> = want.iter().map(|v| (v + 16) as u8).collect();
        let high: u32 = all.iter().enumerate().map(|(i, v)| u32::from(v >> 4) << i).sum();
        five.extend(high.to_le_bytes());
        five.extend((0..16).map(|i| all[i] & 15 | (all[i + 16] & 15) << 4));
        let mut eight = vec![0x00, 0x38];
        eight.extend(want.iter().map(|v| *v as u8));
        for (b, is_five) in [(five, true), (eight, false)] {
            let m = Mat::new(1, 32, In(&b[..]).small(1, is_five).unwrap());
            let mut row = [0.0; 32];
            m.read(0, 0, &mut row);
            assert!(row.iter().zip(&want).all(|(r, w)| *r == f32::from(*w) * 0.5), "{row:?}");
            assert!(In(&b[..b.len() - 1]).small(1, is_five).is_err());
        }
    }

    #[test]
    fn a_broken_one_is_an_error() {
        let good = small();
        for cut in [0, 3, 20, 60, 2000, 64_400, good.len() - 1] {
            assert!(File::read(&good[..cut]).is_err(), "{cut}");
        }
        let mut r = crate_rng(7);
        for _ in 0..300 {
            let mut bad = good.clone();
            // The sizes at both ends, not the middle of the filters.
            let at = if r() % 2 == 0 { r() as usize % 60 } else { good.len() - 1 - r() as usize % 120 };
            bad[at] = r() as u8;
            let _ = File::read(&bad[..]);
        }
    }
    fn crate_rng(mut s: u32) -> impl FnMut() -> u32 {
        move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        }
    }

    #[test]
    fn marks_come_after_the_text() {
        let m = Marks::of(51_865).unwrap();
        assert_eq!((m.start, m.lang, m.transcribe, m.nothing, m.no_times, m.times), (50_258, 50_259, 50_359, 50_362, 50_363, 50_364));
        assert_eq!(m.times + TIMES, 51_865);
        assert!(Marks::of(51_864).is_err());
        // The one after has a language more.
        let m = Marks::of(51_866).unwrap();
        assert_eq!((m.langs, m.translate, m.transcribe, m.times + TIMES), (100, 50_359, 50_360, 51_866));
    }
}
