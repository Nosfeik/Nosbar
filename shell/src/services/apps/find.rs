//! Matching what is typed against names: whole words first, then initials
//! ("vsc"), pieces, letters in order and one typo. Accents and case don't
//! count ("cancion" finds "Canción").

/// A lowercase letter without its accent.
pub fn plain(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        c => c,
    }
}

/// Marks of a decomposed letter (`e` + U+0301).
fn mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

pub fn fold(s: &str) -> Vec<char> {
    s.trim().chars().filter(|&c| !mark(c)).map(plain).collect()
}

/// A text ready to be searched.
#[derive(Clone, Debug, Default)]
pub struct Key {
    text: Box<[char]>,
    /// Where its words start: after a space or a sign, `textEditor`, `mp3`.
    starts: Box<[u16]>,
}

impl Key {
    pub fn new(s: &str) -> Self {
        let raw: Vec<char> = s.trim().chars().filter(|&c| !mark(c)).collect();
        let start = |i: usize| {
            let c = raw[i];
            let Some(before) = i.checked_sub(1).map(|b| raw[b]) else { return c.is_alphanumeric() };
            c.is_alphanumeric()
                && (!before.is_alphanumeric()
                    || (c.is_uppercase() && !before.is_uppercase())
                    || (c.is_numeric() != before.is_numeric()))
        };
        Self {
            starts: (0..raw.len().min(u16::MAX as usize)).filter(|&i| start(i)).map(|i| i as u16).collect(),
            text: raw.into_iter().map(plain).collect(),
        }
    }

    fn word(&self, i: u16) -> &[char] {
        &self.text[i as usize..]
    }

    /// How well `q` (folded) matches, 0..=1000; None = it doesn't.
    pub fn score(&self, q: &[char]) -> Option<i32> {
        let (t, n) = (&self.text, q.len());
        if n == 0 || t.is_empty() {
            return None;
        }
        // Shorter names first among equals: "Files" before "Files Extra".
        let extra = (t.len() as i32 - n as i32).clamp(0, 40);
        if t.starts_with(q) {
            return Some(if extra == 0 { 1000 } else { 920 - extra });
        }
        if let Some(at) = self.starts.iter().position(|&i| self.word(i).starts_with(q)) {
            return Some(840 - (at as i32).min(5) * 6 - extra / 2);
        }
        if n >= 2 && self.initials(q, true) {
            return Some(740 - extra);
        }
        if n >= 2 {
            if let Some(at) = t.windows(n).position(|w| w == q) {
                // Two or three letters are inside of anything.
                let base = if n > 3 { 620 } else { 425 };
                return Some(base - (at as i32).min(30) - extra / 2);
            }
        }
        if n >= 3 && self.initials(q, false) {
            return Some(420 - extra / 2);
        }
        if n >= 3 {
            if let Some(span) = self.in_order(q) {
                return Some(420 - ((span - n) as i32 * 8).min(150) - extra / 2);
            }
        }
        if n >= 4 && self.starts.iter().any(|&i| typo(self.word(i), q)) {
            return Some(300 - extra / 2);
        }
        None
    }

    /// The same for what is less of a name (keywords, the program, the
    /// description): the start of a word or a piece, never loose letters.
    pub fn plain_score(&self, q: &[char], piece: usize) -> Option<i32> {
        if q.is_empty() {
            return None;
        }
        if self.starts.iter().any(|&i| self.word(i).starts_with(q)) {
            return Some(if self.text.len() == q.len() { 220 } else { 200 });
        }
        (q.len() >= piece && self.text.windows(q.len()).any(|w| w == q)).then_some(0)
    }

    /// `q` is pieces of the first letters of words in order: "vsc" and
    /// "vscode" for "Visual Studio Code". `clean` = one letter of each but
    /// for the last one, not "code" as "COntrol DE volumen".
    fn initials(&self, q: &[char], clean: bool) -> bool {
        fn rec(k: &Key, q: &[char], from: usize, words: usize, clean: bool) -> bool {
            if q.is_empty() {
                return words > 1;
            }
            (from..k.starts.len()).any(|w| {
                let word = k.word(k.starts[w]);
                let same = word.iter().zip(q).take_while(|(a, b)| a == b).count();
                (1..=same).rev().filter(|&n| !clean || n == 1 || n == q.len()).any(|n| rec(k, &q[n..], w + 1, words + 1, clean))
            })
        }
        q.len() <= 16 && self.starts.len() <= 24 && rec(self, q, 0, 0, clean)
    }

