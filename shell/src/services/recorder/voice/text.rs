//! Tokens to text, and which ones may come next.

use super::model::{Marks, TIMES};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub struct Vocab {
    words: Vec<Vec<u8>>,
    pub marks: Marks,
    /// Never written: what is not speech (notes, brackets) and the marks that
    /// only come at the beginning.
    banned: Vec<u32>,
    space: Option<u32>,
}

/// One of the moments the model says is this long.
pub const TICK: f32 = 0.02;
/// The first words start in the first second of the window.
const FIRST: u32 = 50;

impl Vocab {
    pub fn new(words: Vec<Vec<u8>>, marks: Marks) -> Vocab {
        let ids: HashMap<&[u8], u32> = words.iter().enumerate().map(|(i, w)| (w.as_slice(), i as u32)).collect();
        let mut banned: HashSet<u32> = HashSet::new();
        let symbols = "\" # ( ) * + / : ; < = > @ [ \\ ] ^ _ ` { | } ~ 「 」 『 』 << >> <<< >>> -- --- -( -[ (' (\" (( )) ((( ))) [[ ]] {{ }} ♪♪ ♪♪♪ ♩ ♪ ♫ ♬ ♭ ♮ ♯";
        for s in symbols.split(' ') {
            banned.extend([ids.get(s.as_bytes()), ids.get(format!(" {s}").as_bytes())].into_iter().flatten());
        }
        // Dialogue dashes, quotes, and the two bytes every note starts with.
        for s in [&b" -"[..], b" '", b"\xe2\x99", b" \xe2\x99"] {
            banned.extend(ids.get(s));
        }
        banned.extend((marks.start..marks.times).filter(|t| *t != marks.end));
        let space = ids.get(&b" "[..]).copied();
        let mut banned: Vec<u32> = banned.into_iter().collect();
        banned.sort_unstable();
        Vocab { words, marks, banned, space }
    }

    pub fn is_text(&self, t: u32) -> bool {
        t < self.marks.end
    }
    pub fn is_time(&self, t: u32) -> bool {
        t >= self.marks.times
    }

    pub fn bytes(&self, t: u32) -> &[u8] {
        self.words.get(t as usize).map_or(&[], Vec::as_slice)
    }

    /// The words in `tokens`, each with its space before and the tokens it
    /// is made of. A letter can be split in two tokens.
    pub fn split(&self, tokens: &[u32]) -> Vec<(String, Range<usize>)> {
        let mut to: Vec<(Vec<u8>, Range<usize>)> = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            let b = self.bytes(*t);
            let whole = to.last().is_none_or(|(w, _)| std::str::from_utf8(w).is_ok());
            // Chinese and Japanese have no spaces.
            let alone = std::str::from_utf8(b).ok().and_then(|s| s.chars().next()).is_some_and(|c| c >= '\u{2e80}' && c.is_alphanumeric());
            match to.last_mut() {
                Some((w, r)) if !(whole && (b.starts_with(b" ") || alone)) => {
                    w.extend(b);
                    r.end = i + 1;
                }
                _ => to.push((b.to_vec(), i..i + 1)),
            }
        }
        to.into_iter().map(|(w, r)| (String::from_utf8_lossy(&w).into_owned(), r)).collect()
    }

    /// Takes out of `next` what can't come after `said` (what this window
    /// has so far, without its beginning).
    pub fn rule(&self, said: &[u32], next: &mut [f32]) {
        const NO: f32 = f32::NEG_INFINITY;
        let (end, times) = (self.marks.end as usize, self.marks.times as usize);
        for t in &self.banned {
            next[*t as usize] = NO;
        }
        // Moments come in pairs, end and start, but for the first one.
        let last = said.last().is_some_and(|t| self.is_time(*t));
        let before = said.len() < 2 || self.is_time(said[said.len() - 2]);
        if last && before {
            next[times..].fill(NO);
        } else if last {
            next[..end].fill(NO);
        }
        // And never go back.
        if let Some(t) = said.iter().rev().find(|t| self.is_time(**t)) {
            let from = *t as usize + usize::from(!last || before);
            next[times..from.clamp(times, times + TIMES as usize)].fill(NO);
        }
        if said.is_empty() {
            next[..times].fill(NO);
            next[times + FIRST as usize + 1..].fill(NO);
        } else if said.len() == 1 {
            // Not a window with nothing in it.
            next[end] = NO;
            if let Some(s) = self.space {
                next[s as usize] = NO;
            }
        }
    }

    pub fn language(&self, code: &str) -> Option<u32> {
        super::tongues::named(code).map(|t| self.marks.lang + t.index)
    }
}

