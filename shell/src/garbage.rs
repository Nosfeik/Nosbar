//! Garbage for the tests of everything that reads something written by
//! somebody else: notifications, titles, files, the bridge...

use serde_json::Value;

/// The same numbers for the same seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() >> 11) as usize % n }
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn pick<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }
}

pub const TEXTS: &[&str] = &[
    "",
    " ",
    "\0",
    "\n",
    "\r\n\t\u{b}\u{c}",
    "a\0b",
    "é",
    "ñandú ¿qué? ¡así!",
    "👨‍👩‍👧‍👦",
    "🇲🇽🏳️‍🌈👩🏽‍💻",
    "\u{301}",
    "e\u{301}\u{302}\u{303}",
    "\u{202e}txt.exe",
    "مرحبا بالعالم",
    "עברית abc 123",
    "漢字かな交じり文",
    "ﷺ﷽",
    "\u{feff}\u{200b}\u{200d}",
    "\u{10ffff}\u{fffd}",
    "ß İ ı ŉ ﬁ",
    "<b>&amp;&#x110000;&#55296;&bogus;<i",
    "</span><script>`$(id)`;'\"\\",
    "{\"id\":1,\"p\":",
    "%s%n%%{}{0}",
    "../../../etc/passwd",
    "/",
    "~",
    "file:///%zz%",
    "file://%c3",
    "http://",
    "https://é.example/a?b=c#d",
    "#",
    "#é1234",
    "#ff8fa",
    "#zzzzzz",
    "0",
    "-1",
    "NaN",
    "inf",
    "1e999",
    "99999999999999999999999999",
    "2026-13-45T99:99:99Z",
    "20261231T235960Z",
    ":",
    "a:b:c:",
    "é:é",
    "=",
    "[x",
    "$é",
];

/// An odd text, now and then a huge one.
pub fn text(r: &mut Rng) -> String {
    match r.below(24) {
        0 => r.pick(TEXTS).repeat(40),
        1 => "palabra ".repeat(400),
        2 => "x".repeat(6000),
        3 if r.one_in(12) => "ñ 👨‍👩‍👧‍👦\n".repeat(40_000),
        3 => "a\n".repeat(600),
        4 | 5 => {
            let (a, b) = (*r.pick(TEXTS), *r.pick(TEXTS));
            format!("{a}{b}{a}")
        }
        _ => (*r.pick(TEXTS)).to_owned(),
    }
}

pub fn number(r: &mut Rng) -> Value {
    match r.below(4) {
        0 => (*r.pick(&[0i64, -1, 1, 2, 99, 100, 101, 255, 256, 4096, 65_536, i64::from(i32::MAX), i64::from(i32::MIN), i64::MAX, i64::MIN])).into(),
        1 => (*r.pick(&[1u64 << 31, 1 << 32, 1 << 53, u64::MAX])).into(),
        2 => (*r.pick(&[0.0, -0.0, 0.5, -0.5, 1e-320, 1e19, 1e38, 1e39, 1e308, -1e308, f64::MAX, f64::MIN])).into(),
        // As small as a real one, only another.
        _ => (r.below(200) as i64 - 50).into(),
    }
}

fn anything(r: &mut Rng) -> Value {
    match r.below(8) {
        0 => Value::Null,
        1 => r.one_in(2).into(),
        2 | 3 => number(r),
        4 | 5 => text(r).into(),
        6 => Value::Array((0..r.below(4)).map(|_| anything(r)).collect()),
        _ => serde_json::json!({}),
    }
}

/// Change about one value in `odds`, most of the time for another of its
/// type. 0 leaves it as it is.
pub fn mangle(v: &mut Value, r: &mut Rng, odds: usize) {
    if odds == 0 {
        return;
    }
    if r.one_in(odds) {
        if r.one_in(4) {
            *v = anything(r);
            return;
        }
        match v {
            Value::Bool(b) => *b = !*b,
            Value::Number(_) => *v = number(r),
            Value::String(s) => *s = text(r),
            Value::Null => *v = anything(r),
            Value::Array(a) => match r.below(4) {
                0 => a.clear(),
                1 => a.truncate(1),
                2 if a.len() < 20 => {
                    if let Some(x) = a.first().cloned() {
                        a.extend(std::iter::repeat_n(x, 300));
                    }
                }
                _ => a.reverse(),
            },
            Value::Object(o) => {
                let keys: Vec<String> = o.keys().cloned().collect();
                if !keys.is_empty() {
                    o.remove(r.pick(&keys));
                }
            }
        }
    }
    match v {
        Value::Array(a) => a.iter_mut().take(40).for_each(|x| mangle(x, r, odds)),
        Value::Object(o) => o.values_mut().for_each(|x| mangle(x, r, odds)),
        _ => {}
    }
}

/// Bytes of a real file with some of them changed, repeated or cut off.
pub fn damaged(bytes: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..1 + r.below(8) {
        if out.is_empty() {
            break;
        }
        let i = r.below(out.len());
        match r.below(5) {
            0 => out.truncate(i),
            1 => out[i] = r.next() as u8,
            2 => out[i] = *r.pick(&[0, 0xff, 0x7f, 0x80, b'"', b'\n', b'9', b'-']),
            3 => {
                let end = (i + r.below(64)).min(out.len());
                let piece = out[i..end].to_vec();
                out.splice(i..i, piece);
            }
            _ => {
                let end = (i + r.below(64)).min(out.len());
                out.drain(i..end);
            }
        }
    }
    out
}

/// `n` damaged copies of a text, plus the odd texts by themselves.
pub fn texts_like(sample: &str, n: usize) -> impl Iterator<Item = String> + '_ {
    let mut r = Rng::new(sample.len() as u64 + 3);
    let one = move |i: usize| match i {
        i if i < TEXTS.len() => TEXTS[i].to_owned(),
        i if i % 3 == 0 => {
            // An odd text in the place of a piece of it.
            let cut: Vec<&str> = sample.splitn(2 + r.below(12), ['\n', ' ', ':', '=', ',', ';', '"']).collect();
            let at = r.below(cut.len());
            let odd = text(&mut r);
            cut.iter().enumerate().map(|(i, c)| if i == at { odd.as_str() } else { c }).collect::<Vec<_>>().join("\n")
        }
        _ => String::from_utf8_lossy(&damaged(sample.as_bytes(), &mut r)).into_owned(),
    };
    (0..TEXTS.len() + n).map(one)
}
