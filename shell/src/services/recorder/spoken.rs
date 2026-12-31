//! When each word of a caption is said, and what happens to that when its
//! text, its place or all the captions change.
//!
//! Whisper hears the moments and they go with the line. What is written by
//! hand has none: its words go one after another over the time of the line,
//! the long ones longer.

use super::project::Line;

/// A word has this long to be said, ms, while there is room for it.
const LEAST: f64 = 120.0;
/// What is left at the end of a line when nobody heard its words, for the
/// last one to be read: a part of it, and at most.
const REST: (f64, f64) = (0.15, 600.0);
/// A caption that was heard stays this long after its last word, ms.
const STAY: u64 = 300;

fn count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// `words` one after another from `from` to `to`, by their letters.
fn share(words: &[&str], from: f64, to: f64) -> Vec<[f64; 2]> {
    let weight = |w: &&str| w.chars().count() as f64 + 2.0;
    let per = (to - from).max(0.0) / words.iter().map(weight).sum::<f64>().max(1.0);
    let mut at = from;
    words
        .iter()
        .map(|w| {
            let start = at;
            at += weight(w) * per;
            [start, at]
        })
        .collect()
}

/// From when to when each word of `l` is said, ms from its start: in order,
/// and all of them before it goes.
pub fn moments(l: &Line) -> Vec<[f64; 2]> {
    let len = l.len as f64;
    let words: Vec<&str> = l.text.split_whitespace().collect();
    if l.words.len() != words.len() {
        return share(&words, 0.0, len - (len * REST.0).min(REST.1));
    }
    let mut out: Vec<[f64; 2]> = l.words.iter().map(|w| w.map(|v| f64::from(v).clamp(0.0, len))).collect();
    let mut last = 0.0;
    for w in &mut out {
        w[0] = w[0].max(last);
        w[1] = w[1].max(w[0]);
        last = w[0];
    }
    // The line may end before they do.
    let mut end = len;
    for w in out.iter_mut().rev() {
        end = (end - LEAST).max(0.0);
        w[0] = w[0].min(end);
    }
    out
}

/// `l` says `text` now, and it is the user's. The words that are still there
/// are said when they were, and the new ones share the time of what was in
/// their place. Those are looked for in `was`, the line before anything was
/// typed: text comes letter by letter, and half a line says nothing of when
/// the other half goes.
pub fn rewrite(l: &mut Line, was: &Line, text: String) {
    l.own = true;
    let old: Vec<&str> = was.text.split_whitespace().collect();
    let new: Vec<&str> = text.split_whitespace().collect();
    let had = was.words.clone();
    l.words.clear();
    let heard = !old.is_empty() && had.len() == old.len();
    if heard && old.len() == new.len() {
        l.words = had;
    } else if heard && !new.is_empty() {
        let least = old.len().min(new.len());
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count().min(least);
        let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count().min(least - head);
        // What goes, and what comes instead.
        let (mut a, mut b) = (head, old.len() - tail);
        let (mut c, mut d) = (head, new.len() - tail);
        let mut from = if a < b { had[a][0] } else if a > 0 { had[a - 1][1] } else { 0 };
        let mut to = if a < b { had[b - 1][1] } else { had.get(b).map_or(l.len as i32, |w| w[0]) };
        // Where there is no silence for them, the one beside makes room.
        if d > c && f64::from(to - from) < LEAST * (d - c) as f64 {
            if a > 0 {
                (a, c) = (a - 1, c - 1);
                from = had[a][0];
            } else if b < had.len() {
                to = had[b][1];
                (b, d) = (b + 1, d + 1);
            }
        }
        let shared = share(&new[c..d], f64::from(from), f64::from(to));
        l.words = had[..a].iter().copied().chain(shared.iter().map(|w| w.map(|v| v.round() as i32))).chain(had[b..].iter().copied()).collect();
    }
    l.text = text;
}

/// Its start goes to `at` and its end stays: the words are said when they were.
pub fn from_start(l: &mut Line, at: u64) {
    let by = (l.at as i64 - at as i64) as i32;
    l.words.iter_mut().flatten().for_each(|v| *v += by);
    l.len = (l.at + l.len).saturating_sub(at);
    l.at = at;
}

/// `heard` in `clip`, instead of what was heard there before. What the user
/// wrote stays as it is: of what is heard then, only the words around it.
pub fn again(lines: &mut Vec<Line>, clip: u32, heard: Vec<Line>) {
    lines.retain(|l| l.clip != clip || l.own);
    let own: Vec<(u64, u64)> = lines.iter().filter(|l| l.clip == clip).map(|l| (l.at, l.at + l.len)).collect();
    for l in heard {
        around(Line { clip, ..l }, &own, lines);
    }
}

