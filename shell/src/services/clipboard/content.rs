//! What a copied text is (a link, a color, code...) and what the clipboard
//! page says about it. Nothing here touches files, processes or the network.

use std::io::Read;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Code,
    Link,
    Color,
    /// A `text/uri-list` of local files.
    Files,
    Image,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Code => "code",
            Kind::Link => "link",
            Kind::Color => "color",
            Kind::Files => "files",
            Kind::Image => "image",
        }
    }

    pub fn of_text(text: &str) -> Kind {
        let t = text.trim();
        if domain(t).is_some() {
            Kind::Link
        } else if color(t).is_some() {
            Kind::Color
        } else if t.contains(char::is_whitespace) && looks_like_code(t) {
            Kind::Code
        } else {
            Kind::Text
        }
    }
}

/// Whether a text reads as code, a path, a command or a token rather than
/// prose: those are shown in the monospace font.
pub fn looks_like_code(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if !t.contains(char::is_whitespace) {
        // one token: a word stays as prose, anything with digits or
        // punctuation inside (hash, password, path, e-mail, flag) does not
        return t.chars().any(|c| !c.is_alphabetic());
    }
    let start = t.trim_start_matches(['\'', '"', '`']);
    if ["/", "~/", "./", "../", "$ ", "# ", "sudo ", "<", "{", "["].iter().any(|p| start.starts_with(p)) {
        return true;
    }
    const MARKS: [&str; 16] = [
        "://", "=>", "->", "==", "!=", "&&", "||", " | ", "();", "$(", "${", "</", "/>", " --", "::", "\\",
    ];
    if MARKS.iter().any(|m| t.contains(m)) {
        return true;
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let coded = lines
        .iter()
        .filter(|l| {
            let end = l.trim_end();
            l.starts_with("  ") || l.starts_with('\t') || end.ends_with([';', '{', '}']) || end.contains(" = ")
        })
        .count();
    coded > 0 && coded * 2 >= lines.len()
}

/// Host of an http(s) address, without `www.`; None when `url` is not one.
pub fn domain(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    if url.contains(char::is_whitespace) {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.strip_prefix("www.").unwrap_or(host))
}

/// The address as a title: without the scheme, `www.` or the last slash.
pub fn short_url(url: &str) -> &str {
    let t = url.trim();
    let t = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t);
    t.strip_prefix("www.").unwrap_or(t).trim_end_matches('/')
}

/// The same with its accents and spaces readable.
pub fn readable_url(url: &str) -> String {
    let short = short_url(url);
    crate::services::util::percent_decode(short)
        .filter(|t| !t.contains(char::is_control))
        .unwrap_or_else(|| short.to_owned())
}

/// The text of the link in `html`, when the copy is just that link.
pub fn link_title(html: &str, url: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<a ")?;
    let open = start + lower[start..].find('>')? + 1;
    let end = open + lower[open..].find("</a")?;
    if lower[end..].contains("<a ") {
        return None;
    }
    let title = plain(&html[open..end]);
    (!title.is_empty() && short_url(&title) != short_url(url)).then(|| title.chars().take(200).collect())
}