/// The same few words over and over: the model lost the thread.
pub fn stuck(tokens: &[u32]) -> bool {
    tokens.len() >= 24 && {
        let all = tokens.windows(3).count();
        let few: HashSet<&[u32]> = tokens.windows(3).collect();
        few.len() * 5 < all * 2
    }
}

/// `tokens` until they start to repeat.
pub fn unstick(tokens: &[u32]) -> &[u32] {
    let mut seen: HashMap<&[u32], u32> = HashMap::new();
    for (i, w) in tokens.windows(3).enumerate() {
        let n = seen.entry(w).or_default();
        *n += 1;
        if *n == 3 {
            return &tokens[..i];
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocab(words: &[&[u8]]) -> Vocab {
        Vocab::new(words.iter().map(|w| w.to_vec()).collect(), Marks::of(51_865).unwrap())
    }

    #[test]
    fn tokens_become_words() {
        let v = vocab(&[b" \xc2\xbf", b"Qu", b"\xc3", b"\xa9", b" tal", b"?", b" ma", "漢".as_bytes(), "字".as_bytes(), b"\xff"]);
        let words = |t: &[u32]| v.split(t).into_iter().map(|(w, r)| (w, r.start, r.end)).collect::<Vec<_>>();
        let w = |s: &str, a, b| (s.to_string(), a, b);
        assert_eq!(words(&[0, 1, 2, 3, 4, 5]), [w(" ¿Qué", 0, 4), w(" tal?", 4, 6)]);
        // The space is not a cut in the middle of a letter.
        assert_eq!(words(&[2, 4]).len(), 1);
        assert_eq!(words(&[7, 8]), [w("漢", 0, 1), w("字", 1, 2)]);
        assert_eq!(words(&[9, 60_000]), [w("\u{fffd}", 0, 2)]);
        assert!(words(&[]).is_empty());
    }

    #[test]
    fn what_can_come_next() {
        let v = vocab(&[b" hola", b"[", b" \xe2\x99\xaa", b" ", b"."]);
        let m = v.marks;
        let after = |said: &[u32]| {
            let mut next = vec![0.0f32; 51_865];
            v.rule(said, &mut next);
            move |t: u32| next[t as usize] == 0.0
        };
        let t = |i: u32| m.times + i;
        // First a moment, in the first second.
        let ok = after(&[]);
        assert!(ok(t(0)) && ok(t(50)) && !ok(t(51)) && !ok(0) && !ok(m.end));
        // Then text that says something.
        let ok = after(&[t(3)]);
        assert!(ok(0) && ok(4) && !ok(1) && !ok(2) && !ok(3) && !ok(m.end) && !ok(t(9)) && !ok(m.no_times) && !ok(m.start) && !ok(m.nothing));
        // Text goes on, or ends at a later moment.
        let ok = after(&[t(3), 0]);
        assert!(ok(0) && ok(m.end) && ok(t(4)) && !ok(t(3)) && !ok(t(1)));
        // After the end of a phrase, the start of the next (the same moment) or nothing.
        let ok = after(&[t(3), 0, t(80)]);
        assert!(!ok(0) && ok(m.end) && ok(t(80)) && !ok(t(79)) && ok(t(1500)));
        let ok = after(&[t(3), 0, t(80), t(80)]);
        assert!(ok(0) && !ok(t(90)));
        let ok = after(&[t(3), 0, t(1500)]);
        assert!(ok(t(1500)) && ok(m.end));
    }

    #[test]
    fn a_loop_is_seen_and_cut() {
        let fine: Vec<u32> = (0..60).collect();
        assert!(!stuck(&fine) && !stuck(&[7; 8]));
        assert_eq!(unstick(&fine), fine);
        let lost: Vec<u32> = (0..10).chain((0..90).map(|i| 100 + i % 4)).collect();
        assert!(stuck(&lost));
        assert_eq!(unstick(&lost).len(), 18);
    }
}
