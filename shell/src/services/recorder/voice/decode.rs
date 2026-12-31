//! From sound to words with their moments: window by window, the most likely
//! text, and then when each word was said.

use super::audio::Sound;
use super::math::{softmax, Pool};
use super::mel::{Mel, HOP, RATE};
use super::model::File;
use super::net::{Heard, Look, Memory, Net, Row, Stopped, SLOTS};
use super::text::{stuck, unstick, Vocab, TICK};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// `text` has its space before; times in seconds from the start of the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub from: f32,
    pub to: f32,
}

/// Samples of a window, and of a stretch that is loud or not.
const WINDOW: usize = 30 * RATE;
const BLOCK: usize = RATE / 50;
/// Silence put before each window: a word right at the start is not heard.
const LEAD: usize = RATE / 2;

pub struct Listener {
    net: Net,
    vocab: Vocab,
    mel: Mel,
}

/// What came out of a window.
#[derive(Clone, Debug, Default)]
struct Said {
    tokens: Vec<u32>,
    /// Mean of the logarithm of each choice's probability.
    sure: f32,
    /// How likely it is that nobody talks.
    nothing: f32,
}

#[derive(Debug, PartialEq)]
pub enum Failed {
    Stopped,
    Because(String),
}
impl From<Stopped> for Failed {
    fn from(_: Stopped) -> Self {
        Failed::Stopped
    }
}
impl From<String> for Failed {
    fn from(e: String) -> Self {
        Failed::Because(e)
    }
}

impl Listener {
    pub fn new(mut file: File) -> Result<Listener, String> {
        let net = Net::new(&mut file)?;
        let mel = Mel::new(file.sizes.bands, std::mem::take(&mut file.filters));
        Ok(Listener { vocab: Vocab::new(std::mem::take(&mut file.words), net.marks), net, mel })
    }

    /// All the words in `sound`. `language`: one of `tongues`, or anything else
    /// to find out. `english`: said in it, whatever they talk. `heard` gets the
    /// seconds done.
    pub fn listen(&mut self, pool: &Pool, sound: &mut Sound, language: &str, english: bool, heard: &dyn Fn(f32), stop: &AtomicBool) -> Result<Vec<Word>, Failed> {
        let mut words: Vec<Word> = Vec::new();
        let mut lang = self.vocab.language(language);
        let mut mem = self.net.memory();
        let mut at = 0;
        loop {
            if stop.load(Relaxed) {
                return Err(Failed::Stopped);
            }
            heard(at as f32 / RATE as f32);
            let (all, back) = sound.window(at, WINDOW - LEAD)?;
            let all = &all[back..];
            if all.len() < RATE / 10 {
                return Ok(words);
            }
            let mut loud = loud(all);
            let Some(first) = loud.iter().position(|l| *l) else {
                at += all.len();
                continue;
            };
            // From a bit before somebody talks.
            let quiet = (first * BLOCK).saturating_sub(RATE / 4);
            if quiet > RATE / 2 {
                at += quiet;
                continue;
            }
            // Up to a pause, if there is more after it.
            let cut = if all.len() < WINDOW - LEAD { None } else { pause(&loud) };
            let have = cut.map_or(all.len(), |c| c * BLOCK);
            let more = cut.is_none() && all.len() == WINDOW - LEAD;
            loud.truncate(have.div_ceil(BLOCK));
            loud.splice(0..0, [false; LEAD / BLOCK]);
            let heard: Vec<f32> = std::iter::repeat_n(0.0, LEAD).chain(all[..have].iter().copied()).collect();
            let mel = self.mel.window(pool, &heard, 0);
            drop(heard);
            let ears = self.net.hear(pool, &mel, stop)?;
            drop(mel);
            let lang = match lang {
                Some(l) => l,
                None => *lang.insert(self.language(pool, &ears, &mut mem)),
            };
            let marks = &self.vocab.marks;
            // What is in English already is only written down.
            let task = if english && lang != marks.lang { marks.translate } else { marks.transcribe };
            let start = [marks.start, lang, task];
            let said = self.best(pool, &ears, &mut mem, &start, stop)?;
            if self.nobody(&said) {
                at += have;
                continue;
            }
            let (text, upto) = pieces(&self.vocab, &said.tokens, more);
            let frames = (LEAD + have).min(upto.map_or(usize::MAX, |t| (t * RATE as f32) as usize + RATE));
            let mut new = self.moments(pool, &ears, &mut mem, &start, &text, frames);
            neat(&mut new, &loud);
            let end = new.last().map_or(0, |w| ((w.to * RATE as f32) as usize).saturating_sub(LEAD)).min(have);
            // Something is still said after the last word: the next window has
            // that phrase, from the pause before it. From its middle the
            // model loses the rest.
            let next = if upto.is_some() && end > RATE && (more || said_after(&loud, (LEAD + end) / BLOCK)) {
                pause(&loud[LEAD / BLOCK..(LEAD + end) / BLOCK]).map_or(end, |b| b * BLOCK)
            } else {
                have
            };
            new.retain(|w| w.from * (RATE as f32) < (LEAD + next) as f32);
            let off = at as f32 / RATE as f32 - LEAD as f32 / RATE as f32;
            // Said over silence: it is the model's, not the speaker's.
            new.retain(|w| {
                let (a, b) = (block(w.from), block(w.to));
                loud.iter().skip(a.saturating_sub(10)).take(b.saturating_sub(a) + 20).any(|l| *l)
            });
            words.extend(new.into_iter().map(|w| Word { from: (w.from + off).max(0.0), to: (w.to + off).max(0.0), ..w }));
            at += next;
        }
    }