/// The readable text of an HTML copy, on one line.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        out.push(' ');
        let tag = &rest[i..];
        // A comment ends in `-->`; the content of these two is not text.
        let close = if tag.starts_with("<!--") {
            "-->"
        } else if tag.get(..6).is_some_and(|t| t.eq_ignore_ascii_case("<style")) {
            "</style>"
        } else if tag.get(..7).is_some_and(|t| t.eq_ignore_ascii_case("<script")) {
            "</script>"
        } else {
            ">"
        };
        rest = tag.find(close).map_or("", |e| &tag[e + close.len()..]);
    }
    out.push_str(rest);
    for (code, c) in
        [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&amp;", "&")]
    {
        out = out.replace(code, c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Paths of a `text/uri-list` when all of them are local files.
pub fn files(list: &str) -> Option<Vec<String>> {
    let paths: Option<Vec<String>> = list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(crate::services::util::file_uri_to_path)
        .collect();
    paths.filter(|p| !p.is_empty())
}

/// The paths as a shell would take them.
pub fn quoted(paths: &[String]) -> String {
    let quote = |p: &String| {
        let plain = p.chars().all(|c| c.is_alphanumeric() || "/._-+,:@%".contains(c));
        if plain { p.clone() } else { format!("'{}'", p.replace('\'', r"'\''")) }
    };
    paths.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// `#rgb`, `#rrggbbaa`, `rgb()`, `hsl()`...: red, green, blue and alpha.
pub fn color(text: &str) -> Option<[u8; 4]> {
    let t = text.trim();
    if t.len() > 48 {
        return None;
    }
    if let Some(hex) = t.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let wide: String = match hex.len() {
            3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => hex.into(),
            _ => return None,
        };
        let byte = |i: usize| u8::from_str_radix(wide.get(i..i + 2).unwrap_or("ff"), 16).ok();
        return Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]);
    }
    let t = t.to_ascii_lowercase();
    let (name, args) = t.strip_suffix(')')?.split_once('(')?;
    let args: Vec<&str> = args.split([',', ' ', '/']).filter(|a| !a.is_empty()).collect();
    if !(3..=4).contains(&args.len()) {
        return None;
    }
    // `full` is what 100% stands for.
    let num = |i: usize, full: f32| -> Option<f32> {
        let a = args[i].trim_end_matches("deg");
        match a.strip_suffix('%') {
            Some(p) => Some(p.parse::<f32>().ok()? / 100.0 * full),
            None => a.parse().ok(),
        }
    };
    let alpha = if args.len() == 4 { num(3, 1.0)?.clamp(0.0, 1.0) } else { 1.0 };
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let rgb = match name.trim_end() {
        "rgb" | "rgba" => [num(0, 255.0)?, num(1, 255.0)?, num(2, 255.0)?].map(byte),
        "hsl" | "hsla" => {
            let (h, s, l) = (num(0, 360.0)?.rem_euclid(360.0), num(1, 100.0)? / 100.0, num(2, 100.0)? / 100.0);
            let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
            let a = s * l.min(1.0 - l);
            [0.0, 8.0, 4.0].map(|n: f32| {
                let k = (n + h / 30.0) % 12.0;
                byte((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0)
            })
        }
        _ => return None,
    };
    Some([rgb[0], rgb[1], rgb[2], byte(alpha * 255.0)])
}

/// The same color as hex, rgb and hsl.
pub fn color_values([r, g, b, a]: [u8; 4]) -> [String; 3] {
    let (fr, fg, fb) = (f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0);
    let (max, min) = (fr.max(fg).max(fb), fr.min(fg).min(fb));
    let (d, l) = (max - min, (max + min) / 2.0);
    let h = if d == 0.0 {
        0.0
    } else if max == fr {
        60.0 * ((fg - fb) / d).rem_euclid(6.0)
    } else if max == fg {
        60.0 * ((fb - fr) / d + 2.0)
    } else {
        60.0 * ((fr - fg) / d + 4.0)
    };
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let (h, s, l) = (h.round() % 360.0, (s * 100.0).round(), (l * 100.0).round());
    if a == 255 {
        [format!("#{r:02x}{g:02x}{b:02x}"), format!("rgb({r}, {g}, {b})"), format!("hsl({h}, {s}%, {l}%)")]
    } else {
        let f = (f32::from(a) / 255.0 * 100.0).round() / 100.0;
        [
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            format!("rgba({r}, {g}, {b}, {f})"),
            format!("hsla({h}, {s}%, {l}%, {f})"),
        ]
    }
}

/// Text for a preview pane: at most `lines`, each one cut at `chars`.
pub fn cut(text: &str, lines: usize, chars: usize) -> String {
    let mut out = String::new();
    let mut all = text.lines();
    for (i, line) in all.by_ref().take(lines).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut rest = line.chars();
        out.extend(rest.by_ref().take(chars));
        if rest.next().is_some() {
            out.push('…');
        }
    }
    if all.next().is_some() {
        out.push_str("\n…");
    }
    out
}

/// How a piece of a line of code is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Word,
    Quoted,
    Number,
    Comment,
}

/// Reserved words of the languages one usually copies from.
const WORDS: &[&str] = &[
    "and", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "def", "do", "done",
    "elif", "else", "enum", "esac", "except", "export", "extends", "false", "False", "fi", "final", "finally", "fn",
    "for", "from", "fun", "func", "function", "if", "impl", "import", "in", "interface", "let", "match", "mod", "mut",
    "new", "nil", "None", "not", "null", "or", "package", "private", "protected", "pub", "public", "raise", "return",
    "self", "static", "struct", "sudo", "super", "switch", "then", "this", "throw", "trait", "true", "True", "try",
    "type", "undefined", "use", "val", "var", "void", "where", "while", "with", "yield", "SELECT", "FROM", "WHERE",
    "INSERT", "UPDATE", "DELETE", "JOIN", "INTO", "VALUES", "AND", "OR",
];

