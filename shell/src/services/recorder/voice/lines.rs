//! Words with their moments to captions: at most two rows of 42 letters, cut
//! where the speaker stops.

use super::decode::Word;
use crate::services::recorder::project::Line;

/// Letters of a row.
const WIDE: usize = 42;
/// A silence that always cuts, seconds.
const STOP: f32 = 0.8;
/// A caption is not longer than this, nor shorter if there is room.
const LONG: f32 = 6.5;
const SHORT: f32 = 1.0;
/// It stays a bit after the last word, and until the next one if that is near.
const STAY: f32 = 0.3;
const NEAR: f32 = 0.25;

/// `len`: of the clip, ms (0: not known).
pub fn lines(words: &[Word], clip: u32, len: u64) -> Vec<Line> {
    let words: Vec<&Word> = words.iter().filter(|w| !w.text.trim().is_empty()).collect();
    let mut cuts = vec![0];
    for i in 1..=words.len() {
        if i == words.len() || words[i].from - words[i - 1].to >= STOP {
            let from = *cuts.last().unwrap_or(&0);
            cuts.extend(split(&words[from..i]).into_iter().map(|c| c + from));
        }
    }
    let ms = |s: f32| (s.max(0.0) * 1000.0).round() as u64;
    let mut to: Vec<Line> = Vec::new();
    for (n, c) in cuts.windows(2).enumerate() {
        let part = &words[c[0]..c[1]];
        let next = cuts.get(n + 2).map(|_| words[c[1]].from);
        let from = part[0].from;
        let end = part[part.len() - 1].to;
        let mut until = (end + STAY).max(from + SHORT);
        if let Some(next) = next {
            if next - until < NEAR {
                until = next;
            }
        }
        // Never over the one before, whatever the moments say.
        let at = ms(from).max(to.last().map_or(0, |l| l.at + l.len));
        let mut until = ms(until);
        if len > 0 {
            until = until.min(len);
        }
        if until > at {
            to.push(Line { clip, at, len: until - at, text: fold(part).0, words: moments(part, at), ..Line::default() });
        }
    }
    to
}

/// When each word is said, ms from `at`. What has no space before it is a
/// piece of the word it follows.
fn moments(words: &[&Word], at: u64) -> Vec<[i32; 2]> {
    let ms = |s: f32| (s * 1000.0).round() as i32 - at as i32;
    let mut to: Vec<[i32; 2]> = Vec::with_capacity(words.len());
    for w in words {
        match to.last_mut() {
            Some(last) if !w.text.starts_with(char::is_whitespace) => last[1] = ms(w.to),
            _ => to.push([ms(w.from), ms(w.to)]),
        }
    }
    to
}

/// Words that lean on the next one, and the ones that start a phrase.
const SMALL: &[&str] = &[
    "a", "al", "con", "de", "del", "el", "en", "la", "las", "lo", "los", "mi", "para", "por", "se", "sin", "su", "sus", "tu", "un", "una", "an",
    "are", "as", "at", "for", "from", "i", "in", "is", "it", "my", "of", "on", "our", "the", "their", "this", "to", "we", "will", "with", "you", "your",
];
const JOINS: &[&str] = &[
    "y", "e", "o", "u", "ni", "pero", "porque", "que", "cuando", "donde", "mientras", "si", "and", "or", "but", "because", "so", "that", "when", "where",
    "while", "which", "if", "then",
];
fn is(w: &str, of: &[&str]) -> bool {
    of.contains(&w.trim().trim_start_matches(['¿', '¡']).to_lowercase().as_str())
}
fn leans(w: &str) -> bool {
    is(w, SMALL) || is(w, JOINS)
}
fn ends(w: &str) -> bool {
    w.ends_with(['.', '?', '!', '…', '。', '？', '！'])
}
fn halts(w: &str) -> bool {
    w.ends_with([',', ';', ':', '—', '、', '，'])
}