/// What of `l` is not over any of `own`, in as many lines as it takes.
fn around(l: Line, own: &[(u64, u64)], to: &mut Vec<Line>) {
    let end = l.at + l.len;
    if !own.iter().any(|o| o.0 < end && o.1 > l.at) {
        return to.push(l);
    }
    let said = moments(&l);
    let words: Vec<&str> = l.text.split_whitespace().collect();
    let first = l.text.split('\n').next().map_or(0, count);
    let free = |i: usize| {
        let mid = l.at as f64 + (said[i][0] + said[i][1]) / 2.0;
        !own.iter().any(|o| o.0 as f64 <= mid && mid < o.1 as f64)
    };
    let mut i = 0;
    while i < words.len() {
        let from = i;
        while i < words.len() && free(i) {
            i += 1;
        }
        if i == from {
            i += 1;
            continue;
        }
        // From its first word to a bit after the last, off what is beside.
        let at = if from == 0 { l.at } else { l.at + said[from][0] as u64 };
        let until = if i == words.len() { end } else { (l.at + said[i - 1][1] as u64 + STAY).min(end) };
        let mid = l.at + said[from][0] as u64;
        let at = own.iter().filter(|o| o.0 <= mid && o.1 > at).map(|o| o.1).fold(at, u64::max);
        let until = own.iter().filter(|o| o.0 > mid && o.0 < until).map(|o| o.0).fold(until, u64::min);
        if until < at + LEAST as u64 {
            continue;
        }
        let rows = [&words[from..i.min(first).max(from)], &words[from.max(first).min(i)..i]].map(|r| r.join(" "));
        let text = rows.iter().filter(|r| !r.is_empty()).cloned().collect::<Vec<_>>().join("\n");
        let off = |v: f64| (l.at as f64 + v - at as f64).round() as i32;
        to.push(Line { at, len: until - at, text, words: said[from..i].iter().map(|w| w.map(off)).collect(), ..l.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: u64, len: u64, text: &str, words: &[[i32; 2]]) -> Line {
        Line { clip: 1, at, len, text: text.into(), words: words.to_vec(), own: false }
    }
    fn starts(l: &Line) -> Vec<i32> {
        moments(l).iter().map(|w| w[0].round() as i32).collect()
    }

    #[test]
    fn a_project_from_before_the_words_opens_as_it_was() {
        use super::super::project::Project;
        let old = r##"{"captions": {"on": true, "size": 0.05, "color": "#ffffffff", "entrance": "fade", "lines": [{"clip": 1, "at": 5, "len": 900, "text": "uno dos"}]}}"##;
        let p: Project = serde_json::from_str(old).unwrap();
        assert_eq!(p.captions.lines, [line(5, 900, "uno dos", &[])]);
        assert_eq!((p.captions.spoken.as_str(), p.captions.mark.as_str()), ("", ""));
        // What it has not is not written either.
        let text = serde_json::to_string(&p.captions.lines).unwrap();
        assert_eq!(text, r#"[{"clip":1,"at":5,"len":900,"text":"uno dos"}]"#);
        let mut now = p.captions.lines[0].clone();
        (now.words, now.own) = (vec![[0, 300], [320, 700]], true);
        assert_eq!(serde_json::from_str::<Line>(&serde_json::to_string(&now).unwrap()).unwrap(), now);
    }

    #[test]
    fn words_nobody_heard_go_over_the_line() {
        let l = line(0, 2_000, "a ver electroencefalograma\nsi", &[]);
        let m = moments(&l);
        assert_eq!((m.len(), m[0][0]), (4, 0.0));
        assert!(m.windows(2).all(|w| w[0][1] == w[1][0] && w[0][0] < w[1][0]));
        // The long one takes longer, and the last one can be read.
        assert!(m[2][1] - m[2][0] > 3.0 * (m[1][1] - m[1][0]) && m[3][1] == 1_700.0, "{m:?}");
        assert!(moments(&line(0, 500, " ", &[])).is_empty());
        // Moments that are of another text are nobody's.
        assert_eq!(moments(&line(0, 2_000, "uno dos", &[[0, 1]])).len(), 2);
    }

    #[test]
    fn all_the_words_are_said_before_the_line_goes() {
        let words = [[-50, 200], [300, 500], [900, 1_300], [1_400, 1_800]];
        assert_eq!(starts(&line(0, 2_000, "a b c d", &words)), [0, 300, 900, 1_400]);
        // It ends before: the last ones hurry, in order.
        assert_eq!(starts(&line(0, 1_000, "a b c d", &words)), [0, 300, 760, 880]);
        assert_eq!(starts(&line(0, 100, "a b c d", &words)), [0, 0, 0, 0]);
    }

    fn type_in(l: &mut Line, text: String) {
        let was = l.clone();
        rewrite(l, &was, text);
    }

    #[test]
    fn a_corrected_word_keeps_its_moment() {
        let mut l = line(0, 3_000, "abre los ajustes del menu", &[[0, 300], [300, 500], [500, 1_200], [1_250, 1_400], [1_400, 1_900]]);
        let had = l.words.clone();
        type_in(&mut l, "Abre los ajustes\ndel menú".into());
        assert!(l.own && l.words == had && l.text == "Abre los ajustes\ndel menú");
        // One goes: the others stay.
        type_in(&mut l, "Abre ajustes\ndel menú".into());
        assert_eq!(l.words, [had[0], had[2], had[3], had[4]]);
        // One comes to where there is a silence.
        type_in(&mut l, "Abre los ajustes\ndel menú".into());
        assert_eq!(l.words, had);
        // One where there is none: the one before makes room.
        type_in(&mut l, "Abre los ajustes nuevos\ndel menú".into());
        assert_eq!((l.words.len(), l.words[2][0], l.words[3][1]), (6, 500, 1_250));
        assert!(l.words[2][1] == l.words[3][0] && l.words[4..] == had[3..]);
        // At the start there is nobody before.
        type_in(&mut l, "Y abre los ajustes nuevos\ndel menú".into());
        assert_eq!(l.words.len(), 7);
        assert!(l.words.windows(2).all(|w| w[0][0] < w[1][0]), "{l:?}");
        // Written again from nothing: over the line.
        type_in(&mut l, String::new());
        type_in(&mut l, "Otra cosa".into());
        assert!(l.words.is_empty() && moments(&l).len() == 2);
    }

    #[test]
    fn typing_a_word_letter_by_letter_never_loses_the_rest() {
        let had = [[0, 300], [350, 500], [900, 1_200]];
        let mut l = line(0, 1_500, "uno dos tres", &had);
        for t in ["uno do tres", "uno d tres", "uno  tres", "uno tres", "uno c tres", "uno cu tres", "uno cuatro tres", "uno cuatro  tres", "uno cuatro y tres"] {
            type_in(&mut l, t.into());
            assert_eq!((l.words.len(), l.words[0], l.words.last()), (count(t), had[0], Some(&had[2])), "{t}");
        }
    }

    #[test]
    fn a_line_typed_again_whole_is_said_as_it_was() {
        let was = line(0, 1_500, "uno dos tres", &[[0, 300], [350, 500], [900, 1_200]]);
        let mut l = was.clone();
        let text = "Uno dos y tres";
        for n in 0..=text.len() {
            rewrite(&mut l, &was, text[..n].into());
            assert!(l.words.is_empty() || l.words.len() == count(&l.text), "{l:?}");
        }
        assert_eq!((l.words.len(), l.words[3]), (4, [900, 1_200]));
        rewrite(&mut l, &was, "Uno, dos, tres".into());
        assert_eq!(l.words, was.words);
    }

    #[test]
    fn what_the_user_wrote_is_not_made_again() {
        let own = Line { own: true, ..line(1_000, 1_000, "mío", &[]) };
        let mut all = vec![line(0, 900, "viejo", &[]), own.clone(), line(2_500, 500, "viejo", &[]), Line { clip: 2, ..line(0, 500, "otro", &[]) }];
        let heard = vec![
            line(0, 800, "uno dos", &[[0, 300], [300, 700]]),
            // Its first words are over the user's.
            line(1_200, 1_600, "tres cuatro\ncinco seis", &[[0, 300], [300, 700], [850, 1_100], [1_150, 1_500]]),
            line(3_000, 700, "siete", &[[0, 400]]),
        ];
        again(&mut all, 1, heard);
        let said: Vec<_> = all.iter().map(|l| (l.clip, l.at, l.at + l.len, l.text.as_str())).collect();
        assert_eq!(said, [(1, 1_000, 2_000, "mío"), (2, 0, 500, "otro"), (1, 0, 800, "uno dos"), (1, 2_050, 2_800, "cinco seis"), (1, 3_000, 3_700, "siete")]);
        assert_eq!(all[3].words, [[0, 250], [300, 650]]);
        // In the middle of a phrase: what is before and what is after it.
        let mut all = vec![own];
        again(&mut all, 1, vec![line(400, 2_200, "a b c d", &[[0, 300], [700, 1_000], [1_100, 1_300], [1_700, 1_900]])]);
        let said: Vec<_> = all[1..].iter().map(|l| (l.at, l.at + l.len, l.text.as_str())).collect();
        assert_eq!(said, [(400, 1_000, "a"), (2_100, 2_600, "d")]);
    }

    #[test]
    fn taken_by_its_start_the_words_stay_where_they_are_said() {
        let mut l = line(1_000, 2_000, "a b", &[[0, 300], [900, 1_200]]);
        from_start(&mut l, 1_500);
        assert_eq!((l.at, l.len, starts(&l)), (1_500, 1_500, vec![0, 400]));
        from_start(&mut l, 1_000);
        assert_eq!(l, line(1_000, 2_000, "a b", &[[0, 300], [900, 1_200]]));
    }
}
