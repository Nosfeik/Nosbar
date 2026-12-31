//! Whisper's network, forward only: the encoder turns 30 s of sound into 1500
//! vectors and the decoder, from them and the text so far, says what comes
//! next.

use super::math::{add, attend, dot, gelu, linear, norm, pack, rows, softmax, Head, Mat, Pool, Shares};
use super::mel::COLS;
use super::model::{File, Marks, Sizes};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Texts of the same window tried side by side.
pub const SLOTS: usize = 5;

struct Norm {
    scale: Vec<f32>,
    shift: Vec<f32>,
}
struct Dense {
    w: Mat,
    b: Option<Vec<f32>>,
}
struct Attn {
    q: Dense,
    k: Dense,
    v: Dense,
    out: Dense,
}
struct Block {
    ln: Norm,
    attn: Attn,
    /// Only the decoder looks at the sound.
    cross: Option<(Norm, Attn)>,
    ln_up: Norm,
    up: Dense,
    down: Dense,
}

impl Norm {
    fn of(f: &mut File, name: &str, d: usize) -> Result<Norm, String> {
        Ok(Norm { scale: f.list(&format!("{name}.weight"), d)?, shift: f.list(&format!("{name}.bias"), d)? })
    }
    fn run(&self, pool: &Pool, x: &[f32], y: &mut [f32]) {
        let d = self.scale.len();
        rows(pool, y, d, |from, y| norm(&x[from * d..][..y.len()], &self.scale, &self.shift, y));
    }
}

impl Dense {
    fn of(f: &mut File, name: &str, out: usize, inp: usize, bias: bool) -> Result<Dense, String> {
        let b = if bias { Some(f.list(&format!("{name}.bias"), out)?) } else { None };
        Ok(Dense { w: f.mat(&format!("{name}.weight"), out, inp)?, b })
    }
    fn run(&self, pool: &Pool, x: &[f32], y: &mut [f32]) {
        linear(pool, x, &self.w, self.b.as_deref(), y);
    }
}

impl Attn {
    fn of(f: &mut File, name: &str, d: usize) -> Result<Attn, String> {
        let mut part = |p: &str, bias| Dense::of(f, &format!("{name}.{p}"), d, d, bias);
        Ok(Attn { q: part("query", true)?, k: part("key", false)?, v: part("value", true)?, out: part("out", true)? })
    }
}

impl Block {
    fn of(f: &mut File, name: &str, d: usize, cross: bool) -> Result<Block, String> {
        Ok(Block {
            ln: Norm::of(f, &format!("{name}.attn_ln"), d)?,
            attn: Attn::of(f, &format!("{name}.attn"), d)?,
            cross: if cross {
                Some((Norm::of(f, &format!("{name}.cross_attn_ln"), d)?, Attn::of(f, &format!("{name}.cross_attn"), d)?))
            } else {
                None
            },
            ln_up: Norm::of(f, &format!("{name}.mlp_ln"), d)?,
            up: Dense::of(f, &format!("{name}.mlp.0"), 4 * d, d, true)?,
            down: Dense::of(f, &format!("{name}.mlp.2"), d, 4 * d, true)?,
        })
    }

    /// `x += down(gelu(up(ln(x))))`.
    fn grow(&self, pool: &Pool, x: &mut [f32], t: &mut Temp) {
        let (n, d) = (x.len(), self.ln_up.scale.len());
        self.ln_up.run(pool, x, &mut t.ln[..n]);
        self.up.run(pool, &t.ln[..n], &mut t.up[..4 * n]);
        rows(pool, &mut t.up[..4 * n], 4 * d, |_, v| gelu(v));
        self.down.run(pool, &t.up[..4 * n], &mut t.out[..n]);
        add(x, 1.0, &t.out[..n]);
    }
}

/// Room for what a layer computes, used again by the next one.
struct Temp {
    ln: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    mid: Vec<f32>,
    out: Vec<f32>,
    up: Vec<f32>,
}
impl Temp {
    fn new(n: usize) -> Temp {
        let z = || vec![0.0; n];
        Temp { ln: z(), q: z(), k: z(), v: z(), mid: z(), out: z(), up: vec![0.0; 4 * n] }
    }
}

/// The sound of a window, as each head of the decoder looks at it.
pub struct Heard {
    /// Layer × head.
    heads: Vec<Head>,
}