/// A line of code in painted pieces: words, strings, numbers and comments,
/// told apart the same way for every language.
pub fn highlight(line: &str) -> Vec<(Tone, String)> {
    let start = line.trim_start();
    if ["//", "# ", "#!", "/*", "* ", "*/", "<!--", "-- "].iter().any(|c| start.starts_with(c)) || start == "#" {
        return vec![(Tone::Comment, line.into())];
    }
    let mut out: Vec<(Tone, String)> = Vec::new();
    let mut push = |tone: Tone, s: &str| match out.last_mut() {
        Some((t, last)) if *t == tone => last.push_str(s),
        _ => out.push((tone, s.into())),
    };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let run = |f: &dyn Fn(char) -> bool| rest.find(|c| !f(c)).unwrap_or(rest.len());
        let (tone, n) = if c == '"' || c == '\'' || c == '`' {
            let mut escaped = false;
            let end = rest[1..].find(|x| {
                let hit = x == c && !escaped;
                escaped = x == '\\' && !escaped;
                hit
            });
            match end {
                Some(e) => (Tone::Quoted, e + 2),
                None => (Tone::Plain, 1),
            }
        } else if rest.starts_with(" //") || rest.starts_with(" # ") {
            (Tone::Comment, rest.len())
        } else if c.is_ascii_digit() {
            (Tone::Number, run(&|c| word(c) || c == '.'))
        } else if word(c) {
            let n = run(&word);
            let method = line[..line.len() - rest.len()].ends_with('.');
            (if WORDS.contains(&&rest[..n]) && !method { Tone::Word } else { Tone::Plain }, n)
        } else {
            (Tone::Plain, c.len_utf8())
        };
        push(tone, &rest[..n]);
        rest = &rest[n..];
    }
    out
}

pub type Sum = [u8; 32];

/// SHA-256 (FIPS 180-4) of everything `r` has.
pub fn sha256(mut r: impl Read) -> std::io::Result<Sum> {
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut buf = vec![0u8; 64 * 1024];
    let (mut held, mut total) = (0, 0u64);
    loop {
        let n = r.read(&mut buf[held..])?;
        if n == 0 {
            break;
        }
        held += n;
        total += n as u64;
        let full = held / 64 * 64;
        buf[..full].as_chunks().0.iter().for_each(|b| block(&mut h, b));
        buf.copy_within(full..held, 0);
        held -= full;
    }
    let mut tail = buf[..held].to_vec();
    tail.push(0x80);
    tail.resize((tail.len() + 8).div_ceil(64) * 64 - 8, 0);
    tail.extend((total * 8).to_be_bytes());
    tail.as_chunks().0.iter().for_each(|b| block(&mut h, b));
    let mut out = [0; 32];
    for (o, v) in out.as_chunks_mut().0.iter_mut().zip(h) {
        *o = v.to_be_bytes();
    }
    Ok(out)
}