/// How bad it is to stop between these two.
fn worth(w: &Word, next: &Word) -> f32 {
    if ends(&w.text) {
        return 0.0;
    }
    if halts(&w.text) {
        return 0.4;
    }
    let by = (1.6 - (next.from - w.to).max(0.0) * 3.0).max(0.8);
    if leans(&w.text) {
        by + 0.8
    } else if is(&next.text, JOINS) {
        // "… | y cada una".
        by - 0.6
    } else if is(&next.text, SMALL) {
        // "… | de trabajo".
        by - 0.3
    } else {
        by
    }
}

/// Where each caption ends, for the least bad of all the ways.
fn split(words: &[&Word]) -> Vec<usize> {
    let n = words.len();
    let mut best = vec![(f32::INFINITY, 0); n + 1];
    best[0].0 = 0.0;
    for to in 1..=n {
        for from in (0..to).rev() {
            let part = &words[from..to];
            let (text, fits) = fold(part);
            // One word can be longer than a row.
            if !fits && part.len() > 1 {
                break;
            }
            let time = part[part.len() - 1].to - part[0].from;
            if time > LONG && part.len() > 1 {
                break;
            }
            let letters = text.chars().count() as f32;
            let mut cost = 1.0 + (28.0 - letters).max(0.0) * 0.05 + (SHORT - time).max(0.0);
            // Two sentences in one only if both are short.
            cost += part[..part.len() - 1].iter().filter(|w| ends(&w.text)).count() as f32 * (0.3 + letters / 60.0);
            if to < n {
                cost += worth(words[to - 1], words[to]);
            }
            let sum = best[from].0 + cost;
            if sum < best[to].0 {
                best[to] = (sum, from);
            }
        }
    }
    let mut cuts = vec![];
    let mut at = n;
    while at > 0 {
        cuts.push(at);
        at = best[at].1;
    }
    cuts.reverse();
    cuts
}

/// How long it is: a letter of Chinese, Japanese or Korean is as wide as two.
fn letters(s: &str) -> usize {
    s.chars().map(|c| if matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}') { 2 } else { 1 }).sum()
}