/// The next token of one of the texts: it goes at `at`, in `slot`, after the
/// ones in `path` (the slot of each place before it).
pub struct Row<'a> {
    pub token: u32,
    pub at: usize,
    pub slot: usize,
    pub path: &'a [u8],
}

/// How much each token looked at each moment, in the heads that follow the
/// speech: head × row × 1500, before the softmax.
pub struct Look {
    pub heads: Vec<(usize, usize)>,
    pub scores: Vec<f32>,
}

/// Keys and values of the text so far: place × slot × state, per layer.
/// What is written never changes, so texts share their beginning.
pub struct Memory {
    k: Vec<Vec<f32>>,
    v: Vec<Vec<f32>>,
}

pub struct Net {
    pub sizes: Sizes,
    pub marks: Marks,
    conv1: Dense,
    conv2: Dense,
    places: Vec<f32>,
    encoder: Vec<Block>,
    ln_heard: Norm,
    tokens: Mat,
    text_places: Vec<f32>,
    decoder: Vec<Block>,
    ln_text: Norm,
}

/// The user said stop.
#[derive(Debug, PartialEq)]
pub struct Stopped;

impl Net {
    pub fn new(f: &mut File) -> Result<Net, String> {
        let s = f.sizes;
        let d = s.audio_state;
        Ok(Net {
            sizes: s,
            marks: Marks::of(s.vocab)?,
            conv1: Dense::of(f, "encoder.conv1", d, 3 * s.bands, true)?,
            conv2: Dense::of(f, "encoder.conv2", d, 3 * d, true)?,
            places: f.list("encoder.positional_embedding", s.audio_ctx * d)?,
            encoder: (0..s.audio_layers).map(|i| Block::of(f, &format!("encoder.blocks.{i}"), d, false)).collect::<Result<_, _>>()?,
            ln_heard: Norm::of(f, "encoder.ln_post", d)?,
            tokens: f.mat("decoder.token_embedding.weight", s.vocab, d)?,
            text_places: f.list("decoder.positional_embedding", s.text_ctx * d)?,
            decoder: (0..s.text_layers).map(|i| Block::of(f, &format!("decoder.blocks.{i}"), d, true)).collect::<Result<_, _>>()?,
            ln_text: Norm::of(f, "decoder.ln", d)?,
        })
    }

    pub fn memory(&self) -> Memory {
        // Zeros the system gives when they are touched, not before.
        let all = || (0..self.sizes.text_layers).map(|_| vec![0.0; self.sizes.text_ctx * SLOTS * self.sizes.text_state]).collect();
        Memory { k: all(), v: all() }
    }

    /// The heads that follow the speech word by word, by model; the last
    /// half of the layers in one that isn't known.
    pub fn followers(&self) -> Vec<(usize, usize)> {
        match (self.sizes.text_layers, self.sizes.text_state) {
            (4, 384) => vec![(2, 2), (3, 0), (3, 2), (3, 3), (3, 4), (3, 5)],
            (6, 512) => vec![(3, 1), (4, 2), (4, 3), (4, 7), (5, 1), (5, 2), (5, 4), (5, 6)],
            (12, 768) => vec![(5, 3), (5, 9), (8, 0), (8, 4), (8, 7), (8, 8), (9, 0), (9, 7), (9, 9), (10, 5)],
            (24, 1024) => vec![(13, 15), (15, 4), (15, 15), (16, 1), (20, 0), (23, 4)],
            // large-v3-turbo.
            (4, 1280) => vec![(2, 4), (2, 11), (3, 3), (3, 6), (3, 11), (3, 14)],
            (l, _) => (l / 2..l).flat_map(|l| (0..self.sizes.text_heads).map(move |h| (l, h))).collect(),
        }
    }

