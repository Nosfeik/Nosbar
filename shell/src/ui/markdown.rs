//! Light Markdown for the text area: how each line looks, computed from the
//! line alone (and whether it is inside a fenced block). The text itself is
//! never touched; markers are hidden on the lines without the caret.

use std::ops::Range;

/// Lines longer than this are not searched for inline marks.
const INLINE_MAX: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ink {
    #[default]
    Text,
    Dim,
    Accent,
}

/// Look of a run of characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub ink: Ink,
    /// A marker (`**`, `#`): takes no room.
    pub hidden: bool,
}

/// What starts the line, drawn instead of its characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lead {
    #[default]
    None,
    Bullet,
    Task(bool),
    Number,
    Quote,
}

/// Where a line stands with the ``` blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Block {
    #[default]
    None,
    /// The ``` line that opens one.
    Open,
    Code,
    Close,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// 1 to 6 in a heading.
    pub level: u8,
    pub lead: Lead,
    /// Bytes of spaces before the marker.
    pub indent: usize,
    /// Bytes until the text (indent and marker).
    pub prefix: usize,
    /// `---`
    pub rule: bool,
    /// Every byte of the line, in order.
    pub spans: Vec<(Range<usize>, Mark)>,
}

fn fence(text: &str) -> bool {
    let t = text.trim_start();
    text.len() - t.len() < 4 && (t.starts_with("```") || t.starts_with("~~~"))
}

/// The state of the line `text` after a line in state `before`.
pub fn block(before: Block, text: &str) -> Block {
    let inside = matches!(before, Block::Open | Block::Code);
    match (inside, fence(text)) {
        (false, true) => Block::Open,
        (true, true) => Block::Close,
        (true, false) => Block::Code,
        (false, false) => Block::None,
    }
}