    /// The language they talk. Spanish or English, unless it is clearly another.
    fn language(&self, pool: &Pool, ears: &Heard, mem: &mut Memory) -> u32 {
        let m = self.vocab.marks;
        let mut next = Vec::new();
        self.net.step(pool, ears, mem, &[Row { token: m.start, at: 0, slot: 0, path: &[] }], Some(&mut next), None);
        let all = &mut next[m.lang as usize..(m.lang + m.langs) as usize];
        softmax(all);
        let top = |it: &mut dyn Iterator<Item = u32>| it.max_by(|a, b| all[*a as usize].total_cmp(&all[*b as usize])).unwrap_or(0);
        let (ours, any) = (top(&mut super::tongues::TONGUES[..2].iter().map(|t| t.index)), top(&mut (0..m.langs)));
        m.lang + if all[any as usize] > 0.6 { any } else { ours }
    }

    /// It wrote something because it always does: noise and music give a few
    /// polite words it is not sure of, or the credits of its lessons.
    fn nobody(&self, said: &Said) -> bool {
        let text: Vec<u8> = said.tokens.iter().filter(|t| self.vocab.is_text(**t)).flat_map(|t| self.vocab.bytes(*t)).copied().collect();
        let text = String::from_utf8_lossy(&text).to_lowercase();
        let few = text.split_whitespace().count() <= 5;
        text.trim().is_empty() || text.contains("amara.org") || said.sure < -1.0 && (few || said.nothing > 0.3)
    }

    /// The best of the text; tried again with some chance in it when the
    /// model is lost.
    fn best(&self, pool: &Pool, ears: &Heard, mem: &mut Memory, start: &[u32], stop: &AtomicBool) -> Result<Said, Stopped> {
        let mut best: Option<Said> = None;
        for heat in [0.0, 0.4, 0.8] {
            let said = self.write(pool, ears, mem, start, heat, stop)?;
            let lost = stuck(&said.tokens);
            if !lost && (said.sure >= -1.0 || said.nothing > 0.6) {
                return Ok(said);
            }
            let better = |b: &Said| match (lost, stuck(&b.tokens)) {
                (false, true) => true,
                (true, false) => false,
                _ => said.sure > b.sure,
            };
            if best.as_ref().is_none_or(better) {
                best = Some(said);
            }
        }
        let mut said = best.unwrap_or_default();
        if stuck(&said.tokens) {
            said.tokens = unstick(&said.tokens).to_vec();
        }
        Ok(said)
    }