    /// `mel`: 3000 rows of `bands`.
    pub fn hear(&self, pool: &Pool, mel: &[f32], stop: &AtomicBool) -> Result<Heard, Stopped> {
        let (s, d) = (&self.sizes, self.sizes.audio_state);
        let mut x1 = vec![0.0; COLS * d];
        self.conv1.run(pool, &beside(mel, s.bands, 1), &mut x1);
        rows(pool, &mut x1, d, |_, v| gelu(v));
        let mut x = vec![0.0; s.audio_ctx * d];
        self.conv2.run(pool, &beside(&x1, d, 2), &mut x);
        drop(x1);
        rows(pool, &mut x, d, |_, v| gelu(v));
        add(&mut x, 1.0, &self.places);
        let mut t = Temp::new(s.audio_ctx * d);
        let mut heads: Vec<Head> = (0..s.audio_heads).map(|_| Head::default()).collect();
        for b in &self.encoder {
            if stop.load(Relaxed) {
                return Err(Stopped);
            }
            b.ln.run(pool, &x, &mut t.ln);
            b.attn.q.run(pool, &t.ln, &mut t.q);
            keys(pool, &b.attn, &t.ln, &mut t.k, &mut t.v, &mut heads);
            self.each_head(pool, &mut t.q, s.audio_heads, &heads, &mut t.mid);
            b.attn.out.run(pool, &t.mid, &mut t.out);
            add(&mut x, 1.0, &t.out);
            if stop.load(Relaxed) {
                return Err(Stopped);
            }
            b.grow(pool, &mut x, &mut t);
        }
        self.ln_heard.run(pool, &x, &mut t.ln);
        let mut all = Vec::new();
        for b in &self.decoder {
            if stop.load(Relaxed) {
                return Err(Stopped);
            }
            let mut heads: Vec<Head> = (0..s.text_heads).map(|_| Head::default()).collect();
            if let Some((_, cross)) = &b.cross {
                keys(pool, cross, &t.ln, &mut t.k, &mut t.v, &mut heads);
            }
            all.append(&mut heads);
        }
        Ok(Heard { heads: all })
    }

    /// Every row of `q` through every head, in pieces that fit in the cache.
    fn each_head(&self, pool: &Pool, q: &mut [f32], count: usize, heads: &[Head], y: &mut [f32]) {
        const TALL: usize = 48;
        let d = self.sizes.audio_state;
        let (wide, n) = (d / count, q.len() / d);
        let by = 1.0 / (wide as f32).sqrt();
        q.iter_mut().for_each(|v| *v *= by);
        let out = Shares::new(y);
        let pieces = n.div_ceil(TALL);
        pool.run(pieces * count, |i| {
            let (h, from) = (i / pieces, i % pieces * TALL);
            let m = TALL.min(n - from);
            // SAFETY: a head's columns of these rows are of this piece only.
            unsafe { attend(&q[from * d + h * wide..], d, m, wide, &heads[h], out, from * d + h * wide, d, None) };
        });
    }