/// The list marker of a line: what it is, its indent and where the text
/// starts.
pub fn list(text: &str) -> Option<(Lead, usize, usize)> {
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    let b = &text.as_bytes()[indent..];
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let mark = match b.first()? {
        b'-' | b'*' | b'+' => 1,
        _ if (1..=9).contains(&digits) && matches!(b.get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return None,
    };
    if b.get(mark) != Some(&b' ') {
        return None;
    }
    let body = indent + mark + 1;
    match &b[mark + 1..] {
        [b'[', c @ (b' ' | b'x' | b'X'), b']', b' ', ..] => Some((Lead::Task(*c != b' '), indent, body + 4)),
        _ => Some((if mark > 1 { Lead::Number } else { Lead::Bullet }, indent, body)),
    }
}

/// The byte between the brackets of a task line.
pub fn task_byte(text: &str) -> Option<usize> {
    match list(text)? {
        (Lead::Task(_), _, body) => Some(body - 3),
        _ => None,
    }
}

/// How `text` looks. `caret`: the byte the caret is on, when it is here;
/// then the markers show.
pub fn look(text: &str, block: Block, caret: Option<usize>) -> Look {
    let mut out = Look::default();
    if text.is_empty() {
        return out;
    }
    let whole = |mark: Mark| vec![(0..text.len(), mark)];
    match block {
        Block::Code => {
            out.spans = whole(Mark { code: true, ..Mark::default() });
            return out;
        }
        Block::Open | Block::Close => {
            let ticks = text.len() - text.trim_start().trim_start_matches(['`', '~']).len();
            let mark = Mark { code: true, ink: Ink::Dim, ..Mark::default() };
            out.spans = vec![(0..ticks, Mark { hidden: caret.is_none(), ..mark }), (ticks..text.len(), mark)];
            out.spans.retain(|(r, _)| !r.is_empty());
            return out;
        }
        Block::None => {}
    }
    let mut marks = vec![Mark::default(); text.len()];
    let hidden = |marks: &mut [Mark], r: Range<usize>| {
        for m in &mut marks[r] {
            m.ink = Ink::Dim;
            m.hidden = caret.is_none();
        }
    };
    let t = text.trim();
    let hashes = text.len() - text.trim_start_matches('#').len();
    let mut start = 0;
    if t.len() >= 3 && b"-*_".iter().any(|c| t.bytes().all(|b| b == *c)) {
        out.rule = caret.is_none();
        hidden(&mut marks, 0..text.len());
        out.spans = runs(&marks);
        return out;
    } else if (1..=6).contains(&hashes) && text[hashes..].starts_with(' ') {
        out.level = hashes as u8;
        start = text.len() - text[hashes..].trim_start().len();
        for m in &mut marks {
            m.bold = true;
        }
        hidden(&mut marks, 0..start);
    } else if let Some((lead, indent, body)) = list(text) {
        (out.lead, out.indent, out.prefix) = (lead, indent, body);
        // With the caret inside the marker its characters come back.
        let raw = caret.is_some_and(|c| c > indent && c < body);
        for m in &mut marks[..body] {
            m.ink = Ink::Dim;
            m.hidden = !raw && lead != Lead::Number;
        }
        if raw && lead != Lead::Number {
            out.lead = Lead::None;
        }
        if lead == Lead::Task(true) {
            for m in &mut marks[body..] {
                m.ink = Ink::Dim;
                m.strike = true;
            }
        }
        start = body;
    } else if let Some(quoted) = text.strip_prefix('>') {
        out.lead = Lead::Quote;
        out.prefix = if quoted.starts_with(' ') { 2 } else { 1 };
        for m in &mut marks[..out.prefix] {
            m.ink = Ink::Dim;
            m.hidden = !caret.is_some_and(|c| c < 2);
        }
        for m in &mut marks[out.prefix..] {
            m.ink = Ink::Dim;
        }
        start = out.prefix;
    }
    if text.len() - start <= INLINE_MAX {
        inline(text, start..text.len(), caret.is_none(), &mut marks);
    }
    out.spans = runs(&marks);
    out
}

fn runs(marks: &[Mark]) -> Vec<(Range<usize>, Mark)> {
    let mut out: Vec<(Range<usize>, Mark)> = Vec::new();
    for (i, m) in marks.iter().enumerate() {
        match out.last_mut() {
            Some((r, last)) if last == m => r.end = i + 1,
            _ => out.push((i..i + 1, *m)),
        }
    }
    out
}

/// Marks of `range` (bytes of `text`): code, bold, italic, struck and links.
fn inline(text: &str, range: Range<usize>, hide: bool, marks: &mut [Mark]) {
    let s = text.as_bytes();
    let end = range.end;
    let mut i = range.start;
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b >= 0x80);
    while i < end {
        let rest = &text[i..end];
        let c = s[i];
        // (marker length, bytes until the closing one)
        let found: Option<(usize, usize)> = match c {
            b'\\' if i + 1 < end && s[i + 1].is_ascii_punctuation() => {
                i += 2;
                continue;
            }
            b'`' => {
                let n = rest.len() - rest.trim_start_matches('`').len();
                rest[n..].find(&rest[..n]).filter(|at| *at > 0).map(|at| (n, at))
            }
            b'*' | b'_' | b'~' => {
                let n = if s.get(i + 1) == Some(&c) && i + 1 < end { 2 } else { 1 };
                let inner = &rest[n..];
                // `snake_case` and `2 * 3 * 4` are not italics.
                let opens = !inner.starts_with(char::is_whitespace)
                    && !(c == b'_' && i > 0 && word(s.get(i - 1)))
                    && (c != b'~' || n == 2);
                let mut from = 0;
                let mut close = None;
                while let Some(at) = opens.then(|| inner[from..].find(&rest[..n])).flatten().map(|a| a + from) {
                    let after = i + n + at + n;
                    let tight = at > 0 && !inner[..at].ends_with(char::is_whitespace);
                    // `**` closes no single `*`.
                    let own = n == 2 || (s.get(after) != Some(&c) && s.get(after - 2) != Some(&c)) || after >= end;
                    if tight && own && !(c == b'_' && after < end && word(s.get(after))) {
                        close = Some(at);
                        break;
                    }
                    from = at + if own { n } else { 2 };
                    if from >= inner.len() || !inner.is_char_boundary(from) {
                        break;
                    }
                }
                close.map(|at| (n, at))
            }
            b'h' if rest.starts_with("https://") || rest.starts_with("http://") => {
                let n = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']')).unwrap_or(rest.len());
                for m in &mut marks[i..i + n] {
                    m.ink = Ink::Accent;
                }
                i += n;
                continue;
            }
            b'[' => {
                // [[note]] and [text](address)
                let (open, close) = if rest.starts_with("[[") { (2, "]]") } else { (1, "](") };
                if let Some(at) = rest[open..].find(close).filter(|at| *at > 0) {
                    let from = i + open;
                    let to = from + at;
                    let stop = if open == 2 { Some(to + 2) } else { text[to..end].find(')').map(|n| to + n + 1) };
                    if let Some(stop) = stop {
                        for m in &mut marks[i..stop] {
                            m.ink = Ink::Dim;
                        }
                        for m in &mut marks[from..to] {
                            m.ink = Ink::Accent;
                        }
                        i = stop;
                        continue;
                    }
                }
                None
            }
            _ => None,
        };
        let Some((n, at)) = found else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let (from, to) = (i + n, i + n + at);
        for r in [i..from, to..to + n] {
            for m in &mut marks[r] {
                m.ink = Ink::Dim;
                m.hidden = hide;
            }
        }
        for m in &mut marks[from..to] {
            match c {
                b'`' => m.code = true,
                b'~' => m.strike = true,
                _ if n == 2 => m.bold = true,
                _ => m.italic = true,
            }
        }
        if c == b'`' {
            // The markers sit inside the code's background.
            for r in [i..from, to..to + n] {
                for m in &mut marks[r] {
                    m.code = true;
                }
            }
        } else {
            inline(text, from..to, hide, marks);
        }
        i = to + n;
    }
}