    /// Several texts side by side, the most likely ones so far (one by
    /// chance, with some `heat`).
    fn write(&self, pool: &Pool, ears: &Heard, mem: &mut Memory, start: &[u32], heat: f32, stop: &AtomicBool) -> Result<Said, Stopped> {
        struct Try {
            tokens: Vec<u32>,
            sum: f32,
            /// Slot of each token, the beginning's too.
            path: Vec<u8>,
        }
        let (vocab, n) = (self.net.sizes.vocab, if heat > 0.0 { 1 } else { SLOTS });
        let most = self.net.sizes.text_ctx / 2 - start.len();
        let mut next = Vec::new();
        let zeros = vec![0u8; start.len()];
        let rows: Vec<Row> = start.iter().enumerate().map(|(i, t)| Row { token: *t, at: i, slot: 0, path: &zeros[..i] }).collect();
        self.net.step(pool, ears, mem, &rows, Some(&mut next), None);
        let nothing = {
            let first = &mut next[..vocab];
            softmax(first);
            first[self.vocab.marks.nothing as usize]
        };
        next.drain(..vocab * (start.len() - 1));
        let mut going = vec![Try { tokens: vec![], sum: 0.0, path: zeros }];
        let mut done: Vec<(Vec<u32>, f32)> = Vec::new();
        let mut seed = 0x9e37_79b9u32;
        for step in 0..most {
            if stop.load(Relaxed) {
                return Err(Stopped);
            }
            let found: Vec<std::sync::Mutex<Vec<(f32, u32)>>> = going.iter().map(|_| Default::default()).collect();
            let chance = {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 8) as f32 / (1 << 24) as f32
            };
            let all = super::math::Shares::new(&mut next);
            pool.run(going.len(), |i| {
                // SAFETY: a text's own row.
                let next = unsafe { all.part(i * vocab, vocab) };
                let picked = self.pick(&going[i].tokens, next, n + 1, heat, chance);
                *found[i].lock().unwrap_or_else(|e| e.into_inner()) = picked;
            });
            let mut cands: Vec<(f32, usize, u32)> = Vec::new();
            for (i, f) in found.into_iter().enumerate() {
                let f = f.into_inner().unwrap_or_else(|e| e.into_inner());
                cands.extend(f.into_iter().map(|(p, t)| (going[i].sum + p, i, t)));
            }
            cands.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut on: Vec<Try> = Vec::new();
            for (sum, i, t) in cands {
                let from = &going[i];
                if t == self.vocab.marks.end {
                    if done.len() < n {
                        done.push((from.tokens.clone(), sum / (from.tokens.len() + 1) as f32));
                    }
                    continue;
                }
                let mut tokens = from.tokens.clone();
                tokens.push(t);
                let mut path = from.path.clone();
                path.push(on.len() as u8);
                on.push(Try { tokens, sum, path });
                if on.len() == n {
                    break;
                }
            }
            going = on;
            if done.len() >= n || going.is_empty() || step + 1 == most {
                break;
            }
            let rows: Vec<Row> = going
                .iter()
                .enumerate()
                .map(|(slot, g)| {
                    let at = start.len() + step;
                    Row { token: g.tokens[step], at, slot, path: &g.path[..at] }
                })
                .collect();
            self.net.step(pool, ears, mem, &rows, Some(&mut next), None);
        }
        // Without an end: too long for a window.
        if done.is_empty() {
            done.extend(going.into_iter().map(|g| {
                let n = g.tokens.len().max(1) as f32;
                (g.tokens, g.sum / n)
            }));
        }
        let (tokens, sure) = done.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
        Ok(Said { tokens, sure, nothing })
    }

    /// The `n` most likely after `said` with the logarithm of their
    /// probability, or one by `chance`.
    fn pick(&self, said: &[u32], next: &mut [f32], n: usize, heat: f32, chance: f32) -> Vec<(f32, u32)> {
        self.vocab.rule(said, next);
        softmax(next);
        let times = self.vocab.marks.times as usize;
        let (text, time) = (next[..times].iter().copied().fold(0.0, f32::max), next[times..].iter().sum::<f32>());
        // Any moment is likelier than the best word: a moment, then.
        let mut whole = 1.0;
        if time > text {
            next[..times].fill(0.0);
            whole = time;
        }
        let mut top: Vec<(f32, u32)> = Vec::with_capacity(n + 1);
        if heat > 0.0 {
            let mut left = chance * next.iter().map(|p| (p / whole).powf(1.0 / heat)).sum::<f32>();
            for (t, p) in next.iter().enumerate().filter(|(_, p)| **p > 0.0) {
                left -= (p / whole).powf(1.0 / heat);
                top = vec![(*p, t as u32)];
                if left <= 0.0 {
                    break;
                }
            }
        } else {
            let mut least = 0.0;
            for (t, p) in next.iter().enumerate() {
                if *p > least {
                    let at = top.partition_point(|x| x.0 >= *p);
                    top.insert(at, (*p, t as u32));
                    if top.len() > n {
                        top.pop();
                    }
                    if top.len() == n {
                        least = top[n - 1].0;
                    }
                }
            }
        }
        top.into_iter().map(|(p, t)| ((p / whole).ln(), t)).collect()
    }

    /// When each word was said, from what the decoder looked at while it
    /// wrote it. Seconds in the window.
    fn moments(&self, pool: &Pool, ears: &Heard, mem: &mut Memory, start: &[u32], text: &[u32], have: usize) -> Vec<Word> {
        let m = self.vocab.marks;
        let room = self.net.sizes.text_ctx - start.len() - 2;
        let text = &text[..text.len().min(room)];
        if text.is_empty() {
            return vec![];
        }
        let tokens: Vec<u32> = start.iter().copied().chain([m.no_times]).chain(text.iter().copied()).chain([m.end]).collect();
        let zeros = vec![0u8; tokens.len()];
        let rows: Vec<Row> = tokens.iter().enumerate().map(|(i, t)| Row { token: *t, at: i, slot: 0, path: &zeros[..i] }).collect();
        let mut look = Look { heads: self.net.followers(), scores: vec![] };
        self.net.step(pool, ears, mem, &rows, None, Some(&mut look));
        let (n, wide) = (tokens.len(), self.net.sizes.audio_ctx);
        let frames = have.div_ceil(2 * HOP).clamp(1, wide);
        // Each head's rows, made comparable, and all of them together.
        let mut all = vec![0.0f32; n * frames];
        for head in look.scores.chunks_exact(n * wide) {
            let mut w = vec![0.0f32; n * frames];
            for (row, w) in head.chunks_exact(wide).zip(w.chunks_exact_mut(frames)) {
                median(&row[..frames], w);
                softmax(w);
            }
            for f in 0..frames {
                let col = || w[f..].iter().step_by(frames);
                let mean = col().sum::<f32>() / n as f32;
                let var = col().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n as f32;
                let by = 1.0 / var.sqrt().max(1e-12);
                for r in 0..n {
                    all[r * frames + f] += (w[r * frames + f] - mean) * by;
                }
            }
        }
        // The row of a token is where it looked to write the next one.
        let starts = path(&all[start.len() * frames..(n - 1) * frames], frames);
        let when = |i: usize| starts[i] as f32 * TICK;
        self.vocab.split(text).into_iter().map(|(text, r)| Word { text, from: when(r.start), to: when(r.end) }).collect()
    }
}