/// The text in one row, or in two about as long as each other; and whether
/// they fit.
fn fold(words: &[&Word]) -> (String, bool) {
    let one: String = words.iter().map(|w| w.text.as_str()).collect();
    let one = one.trim();
    if letters(one) <= WIDE {
        return (one.to_owned(), true);
    }
    let mut best: Option<(f32, String)> = None;
    for i in 1..words.len() {
        let row = |w: &[&Word]| w.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_owned();
        let (a, b) = (row(&words[..i]), row(&words[i..]));
        let (la, lb) = (letters(&a), letters(&b));
        if la > WIDE || lb > WIDE {
            continue;
        }
        let cost = la.abs_diff(lb) as f32 / 10.0 + worth(words[i - 1], words[i]);
        if best.as_ref().is_none_or(|(c, _)| cost < *c) {
            best = Some((cost, format!("{a}\n{b}")));
        }
    }
    best.map_or_else(|| (one.to_owned(), false), |(_, t)| (t, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is a second of silence; each word takes 0.3 s.
    fn said(text: &str) -> Vec<Word> {
        let mut at = 0.5;
        text.split(' ')
            .filter_map(|w| {
                if w == "|" {
                    at += 1.0;
                    return None;
                }
                at += 0.3;
                Some(Word { text: format!(" {w}"), from: at - 0.3, to: at })
            })
            .collect()
    }
    fn texts(l: &[Line]) -> Vec<&str> {
        l.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_wide_letter_counts_as_two() {
        assert_eq!((letters("hola"), letters("漢字かな"), letters("한국"), letters("ไทย")), (4, 8, 4, 3));
        // Without spaces, one word each letter.
        let words: Vec<Word> = (0..60).map(|i| Word { text: "漢".into(), from: i as f32 * 0.1, to: i as f32 * 0.1 + 0.1 }).collect();
        let l = lines(&words, 1, 0);
        assert!(l.iter().flat_map(|l| l.text.split('\n')).all(|r| letters(r) <= WIDE), "{l:?}");
        assert_eq!(l.iter().map(|l| l.text.replace('\n', "").chars().count()).sum::<usize>(), 60);
    }

    #[test]
    fn captions_are_short_and_never_overlap() {
        let long = "Hola, en este video te voy a enseñar cómo configurar la barra de tareas. Primero abrimos los ajustes y buscamos la sección de pantalla, \
            y después cambiamos el tamaño de los iconos y guardamos los cambios que hicimos antes de cerrar la ventana. | ¿Qué pasa cuando conectas otro monitor?";
        let l = lines(&said(long), 7, 0);
        for (i, a) in l.iter().enumerate() {
            let rows: Vec<&str> = a.text.split('\n').collect();
            assert!(rows.len() <= 2 && rows.iter().all(|r| r.chars().count() <= WIDE && *r == r.trim() && !r.is_empty()), "{a:?}");
            assert!(a.clip == 7 && a.len > 0 && a.len <= 7500, "{a:?}");
            assert!(l.get(i + 1).is_none_or(|b| a.at + a.len <= b.at), "{a:?}");
        }
        // Nothing lost.
        assert_eq!(texts(&l).join(" ").replace('\n', " "), long.replace("| ", ""));
        assert_eq!(l.last().map(|l| l.text.as_str()), Some("¿Qué pasa cuando conectas otro monitor?"));
        assert!(texts(&l)[0].ends_with("tareas."), "{l:?}");
    }

    #[test]
    fn a_silence_cuts_and_a_caption_stays_a_bit() {
        let l = lines(&said("Uno dos | tres cuatro"), 0, 0);
        assert_eq!(texts(&l), ["Uno dos", "tres cuatro"]);
        // One second at least; the next starts with its first word.
        assert_eq!((l[0].at, l[0].len, l[1].at, l[1].len), (500, 1000, 2100, 1000));
        // Not past the end of the clip.
        assert_eq!(lines(&said("Uno dos"), 0, 1200)[0].len, 700);
        assert!(lines(&said("Uno dos"), 0, 400).is_empty());
        assert!(lines(&[], 0, 0).is_empty());
        assert!(lines(&[Word { text: " ".into(), from: 0.0, to: 1.0 }], 0, 0).is_empty());
    }

    #[test]
    fn each_word_keeps_its_moment() {
        let l = lines(&said("Uno dos tres | cuatro y una frase bastante más larga que la primera para que tenga dos renglones"), 0, 0);
        assert_eq!(l[0].words, [[0, 300], [300, 600], [600, 900]]);
        for l in &l {
            assert_eq!(l.words.len(), l.text.split_whitespace().count(), "{l:?}");
        }
        assert!(l.iter().any(|l| l.text.contains('\n')));
        // A word that comes in two pieces is one.
        let w = |t: &str, from: f32, to: f32| Word { text: t.into(), from, to };
        let l = lines(&[w(" semi", 1.0, 1.2), w("-nuevo", 1.2, 1.5), w(" ya", 1.6, 1.8)], 0, 0);
        assert_eq!((l[0].text.as_str(), &l[0].words[..]), ("semi-nuevo ya", &[[0, 500], [600, 800]][..]));
    }

    #[test]
    fn it_does_not_stop_on_a_small_word() {
        for (i, l) in lines(&said("so we open the settings and look for the display section then we change the size of the icons and the colors of the bar before we save"), 0, 0).iter().enumerate() {
            let last = l.text.split_whitespace().last().unwrap_or("");
            assert!(!leans(last), "{i}: {l:?}");
        }
    }

    #[test]
    fn it_stops_before_what_goes_together() {
        let l = lines(&said("La barra aparece en las dos pantallas y cada una tiene sus propios espacios de trabajo."), 0, 0);
        assert_eq!(texts(&l), ["La barra aparece en las dos pantallas", "y cada una tiene sus propios\nespacios de trabajo."]);
    }

    #[test]
    fn odd_moments_are_not_odd_captions() {
        let w = |t: &str, from: f32, to: f32| Word { text: t.into(), from, to };
        let huge = "x".repeat(90);
        let l = lines(&[w(" a.", 1.0, 1.0), w(" b.", 1.0, 0.5), w(&huge, 0.9, 1.2), w(" c", 9.0, 9.0)], 0, 0);
        assert!(l.windows(2).all(|p| p[0].at + p[0].len <= p[1].at) && l.iter().all(|l| l.len > 0), "{l:?}");
    }
}