#[rustfmt::skip]
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn block(h: &mut [u32; 8], b: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (w, c) in w.iter_mut().zip(b.as_chunks().0) {
        *w = u32::from_be_bytes(*c);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut z] = *h;
    for (w, k) in w.iter().zip(K) {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let t1 = z.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(k).wrapping_add(*w);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        (z, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
    }
    for (h, v) in h.iter_mut().zip([a, b, c, d, e, f, g, z]) {
        *h = h.wrapping_add(v);
    }
}

pub fn hex(sum: &[u8]) -> String {
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_like_text_is_told_from_prose() {
        for code in [
            "Xk4mmPqrst",
            "'/home/user/Downloads/Some archive.zip'",
            "https://example.com/a b",
            "sudo pacman -Syu",
            "git commit --amend",
            "fn main() {\n    println!(\"hola\");\n}",
            "let x = 1;\nlet y = 2;",
            "user@example.com",
            "cat log | grep error",
        ] {
            assert!(looks_like_code(code), "{code}");
        }
        for prose in [
            "README",
            "container transform",
            "Hola, ¿cómo estás? Nos vemos a las 5 (más o menos).",
            "Primera línea\nSegunda línea, con una coma",
            "",
        ] {
            assert!(!looks_like_code(prose), "{prose}");
        }
    }

    #[test]
    fn a_text_is_told_by_what_it_is() {
        for (text, kind) in [
            ("https://github.com/rust-lang/rust\n", Kind::Link),
            ("mira https://github.com", Kind::Code),
            ("#60a5fa", Kind::Color),
            ("#1234", Kind::Color),
            ("rgba(96, 165, 250, .5)", Kind::Color),
            ("#include", Kind::Text),
            ("sudo pacman -Syu", Kind::Code),
            ("Hola, ¿cómo estás?", Kind::Text),
            ("Xk4mmPqrst", Kind::Text),
        ] {
            assert_eq!(Kind::of_text(text), kind, "{text}");
        }
    }

    #[test]
    fn colors_read_and_say_the_same() {
        let blue = [0x60, 0xa5, 0xfa, 0xff];
        for t in ["#60a5fa", "#60A5FAFF", "rgb(96, 165, 250)", "rgb(96 165 250)", "RGB(96,165,250)"] {
            assert_eq!(color(t), Some(blue), "{t}");
        }
        assert_eq!(color_values(blue), ["#60a5fa", "rgb(96, 165, 250)", "hsl(213, 94%, 68%)"]);
        assert_eq!(color("hsl(120, 100%, 25%)"), Some([0, 128, 0, 255]));
        assert_eq!(color("#fff8"), Some([255, 255, 255, 0x88]));
        assert_eq!(color_values([0, 0, 0, 128])[1], "rgba(0, 0, 0, 0.5)");
        for no in ["#12", "#ggg", "rgb(1,2)", "rgb(a,b,c)", "foo(1,2,3)", "#áé"] {
            assert_eq!(color(no), None, "{no}");
        }
    }

    #[test]
    fn links_have_a_domain_and_maybe_a_title() {
        assert_eq!(domain("https://www.youtube.com/watch?v=1"), Some("youtube.com"));
        assert_eq!(domain("http://user:pass@192.0.2.5:8080/x"), Some("192.0.2.5"));
        assert_eq!(domain("https://a.b/ c"), None);
        assert_eq!(domain("ftp://a.b"), None);
        assert_eq!(short_url("https://www.example.com/a/"), "example.com/a");
        assert_eq!(readable_url("https://a.mx/caf%C3%A9%20x"), "a.mx/café x");
        assert_eq!(readable_url("https://a.mx/%0a%ff"), "a.mx/%0a%ff");
        let url = "https://example.com/a";
        let a = |t: &str| format!("<meta charset=utf-8><a href=\"{url}\">{t}</a>");
        assert_eq!(link_title(&a("Un <b>título</b> &amp; más"), url).as_deref(), Some("Un título & más"));
        assert_eq!(link_title(&a(url), url), None);
        assert_eq!(link_title(&a("x").repeat(2), url), None);
        assert_eq!(plain("<style>p{}</style><p>uno</p><!-- <b> --> dos"), "uno dos");
    }

    #[test]
    fn files_are_only_local_lists() {
        let list = "# comentario\r\nfile:///tmp/a%20b.txt\r\nfile:///tmp/c'd\r\n";
        let paths = files(list).unwrap();
        assert_eq!(paths, ["/tmp/a b.txt", "/tmp/c'd"]);
        assert_eq!(quoted(&paths), r"'/tmp/a b.txt' '/tmp/c'\''d'");
        assert_eq!(files("https://example.com"), None);
        assert_eq!(files(""), None);
        assert_eq!(files("file:///tmp/%aé%").unwrap(), ["/tmp/%aé%"]);
    }

    #[test]
    fn long_copies_are_cut() {
        assert_eq!(cut("a\nb", 40, 240), "a\nb");
        assert_eq!(cut("\n\nb", 40, 240), "\n\nb");
        let long = cut(&"x".repeat(300), 40, 240);
        assert_eq!(long.chars().count(), 241);
        assert!(long.ends_with('…'));
        let many: String = (0..50).map(|i| format!("{i}\n")).collect();
        let out = cut(&many, 40, 240);
        assert_eq!(out.lines().count(), 41);
        assert!(out.ends_with("\n…"));
    }

    #[test]
    fn highlighted_lines_keep_their_text() {
        let line = r#"  let año = foo("a \" b", 0x1f); // ya"#;
        let parts = highlight(line);
        assert_eq!(parts.iter().map(|p| p.1.as_str()).collect::<String>(), line);
        let of = |t| parts.iter().filter(|p| p.0 == t).map(|p| p.1.trim()).collect::<Vec<_>>();
        assert_eq!(of(Tone::Word), ["let"]);
        assert_eq!(of(Tone::Quoted), [r#""a \" b""#]);
        assert_eq!(of(Tone::Number), ["0x1f"]);
        assert_eq!(of(Tone::Comment), ["// ya"]);
        assert_eq!(highlight("it's").len(), 1);
    }

    #[test]
    fn sha256_matches_its_vectors() {
        let sum = |b: &[u8]| hex(&sha256(b).unwrap());
        assert_eq!(sum(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sum(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let million = vec![b'a'; 1_000_000];
        assert_eq!(sum(&million), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        // Lengths around the padding's edges.
        assert_eq!(sum(&[b'a'; 56]), "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a");
    }

    #[test]
    fn any_copy_can_be_told_apart() {
        let html = "<!-- a --><style>p{}</style><a class=x href=\"https://É.example/a?b\">İ título &amp; más</a><script>1</script>";
        for sample in [html, "https://user@www.example.com:80/a%20b/%C3%B1?q#f", "file:///a%20b\r\n# x\r\nfile:///%C3%B1", "#ff8fab rgb(1, 2, 300) hsl(1,2%,3%)"] {
            for text in crate::garbage::texts_like(sample, 400) {
                looks_like_code(&text);
                domain(&text);
                readable_url(&text);
                link_title(&text, "https://x");
                plain(&text);
                files(&text);
                color(&text);
                cut(&text, 3, 20);
            }
        }
    }
}