    /// Writes the rows in `mem` and says, in `next`, how likely each token is
    /// after each of them (`vocab` numbers per row, before the softmax).
    pub fn step(&self, pool: &Pool, heard: &Heard, mem: &mut Memory, new: &[Row], next: Option<&mut Vec<f32>>, mut look: Option<&mut Look>) {
        let (s, d, n) = (&self.sizes, self.sizes.text_state, new.len());
        let (count, wide) = (s.text_heads, d / s.text_heads);
        let by = 1.0 / (wide as f32).sqrt();
        let mut x = vec![0.0; n * d];
        for (r, x) in new.iter().zip(x.chunks_exact_mut(d)) {
            self.tokens.read(r.token as usize, 0, x);
            add(x, 1.0, &self.text_places[r.at * d..][..d]);
        }
        if let Some(l) = look.as_deref_mut() {
            l.scores = vec![0.0; l.heads.len() * n * s.audio_ctx];
        }
        let mut t = Temp::new(n * d);
        for (layer, b) in self.decoder.iter().enumerate() {
            b.ln.run(pool, &x, &mut t.ln);
            b.attn.q.run(pool, &t.ln, &mut t.q);
            b.attn.k.run(pool, &t.ln, &mut t.k);
            b.attn.v.run(pool, &t.ln, &mut t.v);
            let (mk, mv) = (&mut mem.k[layer], &mut mem.v[layer]);
            for (i, r) in new.iter().enumerate() {
                let to = (r.at * SLOTS + r.slot) * d;
                mk[to..to + d].copy_from_slice(&t.k[i * d..][..d]);
                mv[to..to + d].copy_from_slice(&t.v[i * d..][..d]);
            }
            let (mk, mv, q) = (&*mk, &*mv, &t.q);
            rows_by(pool, &mut t.mid, d, |i, y| {
                let r = &new[i];
                y.fill(0.0);
                let mut w = vec![0.0f32; r.at + 1];
                let place = |p: usize| (p * SLOTS + r.path.get(p).map_or(r.slot, |s| *s as usize)) * d;
                for h in 0..count {
                    let c = h * wide;
                    let q = &q[i * d + c..][..wide];
                    for (p, w) in w.iter_mut().enumerate() {
                        *w = by * dot(q, &mk[place(p) + c..][..wide]);
                    }
                    softmax(&mut w);
                    for (p, w) in w.iter().enumerate() {
                        add(&mut y[c..c + wide], *w, &mv[place(p) + c..][..wide]);
                    }
                }
            });
            b.attn.out.run(pool, &t.mid, &mut t.out);
            add(&mut x, 1.0, &t.out);
            if let Some((ln, cross)) = &b.cross {
                ln.run(pool, &x, &mut t.ln);
                cross.q.run(pool, &t.ln, &mut t.q);
                t.q.iter_mut().for_each(|v| *v *= by);
                let (q, out) = (&t.q, Shares::new(&mut t.mid));
                let wanted = look.as_deref_mut().map(|l| (&l.heads, Shares::new(&mut l.scores)));
                pool.run(count, |h| {
                    let mine = wanted.as_ref().and_then(|(heads, to)| Some((heads.iter().position(|x| *x == (layer, h))?, to)));
                    // SAFETY: a head's columns, and its scores, are of this piece only.
                    unsafe {
                        let see = mine.map(|(i, to)| to.part(i * n * s.audio_ctx, n * s.audio_ctx));
                        attend(&q[h * wide..], d, n, wide, &heard.heads[layer * count + h], out, h * wide, d, see);
                    }
                });
                cross.out.run(pool, &t.mid, &mut t.out);
                add(&mut x, 1.0, &t.out);
            }
            b.grow(pool, &mut x, &mut t);
        }
        if let Some(next) = next {
            self.ln_text.run(pool, &x, &mut t.ln);
            next.resize(n * s.vocab, 0.0);
            linear(pool, &t.ln, &self.tokens, None, next);
        }
    }
}

/// Keys and values of `x`, split by head and packed.
fn keys(pool: &Pool, a: &Attn, x: &[f32], k: &mut [f32], v: &mut [f32], heads: &mut [Head]) {
    a.k.run(pool, x, k);
    a.v.run(pool, x, v);
    let d = a.k.w.out;
    let (n, wide, count) = (x.len() / d, d / heads.len(), heads.len());
    let (k, v, all) = (&*k, &*v, Shares::new(heads));
    pool.run(count, |i| {
        // SAFETY: one head each.
        let h = unsafe { &mut all.part(i, 1)[0] };
        h.n = n;
        pack(&k[i * wide..], d, n, wide, true, &mut h.keys);
        pack(&v[i * wide..], d, n, wide, false, &mut h.values);
    });
}

/// One row each, in this thread when they are few and short.
fn rows_by(pool: &Pool, v: &mut [f32], width: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    let all = Shares::new(v);
    // SAFETY: a row each.
    pool.run(all.len() / width, |i| f(i, unsafe { all.part(i * width, width) }));
}

/// Each `by`-th row between its neighbours (zeros past the ends), by feature:
/// a convolution of 3 is then a product.
fn beside(x: &[f32], d: usize, by: usize) -> Vec<f32> {
    let n = x.len() / d;
    let mut to = vec![0.0; n / by * 3 * d];
    for (r, to) in to.chunks_exact_mut(3 * d).enumerate() {
        for side in 0..3 {
            let Some(at) = (r * by + side).checked_sub(1).filter(|a| *a < n) else { continue };
            for (c, v) in x[at * d..][..d].iter().enumerate() {
                to[c * 3 + side] = *v;
            }
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_convolution_sees_its_neighbours() {
        let x = [1.0, 10.0, 2.0, 20.0, 3.0, 30.0, 4.0, 40.0];
        assert_eq!(beside(&x, 2, 1)[..12], [0.0, 1.0, 2.0, 0.0, 10.0, 20.0, 1.0, 2.0, 3.0, 10.0, 20.0, 30.0]);
        assert_eq!(beside(&x, 2, 2), [0.0, 1.0, 2.0, 0.0, 10.0, 20.0, 2.0, 3.0, 4.0, 20.0, 30.0, 40.0]);
    }
}