    /// Length of the piece where the letters of `q` are in order, starting
    /// where a word does; not if they are too far apart to be on purpose.
    fn in_order(&self, q: &[char]) -> Option<usize> {
        self.starts
            .iter()
            .filter_map(|&i| {
                let mut rest = q.iter();
                let mut want = rest.next()?;
                for (at, c) in self.word(i).iter().enumerate() {
                    if c == want {
                        match rest.next() {
                            Some(w) => want = w,
                            None => return Some(at + 1),
                        }
                    }
                }
                None
            })
            .min()
            .filter(|&span| span <= q.len() * 2 + 1)
    }
}

/// `word` starts like `q` but for one letter more, less, different, or two
/// swapped. The first letter is right: people see that one.
fn typo(word: &[char], q: &[char]) -> bool {
    if word.first() != q.first() {
        return false;
    }
    let same = word.iter().zip(q).take_while(|(a, b)| a == b).count();
    let (w, q) = (&word[same..], &q[same..]);
    if q.is_empty() {
        return true;
    }
    let after = |s: &[char], n: usize| s.get(n..).map(<[char]>::to_vec).unwrap_or_default();
    let swapped = w.len() > 1 && q.len() > 1 && w[0] == q[1] && w[1] == q[0] && after(w, 2).starts_with(&q[2..]);
    swapped || after(w, 1).starts_with(&q[1..]) || w.starts_with(&q[1..]) || (!w.is_empty() && after(w, 1).starts_with(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(name: &str, q: &str) -> Option<i32> {
        Key::new(name).score(&fold(q))
    }

    #[test]
    fn better_matches_score_more() {
        let order = [
            score("Files", "files"),
            score("Files", "fil"),
            score("Files Extra", "fil"),
            score("GNOME Files", "fil"),
            score("Fast Image Loader", "fil"),
            score("Profiles", "file"),
            score("Profiles", "fil"),
            score("Fail Safe", "fls"),
        ];
        assert!(order.iter().all(Option::is_some), "{order:?}");
        assert!(order.windows(2).all(|w| w[0] > w[1]), "{order:?}");
    }

    #[test]
    fn accents_case_and_forms_do_not_count() {
        for (name, q) in [("Canción", "CANCION"), ("Cancio\u{301}n", "canción"), ("Ñandú", "nandu"), ("Übersicht", "uber")] {
            assert!(score(name, q) > Some(800), "{name} {q}");
        }
    }

    #[test]
    fn initials_and_pieces_of_words() {
        for (name, q) in [
            ("Visual Studio Code", "vsc"),
            ("Visual Studio Code", "vscode"),
            ("Text Editor", "te"),
            ("LibreOffice Writer", "low"),
            ("Burp Suite Professional", "bsp"),
        ] {
            assert!(score(name, q).is_some_and(|s| s > 650), "{name} {q}: {:?}", score(name, q));
        }
        assert!(score("Control de volumen", "code") < Some(430));
        assert_eq!(Key::new("TextEditor mp3").starts.as_ref(), [0, 4, 11, 13]);
    }

    #[test]
    fn typos_of_one_letter() {
        for q in ["firfox", "fierfox", "firefix", "firefoxx", "frefox", "fireofx"] {
            assert!(score("Firefox", q).is_some(), "{q}");
        }
        for q in ["fxrofex", "irefoxes", "calc", "zirefox"] {
            assert_eq!(score("Firefox", q), None, "{q}");
        }
    }

    #[test]
    fn loose_letters_do_not_match_everything() {
        assert_eq!(score("Extension Manager", "xgr"), None);
        assert_eq!(score("Bluetooth Transfer", "btfr"), None);
        assert_eq!(score("Disk Usage Analyzer", "d"), Some(920 - 18));
        assert_eq!(score("Extension Manager", "s"), None);
        assert_eq!(score("", "a"), None);
    }

    #[test]
    fn descriptions_only_by_words() {
        let k = Key::new("Browse the World Wide Web");
        assert_eq!(k.plain_score(&fold("web"), 3), Some(200));
        assert_eq!(k.plain_score(&fold("rowse"), 3), Some(0));
        assert_eq!(k.plain_score(&fold("wb"), 3), None);
        assert_eq!(k.plain_score(&fold("we"), 3), Some(200));
        assert_eq!(k.plain_score(&fold("ro"), 3), None);
    }

    #[test]
    fn any_name_can_be_searched_for_anything() {
        let mut r = crate::garbage::Rng::new(2);
        for _ in 0..3000 {
            let (name, q) = (crate::garbage::text(&mut r), crate::garbage::text(&mut r));
            let (key, q) = (Key::new(&name), fold(&q));
            let _ = (key.score(&q), key.plain_score(&q, 3));
        }
    }
}