/// The text of a window without its moments. If the last phrase was left open,
/// for the next window, only what is before it and when that ends. It is open
/// when there is `more` sound without a pause, or when the model wrote its
/// beginning and nothing else.
fn pieces(vocab: &Vocab, tokens: &[u32], more: bool) -> (Vec<u32>, Option<f32>) {
    let time = |i: usize| vocab.is_time(tokens[i]);
    let n = tokens.len();
    let ends = n >= 2 && time(n - 1) && !time(n - 2);
    let cut = (2..n).rev().find(|i| time(*i) && time(i - 1)).filter(|i| *i == n - 1 || more && !ends);
    let text = tokens[..cut.unwrap_or(n)].iter().copied().filter(|t| vocab.is_text(*t)).collect();
    (text, cut.map(|i| (tokens[i - 1] - vocab.marks.times) as f32 * TICK))
}

/// The middle one of each seven.
fn median(x: &[f32], to: &mut [f32]) {
    let n = x.len() as isize;
    for (i, t) in to.iter_mut().enumerate() {
        let mut w = [0.0f32; 7];
        for (k, w) in w.iter_mut().enumerate() {
            // Mirrored past the ends.
            let mut at = i as isize + k as isize - 3;
            if at < 0 {
                at = -at;
            }
            if at >= n {
                at = 2 * n - 2 - at;
            }
            *w = x[at.clamp(0, n - 1) as usize];
        }
        w.sort_unstable_by(f32::total_cmp);
        *t = w[3];
    }
}