/// What Enter does at `byte` of the line: the marker the next one starts
/// with, or `Err` when the item is empty and ends the list.
pub fn continues(text: &str, byte: usize) -> Option<Result<String, ()>> {
    let quote = || {
        let n = if text.starts_with("> ") { 2 } else { return None };
        Some((text[..n].to_owned(), n))
    };
    let (marker, body) = match list(text) {
        Some((Lead::Task(_), _, body)) => (format!("{}[ ] ", &text[..body - 4]), body),
        Some((Lead::Number, indent, body)) => {
            let n: u64 = text[indent..body - 2].parse().ok()?;
            (format!("{}{}{}", &text[..indent], n + 1, &text[body - 2..body]), body)
        }
        Some((_, _, body)) => (text[..body].to_owned(), body),
        None => quote()?,
    };
    if byte < body {
        return None;
    }
    Some(if text[body..].trim().is_empty() { Err(()) } else { Ok(marker) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs with some mark, as (text, letters): b bold, i italic, c code,
    /// s struck, d dim, a accent, h hidden.
    fn marked(text: &str, caret: Option<usize>) -> Vec<(String, String)> {
        let l = look(text, Block::None, caret);
        // They cover the whole line, on character boundaries.
        let all: String = l.spans.iter().map(|(r, _)| &text[r.clone()]).collect();
        assert_eq!(all, text);
        l.spans
            .iter()
            .filter(|(_, m)| *m != Mark::default())
            .map(|(r, m)| {
                let flags = [
                    (m.bold, 'b'),
                    (m.italic, 'i'),
                    (m.code, 'c'),
                    (m.strike, 's'),
                    (m.ink == Ink::Dim, 'd'),
                    (m.ink == Ink::Accent, 'a'),
                    (m.hidden, 'h'),
                ];
                (text[r.clone()].to_owned(), flags.iter().filter(|f| f.0).map(|f| f.1).collect())
            })
            .collect()
    }
    fn is(text: &str, want: &[(&str, &str)]) {
        let got = marked(text, None);
        let got: Vec<(&str, &str)> = got.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(got, want, "{text}");
    }

    #[test]
    fn inline_marks() {
        is("una **negrita** aquí", &[("**", "dh"), ("negrita", "b"), ("**", "dh")]);
        is("*así* y _asá_", &[("*", "dh"), ("así", "i"), ("*", "dh"), ("_", "dh"), ("asá", "i"), ("_", "dh")]);
        is("usa `sudo -l` ya", &[("`", "cdh"), ("sudo -l", "c"), ("`", "cdh")]);
        is("``a`b``", &[("``", "cdh"), ("a`b", "c"), ("``", "cdh")]);
        is("~~no~~", &[("~~", "dh"), ("no", "s"), ("~~", "dh")]);
        is("**a *b* c**", &[("**", "dh"), ("a ", "b"), ("*", "bdh"), ("b", "bi"), ("*", "bdh"), (" c", "b"), ("**", "dh")]);
        is("ve https://a.mx/x_y_z ya", &[("https://a.mx/x_y_z", "a")]);
        is("[aquí](http://a.mx) [[Nota ñ]]", &[("[", "d"), ("aquí", "a"), ("](http://a.mx)", "d"), ("[[", "d"), ("Nota ñ", "a"), ("]]", "d")]);
        for plain in ["2 * 3 * 4", "snake_case_name", "**", "** a **", "a ** b", "`", "``", "~a~", "[x]", "[ñ](", "\\*no\\*", "#tag", "a_b", "*", "***"] {
            let want: &[(&str, &str)] = if plain == "***" { &[("***", "dh")] } else { &[] };
            is(plain, want);
        }
        // Code is literal inside.
        is("`**a**`", &[("`", "cdh"), ("**a**", "c"), ("`", "cdh")]);
    }

    #[test]
    fn markers_show_where_the_caret_is() {
        assert!(marked("un **dos**", Some(0)).iter().all(|(_, m)| !m.contains('h')));
        assert_eq!(marked("# Uno", None)[0], ("# ".into(), "bdh".into()));
        assert_eq!(marked("# Uno", Some(3))[0], ("# ".into(), "bd".into()));
        // A list's marker only with the caret in it.
        for (caret, lead) in [(None, Lead::Task(false)), (Some(6), Lead::Task(false)), (Some(9), Lead::Task(false)), (Some(3), Lead::None), (Some(0), Lead::Task(false))] {
            assert_eq!(look("- [ ] leche", Block::None, caret).lead, lead, "{caret:?}");
        }
    }

    #[test]
    fn line_starts() {
        let l = |t: &str| look(t, Block::None, None);
        assert_eq!((l("# a").level, l("###### a").level, l("####### a").level, l("#a").level), (1, 6, 0, 0));
        assert_eq!(list("- a"), Some((Lead::Bullet, 0, 2)));
        assert_eq!(list("\t* a"), Some((Lead::Bullet, 1, 3)));
        assert_eq!(list("12. a"), Some((Lead::Number, 0, 4)));
        assert_eq!(list("  - [x] a"), Some((Lead::Task(true), 2, 8)));
        assert_eq!(list("- [ ]"), Some((Lead::Bullet, 0, 2)));
        for no in ["-a", "", "-", "1.a", "1", "año", "- "] {
            assert_eq!(list(no).is_some(), no == "- ", "{no}");
        }
        assert_eq!(task_byte("  - [x] a"), Some(5));
        assert_eq!(task_byte("- a"), None);
        assert!(l("---").rule && !look("---", Block::None, Some(1)).rule && !l("--").rule);
        assert_eq!((l("> cita").lead, l("> cita").prefix), (Lead::Quote, 2));
        // A done task is struck.
        assert_eq!(marked("- [x] ya", None)[1], ("ya".into(), "sd".into()));
    }

    #[test]
    fn fenced_blocks() {
        let mut b = Block::None;
        let got: Vec<Block> = ["a", "```sh", "# no", "```", "b", "```"].iter().map(|t| { b = block(b, t); b }).collect();
        assert_eq!(got, [Block::None, Block::Open, Block::Code, Block::Close, Block::None, Block::Open]);
        let l = look("# no", Block::Code, None);
        assert_eq!((l.level, l.spans.len(), l.spans[0].1.code), (0, 1, true));
        let l = look("```sh", Block::Open, None);
        assert!(l.spans[0].1.hidden && !l.spans[1].1.hidden);
    }

    #[test]
    fn enter_goes_on_with_the_list() {
        let c = |t: &str| continues(t, t.len());
        assert_eq!(c("- a"), Some(Ok("- ".into())));
        assert_eq!(c("\t- [x] a"), Some(Ok("\t- [ ] ".into())));
        assert_eq!(c("9. a"), Some(Ok("10. ".into())));
        assert_eq!(c("> a"), Some(Ok("> ".into())));
        assert_eq!(c("- "), Some(Err(())));
        assert_eq!(c("- [ ] "), Some(Err(())));
        assert_eq!(c("a"), None);
        // Before the text: a plain line break.
        assert_eq!(continues("- a", 0), None);
    }

    #[test]
    fn no_line_breaks_it() {
        let mut seed = 3u64;
        let parts = ["*", "**", "_", "`", "``", "~~", "[", "](", ")", "[[", "]]", "ñ", " ", "a", "\\", "😀", "http://", "- ", "[ ] ", "#", ">"];
        for _ in 0..4000 {
            let mut t = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                t.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            marked(&t, None);
            marked(&t, Some(0));
        }
    }

    /// Every byte of the line in one run, at the edges of characters, and
    /// fast enough to type.
    #[test]
    fn any_line_is_covered() {
        let sample = "  - [x] **a _b `c`_** ~~d~~ [[n]] [t](u) https://é.x/ñ) \\* # 1. > 👨‍👩‍👧‍👦 ``` ***x***";
        let long = ["*a ", "**a _b ", "`", "[", "[[", "~~a", "_é", "\\", "* *"].map(|s| s.repeat(4000));
        for text in crate::garbage::texts_like(sample, 1500).chain(long) {
            for line in text.lines().take(50) {
                for kind in [Block::None, Block::Open, Block::Code, Block::Close] {
                    for caret in [None, Some(0), Some(line.len())] {
                        let at = crate::ui::bench::worked();
                        let l = look(line, kind, caret);
                        let took = crate::ui::bench::worked() - at;
                        assert!(took.as_millis() < 300, "{took:?}: {line:.60}");
                        let mut end = 0;
                        for (r, _) in &l.spans {
                            assert!(r.start == end && line.is_char_boundary(r.end), "{line:?}");
                            end = r.end;
                        }
                        assert_eq!(end, line.len());
                    }
                }
                task_byte(line);
                for byte in [0, 1, line.len()] {
                    continues(line, byte);
                }
            }
        }
    }
}