/// The way through a table (rows × `wide`) that adds up to the most, from its
/// first corner to its last, one row or one column at a time: the column
/// where each row starts.
fn path(x: &[f32], wide: usize) -> Vec<usize> {
    let rows = x.len() / wide;
    let mut sum = vec![f32::NEG_INFINITY; wide + 1];
    sum[0] = 0.0;
    // 0 both, 1 the row, 2 the column.
    let mut from = vec![0u8; rows * wide];
    for r in 0..rows {
        let mut left = f32::NEG_INFINITY;
        let mut corner = sum[0];
        for c in 0..wide {
            let up = sum[c + 1];
            let (best, way) = if corner > up && corner > left {
                (corner, 0)
            } else if up > corner && up > left {
                (up, 1)
            } else {
                (left, 2)
            };
            corner = up;
            left = best + x[r * wide + c];
            sum[c + 1] = left;
            from[r * wide + c] = way;
        }
        sum[0] = f32::NEG_INFINITY;
    }
    let mut starts = vec![0; rows];
    let (mut r, mut c) = (rows - 1, wide - 1);
    loop {
        starts[r] = c;
        match from[r * wide + c] {
            _ if r == 0 && c == 0 => return starts,
            0 if r > 0 && c > 0 => (r, c) = (r - 1, c - 1),
            1 if r > 0 => r -= 1,
            _ if c > 0 => c -= 1,
            _ => r -= 1,
        }
    }
}

/// Where to cut a window: in the middle of a long silence, better near its
/// end. None if they don't stop in its second half.
fn pause(loud: &[bool]) -> Option<usize> {
    let half = loud.len() / 2;
    let mut best: Option<(f32, usize)> = None;
    let mut from = half;
    for i in half..=loud.len() {
        if i < loud.len() && !loud[i] {
            continue;
        }
        let n = i - from;
        // 0.16 s; past 0.8 s it is not a better one.
        if n >= 8 {
            let worth = n.min(40) as f32 * (0.5 + 0.5 * (from - half) as f32 / half as f32);
            if best.is_none_or(|(w, _)| worth > w) {
                best = Some((worth, from + n / 2));
            }
        }
        from = i + 1;
    }
    best.map(|b| b.1)
}

/// A word or more (0.3 s of sound) from there on.
fn said_after(loud: &[bool], from: usize) -> bool {
    loud.iter().skip(from).filter(|l| **l).count() >= 15
}

fn block(at: f32) -> usize {
    (at * RATE as f32) as usize / BLOCK
}

/// Which 20 ms of it are louder than the room.
fn loud(x: &[f32]) -> Vec<bool> {
    // Without the lows: a fan or a table that shakes is not a voice.
    let mut last = x.first().copied().unwrap_or(0.0);
    let mut power = |b: &[f32]| {
        let all = b.iter().map(|v| {
            let d = v - 0.97 * std::mem::replace(&mut last, *v);
            d * d
        });
        all.sum::<f32>() / b.len() as f32
    };
    let power: Vec<f32> = x.chunks(BLOCK).map(&mut power).collect();
    let mut sorted = power.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    // Twice the level of the quiet parts: somebody who talks makes them, even
    // without a pause. A second or two can be only voice.
    let over = (sorted.get(sorted.len() / 10).copied().unwrap_or(0.0) * 4.0).max(1e-7);
    let over = if x.len() < 2 * RATE { over.min(1e-4) } else { over };
    power.iter().map(|p| *p > over).collect()
}

/// The way through the table gives the silence between two words to one of
/// them, and sometimes the beginning of the next one with it. The silence is
/// neither's, and what is past it is the neighbour's.
fn neat(words: &mut [Word], loud: &[bool]) {
    let time = |b: usize| (b * BLOCK) as f32 / RATE as f32;
    // A click is not a sound, nor a gap in a letter a silence.
    let loud: Vec<bool> = (0..loud.len()).map(|i| loud[i.saturating_sub(1)..(i + 2).min(loud.len())].iter().filter(|l| **l).count() >= 2).collect();
    let mut each: Vec<f32> = words.iter().map(|w| w.to - w.from).filter(|d| *d > 0.0).collect();
    each.sort_unstable_by(f32::total_cmp);
    let usual = each.get(each.len() / 2).copied().unwrap_or(0.3).min(0.7);
    let long = (usual * 2.0).max(0.3);
    let ends = |w: &Word| w.text.ends_with(['.', '!', '?', '。', '！', '？']);
    for i in 0..words.len() {
        let (a, b) = (block(words[i].from), block(words[i].to).min(loud.len()));
        // The longest silence in it, of 0.1 s or more.
        let (mut gap, mut from) = (0..0, a);
        for at in a..b {
            if loud[at] {
                from = at + 1;
            } else if at + 1 - from > gap.len() {
                gap = from..at + 1;
            }
        }
        if gap.len() >= 5 && gap.len() < b - a {
            let count = |r: std::ops::Range<usize>| loud[r].iter().filter(|l| **l).count();
            let (before, past) = (count(a..gap.start), count(gap.end..b));
            // A comma keeps the silence behind it; the others, the one before.
            let stops = !words[i].text.ends_with(char::is_alphanumeric);
            if if stops { before * 3 >= past } else { before > past * 3 } {
                words[i].to = time(gap.start);
                if let Some(next) = words.get_mut(i + 1).filter(|_| gap.end < b) {
                    next.from = time(gap.end);
                }
            } else {
                words[i].from = time(gap.end);
                if i > 0 && gap.start > a {
                    words[i - 1].to = time(gap.start);
                }
            }
        }
        // Loud all along (music, a fan).
        let after = i == 0 || ends(&words[i - 1]);
        let w = &mut words[i];
        if w.to - w.from > long {
            if ends(w) {
                w.to = w.from + long;
            } else if after {
                w.from = w.to - long;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_through_a_table() {
        // Each row lights up in its columns, and costs in the others.
        let x = [
            [9.0, 9.0, -1.0, -1.0, -1.0, -1.0],
            [-1.0, -1.0, 9.0, -1.0, -1.0, -1.0],
            [-1.0, -1.0, -1.0, 9.0, 9.0, 9.0f32],
        ];
        assert_eq!(path(&x.concat(), 6), [0, 2, 3]);
        assert_eq!(path(&[1.0], 1), [0]);
        // More words than moments: some take none.
        assert_eq!(path(&[0.0; 5], 1), [0; 5]);
    }

    #[test]
    fn a_phrase_left_open_is_for_the_next_window() {
        let v = Vocab::new(vec![], super::super::model::Marks::of(51_865).unwrap());
        let t = |i: u32| v.marks.times + i;
        // Two phrases, with their ends; the second without it; only its
        // beginning.
        let (whole, cut, open) = ([t(0), 1, 2, t(50), t(50), 3, t(90)], [t(0), 1, 2, t(50), t(50), 3], [t(0), 1, 2, t(50), t(50)]);
        for more in [false, true] {
            assert_eq!(pieces(&v, &whole, more), (vec![1, 2, 3], None));
            assert_eq!(pieces(&v, &open, more), (vec![1, 2], Some(1.0)));
            assert_eq!(pieces(&v, &[t(0), 1, 2], more), (vec![1, 2], None));
            assert_eq!(pieces(&v, &[], more), (vec![], None));
        }
        assert_eq!(pieces(&v, &cut, true), (vec![1, 2], Some(1.0)));
        // Up to a pause there is nothing to wait for.
        assert_eq!(pieces(&v, &cut, false), (vec![1, 2, 3], None));
        let loud: Vec<bool> = (0..100).map(|i| (40..60).contains(&i)).collect();
        assert!(said_after(&loud, 30) && said_after(&loud, 45) && !said_after(&loud, 50) && !said_after(&loud, 200));
    }

    #[test]
    fn the_middle_of_seven() {
        let mut to = [0.0; 9];
        median(&[0.0, 0.0, 0.0, 0.0, 50.0, 0.0, 0.0, 0.0, 0.0], &mut to);
        assert_eq!(to, [0.0; 9]);
        let mut to = [0.0; 2];
        median(&[1.0, 2.0], &mut to);
        assert!(to.iter().all(|v| (1.0..=2.0).contains(v)));
    }

    #[test]
    fn silence_belongs_to_no_word() {
        let w = |t: &str, from: f32, to: f32| Word { text: t.into(), from, to };
        let close = |a: &[Word], b: &[Word]| {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                assert!(a.text == b.text && (a.from - b.from).abs() < 0.021 && (a.to - b.to).abs() < 0.021, "{a:?} {b:?}");
            }
        };
        // Sound from 1.0 to 1.4 and from 3.0 to 3.6.
        let loud: Vec<bool> = (0..200).map(|i| (50..70).contains(&i) || (150..180).contains(&i)).collect();
        let mut words = vec![w(" Hola", 0.0, 1.4), w(" uno", 1.4, 3.3), w(" dos", 3.3, 3.6)];
        neat(&mut words, &loud);
        close(&words, &[w(" Hola", 1.0, 1.4), w(" uno", 3.0, 3.3), w(" dos", 3.3, 3.6)]);
        // One that took the start of the next, and one the end of the one before.
        let mut words = vec![w(" Hola", 1.0, 3.1), w(" uno", 3.1, 3.6)];
        neat(&mut words, &loud);
        close(&words, &[w(" Hola", 1.0, 1.4), w(" uno", 3.0, 3.6)]);
        let mut words = vec![w(" Hola", 1.0, 1.3), w(" uno", 1.3, 3.6)];
        neat(&mut words, &loud);
        close(&words, &[w(" Hola", 1.0, 1.4), w(" uno", 3.0, 3.6)]);
        // The end of the one before, the silence and its own beginning; and
        // with a comma, its own and the beginning of the next.
        let mut words = vec![w(" Hola", 1.0, 1.16), w(" uno", 1.16, 3.1)];
        neat(&mut words, &loud);
        close(&words, &[w(" Hola", 1.0, 1.4), w(" uno", 3.0, 3.1)]);
        let mut words = vec![w(" Hola,", 1.2, 3.3), w(" uno", 3.3, 3.6)];
        neat(&mut words, &loud);
        close(&words, &[w(" Hola,", 1.2, 1.4), w(" uno", 3.0, 3.6)]);
        neat(&mut [], &loud);
    }

    #[test]
    fn a_window_ends_in_a_pause() {
        let with = |quiet: &[std::ops::Range<usize>]| (0..1000).map(|i| !quiet.iter().any(|q| q.contains(&i))).collect::<Vec<_>>();
        assert_eq!(pause(&with(&[])), None);
        // Neither in the first half nor between two syllables.
        assert_eq!(pause(&with(&[100..200, 700..705])), None);
        assert_eq!(pause(&with(&[600..620, 900..920])), Some(910));
        assert_eq!(pause(&with(&[600..640, 900..910])), Some(620));
        assert_eq!(pause(&with(&[980..1000])), Some(990));
    }

    #[test]
    fn what_is_loud() {
        let tone = |n: usize, loud: f32, hz: f32| (0..n).map(move |i| loud * (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin());
        // A steady room, however loud, and one with a hum that comes and goes.
        for level in [0.002, 0.2] {
            assert!(!loud(&tone(3 * RATE, level, 2000.0).collect::<Vec<_>>()).contains(&true), "{level}");
        }
        let mut x: Vec<f32> = tone(3 * RATE, 0.002, 2000.0).collect();
        for (x, hum) in x[RATE..].iter_mut().zip(tone(RATE, 0.02, 30.0)) {
            *x += hum;
        }
        assert!(!loud(&x).contains(&true));
        for (x, voice) in x[RATE / 2..].iter_mut().zip(tone(BLOCK * 5, 0.1, 500.0)) {
            *x += voice;
        }
        let l = loud(&x);
        assert_eq!(l.iter().filter(|l| **l).count(), 5);
        assert!(l[25] && !l[24]);
        assert!(loud(&tone(RATE, 0.2, 500.0).collect::<Vec<_>>()).iter().all(|l| *l), "only voice");
        assert!(!loud(&vec![0.0; RATE]).contains(&true) && loud(&[]).is_empty());
    }
}
