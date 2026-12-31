//! Sums typed in the launcher: `12*3+1`, `200 + 15%`, `2^10`, `sqrt 2`,
//! `15% of 80`, `10 km to mi`, `72 f a c`. English and Spanish words.
//! Nothing to calculate (a name, a lone number) is not a result.

/// What was typed, tidied up, and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub sum: String,
    /// To read: `1,234.5 km`.
    pub shown: String,
    /// To paste: `1234.5`.
    pub plain: String,
}

pub fn answer(text: &str) -> Option<Answer> {
    let text = text.trim().trim_start_matches('=').trim();
    if text.is_empty() || text.len() > 200 {
        return None;
    }
    if let Some(a) = convert(text) {
        return Some(a);
    }
    let tokens = tokens(text)?;
    if !tokens.iter().any(|t| matches!(t, Token::Num(..) | Token::Word(_))) {
        return None;
    }
    // "42" is not a sum.
    let (value, did) = Parser { t: &tokens, at: 0, did: false, depth: 0 }.all()?;
    if !did || !value.is_finite() {
        return None;
    }
    let plain = number(value);
    Some(Answer { sum: text.into(), shown: grouped(&plain), plain })
}

// ---------------------------------------------------------------- numbers

/// Twelve significant digits, without a tail of zeros.
fn number(v: f64) -> String {
    let a = v.abs();
    if a < 1e-15 {
        return "0".into();
    }
    if !(1e-6..1e15).contains(&a) {
        let s = format!("{v:.8e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}e{e}");
    }
    let whole = a.log10().floor() as i32 + 1;
    let s = format!("{v:.*}", (12 - whole).clamp(0, 12) as usize);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn grouped(s: &str) -> String {
    if s.contains('e') {
        return s.into();
    }
    let (sign, s) = s.strip_prefix('-').map_or(("", s), |r| ("-", r));
    let (whole, rest) = s.find('.').map_or((s, ""), |i| s.split_at(i));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + rest
}

// ---------------------------------------------------------------- words

#[derive(Clone, Copy, Debug)]
enum Token {
    /// The flag: written in another base, so showing it is already a result.
    Num(f64, bool),
    Const(f64),
    /// `+ - * / ^ % ! ( )` and `o` for "of".
    Op(char),
    Word(fn(f64) -> f64),
}

fn word(w: &str) -> Option<Token> {
    let f: fn(f64) -> f64 = match w {
        "sqrt" | "raiz" | "raíz" => f64::sqrt,
        "cbrt" => f64::cbrt,
        "sin" | "sen" => |v| v.sin(),
        "cos" => |v| v.cos(),
        "tan" => |v| v.tan(),
        "asin" => |v| v.asin(),
        "acos" => |v| v.acos(),
        "atan" => |v| v.atan(),
        "ln" => f64::ln,
        "log" | "log10" => f64::log10,
        "log2" => f64::log2,
        "exp" => f64::exp,
        "abs" => f64::abs,
        "round" => f64::round,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "pi" => return Some(Token::Const(std::f64::consts::PI)),
        "tau" => return Some(Token::Const(std::f64::consts::TAU)),
        "e" => return Some(Token::Const(std::f64::consts::E)),
        "x" => return Some(Token::Op('*')),
        "mod" => return Some(Token::Op('m')),
        "of" | "de" => return Some(Token::Op('o')),
        _ => return None,
    };
    Some(Token::Word(f))
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let c: Vec<char> = text.to_lowercase().chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '0' && matches!(c.get(i + 1), Some('x' | 'b' | 'o')) && c.get(i + 2).is_some_and(|d| d.is_ascii_hexdigit()) {
            let base = match c[i + 1] {
                'x' => 16,
                'b' => 2,
                _ => 8,
            };
            let end = (i + 2..c.len()).find(|&k| !c[k].is_ascii_alphanumeric()).unwrap_or(c.len());
            let digits: String = c[i + 2..end].iter().collect();
            out.push(Token::Num(u64::from_str_radix(&digits, base).ok()? as f64, true));
            i = end;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let (v, end) = decimal(&c, i)?;
            out.push(Token::Num(v, false));
            i = end;
        } else if ch.is_alphabetic() {
            let end = (i..c.len()).find(|&k| !c[k].is_alphanumeric()).unwrap_or(c.len());
            let w: String = c[i..end].iter().collect();
            // `3x4`: the letter is glued to the number after it.
            if ch == 'x' && matches!(out.last(), Some(Token::Num(..))) && c.get(i + 1).is_some_and(char::is_ascii_digit) {
                out.push(Token::Op('*'));
                i += 1;
                continue;
            }
            out.push(word(&w)?);
            i = end;
        } else {
            out.push(Token::Op(match ch {
                '+' | '%' | '^' | '!' | '(' | ')' => ch,
                '-' | '−' | '–' => '-',
                '*' if c.get(i + 1) == Some(&'*') => {
                    i += 1;
                    '^'
                }
                '*' | '×' | '·' => '*',
                '/' | '÷' => '/',
                '²' | '³' => {
                    out.push(Token::Op('^'));
                    out.push(Token::Num(if ch == '²' { 2.0 } else { 3.0 }, false));
                    i += 1;
                    continue;
                }
                'π' => {
                    out.push(Token::Const(std::f64::consts::PI));
                    i += 1;
                    continue;
                }
                '√' => {
                    out.push(Token::Word(f64::sqrt));
                    i += 1;
                    continue;
                }
                _ => return None,
            }));
            i += 1;
        }
    }
    Some(out)
}

/// `1234.5`, `1,234.5` and `3,5` (a comma before exactly three digits
/// groups thousands; any other is a decimal point), `1.5e3`.
fn decimal(c: &[char], from: usize) -> Option<(f64, usize)> {
    let digits = |i: usize| c[i.min(c.len())..].iter().take_while(|d| d.is_ascii_digit()).count();
    let mut s = String::new();
    let mut i = from;
    let mut point = false;
    while i < c.len() {
        match c[i] {
            d if d.is_ascii_digit() => s.push(d),
            '.' if !point => {
                point = true;
                s.push('.');
            }
            ',' if !point && digits(i + 1) == 3 => {}
            ',' if !point && digits(i + 1) > 0 => {
                point = true;
                s.push('.');
            }
            // `1.5e3`, but not the `e` of `2e` or a word.
            'e' if digits(i + 1) > 0 || (matches!(c.get(i + 1), Some('-' | '+')) && digits(i + 2) > 0) => {
                s.push('e');
                if !c[i + 1].is_ascii_digit() {
                    i += 1;
                    s.push(c[i]);
                }
                let n = digits(i + 1);
                s.extend(&c[i + 1..=i + n]);
                i += n + 1;
                break;
            }
            _ => break,
        }
        i += 1;
    }
    Some((s.parse().ok()?, i))
}

// ---------------------------------------------------------------- sums

struct Parser<'a> {
    t: &'a [Token],
    at: usize,
    /// Something was calculated.
    did: bool,
    depth: u32,
}

/// A value, and whether it was a bare percentage (`15%`).
type Value = Option<(f64, bool)>;

impl Parser<'_> {
    fn all(mut self) -> Option<(f64, bool)> {
        // Half typed: `12 +`, `3 * (`.
        while let [rest @ .., last] = self.t {
            let open = matches!(last, Token::Op('+' | '-' | '*' | '/' | '^' | '(' | 'm' | 'o') | Token::Word(_));
            if !open {
                break;
            }
            self.t = rest;
        }
        if matches!(self.t, [Token::Num(_, true)]) {
            self.did = true;
        }
        let v = self.sum()?.0;
        (self.at == self.t.len()).then_some((v, self.did))
    }

    fn peek(&self) -> Option<Token> {
        self.t.get(self.at).copied()
    }
    fn op(&mut self, any: &[char]) -> Option<char> {
        match self.peek() {
            Some(Token::Op(c)) if any.contains(&c) => {
                self.at += 1;
                Some(c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Value {
        let (mut v, mut percent) = self.product()?;
        while let Some(o) = self.op(&['+', '-']) {
            let (b, p) = self.product()?;
            // `200 + 15%` is 15 % of the 200.
            let b = if p && !percent { v * b } else { b };
            v = if o == '+' { v + b } else { v - b };
            percent &= p;
            self.did = true;
        }
        Some((v, percent))
    }

    fn product(&mut self) -> Value {
        let (mut v, mut percent) = self.sign()?;
        loop {
            if let Some(o) = self.op(&['*', '/', 'm', 'o']) {
                let b = self.sign()?.0;
                v = match o {
                    '/' => v / b,
                    'm' => v.rem_euclid(b),
                    _ => v * b,
                };
            } else if matches!(self.peek(), Some(Token::Op('(') | Token::Const(_) | Token::Word(_))) {
                // `2(3+4)`, `2 pi`.
                v *= self.power()?.0;
            } else {
                return Some((v, percent));
            }
            percent = false;
            self.did = true;
        }
    }

    fn sign(&mut self) -> Value {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let r = match self.op(&['-', '+']) {
            Some('-') => self.sign().map(|(v, p)| (-v, p)),
            Some(_) => self.sign(),
            None => self.power(),
        };
        self.depth -= 1;
        r
    }

    /// `2^3^2` = 2^9 and `-2^2` = -4.
    fn power(&mut self) -> Value {
        let (v, p) = self.after()?;
        if self.op(&['^']).is_some() {
            self.did = true;
            let e = self.sign()?.0;
            return Some((v.powf(e), false));
        }
        Some((v, p))
    }

    fn after(&mut self) -> Value {
        let mut v = self.atom()?;
        let mut percent = false;
        loop {
            if self.op(&['%']).is_some() {
                // `17 % 5` is a remainder, not a percentage.
                percent = !matches!(self.peek(), Some(Token::Num(..)));
                v = if percent { v / 100.0 } else { v.rem_euclid(self.atom()?) };
                self.did = true;
            } else if self.op(&['!']).is_some() {
                if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                    return None;
                }
                v = (1..=v as u32).map(f64::from).product();
                self.did = true;
            } else {
                return Some((v, percent));
            }
        }
    }

    fn atom(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let v = match self.peek()? {
            Token::Num(v, _) | Token::Const(v) => {
                self.at += 1;
                v
            }
            Token::Op('(') => {
                self.at += 1;
                let v = self.sum()?.0;
                // The last ones may still be missing.
                if self.op(&[')']).is_none() && self.at != self.t.len() {
                    return None;
                }
                v
            }
            Token::Word(f) => {
                self.at += 1;
                self.did = true;
                // `sqrt 2 * 3` is (sqrt 2) * 3.
                f(self.power()?.0)
            }
            Token::Op(_) => return None,
        };
        self.depth -= 1;
        Some(v)
    }
}

// ---------------------------------------------------------------- units

/// What the unit measures, how many of the base one it is, how it is
/// written, and the names it is known by.
type Unit = (char, f64, &'static str, &'static [&'static str]);

const UNITS: &[Unit] = &[
    ('l', 1e-3, "mm", &["mm", "millimeter", "millimeters", "milimetro", "milimetros"]),
    ('l', 1e-2, "cm", &["cm", "centimeter", "centimeters", "centimetro", "centimetros"]),
    ('l', 1.0, "m", &["m", "meter", "meters", "metro", "metros"]),
    ('l', 1e3, "km", &["km", "kms", "kilometer", "kilometers", "kilometro", "kilometros"]),
    ('l', 0.0254, "in", &["in", "inch", "inches", "\"", "pulgada", "pulgadas", "plg"]),
    ('l', 0.3048, "ft", &["ft", "foot", "feet", "'", "pie", "pies"]),
    ('l', 0.9144, "yd", &["yd", "yard", "yards", "yarda", "yardas"]),
    ('l', 1609.344, "mi", &["mi", "mile", "miles", "milla", "millas"]),
    ('l', 1852.0, "nmi", &["nmi"]),
    ('w', 1e-6, "mg", &["mg", "miligramo", "miligramos"]),
    ('w', 1e-3, "g", &["g", "gr", "gram", "grams", "gramo", "gramos"]),
    ('w', 1.0, "kg", &["kg", "kgs", "kilo", "kilos", "kilogram", "kilograms", "kilogramo", "kilogramos"]),
    ('w', 1e3, "t", &["t", "ton", "tons", "tonne", "tonnes", "tonelada", "toneladas"]),
    ('w', 0.028_349_523_125, "oz", &["oz", "ounce", "ounces", "onza", "onzas"]),
    ('w', 0.453_592_37, "lb", &["lb", "lbs", "pound", "pounds", "libra", "libras"]),
    ('v', 1e-3, "ml", &["ml", "mililitro", "mililitros", "milliliter", "milliliters"]),
    ('v', 1.0, "L", &["l", "lt", "lts", "liter", "liters", "litro", "litros"]),
    ('v', 3.785_411_784, "gal", &["gal", "gallon", "gallons", "galon", "galones"]),
    ('v', 0.236_588_236_5, "cup", &["cup", "cups", "taza", "tazas"]),
    ('v', 0.029_573_529_562_5, "fl oz", &["floz", "fl"]),
    ('v', 0.014_786_764_781_25, "tbsp", &["tbsp", "cucharada", "cucharadas"]),
    ('v', 0.004_928_921_593_75, "tsp", &["tsp", "cucharadita", "cucharaditas"]),
    ('s', 1.0, "m/s", &["m/s", "mps"]),
    ('s', 1.0 / 3.6, "km/h", &["km/h", "kmh", "kph"]),
    ('s', 0.447_04, "mph", &["mph", "mi/h"]),
    ('s', 1852.0 / 3600.0, "kn", &["kn", "knot", "knots", "nudo", "nudos"]),
    ('d', 0.125, "bit", &["bit", "bits"]),
    ('d', 125.0, "kbit", &["kbit", "kbits", "kbps"]),
    ('d', 125e3, "Mbit", &["mbit", "mbits", "mbps"]),
    ('d', 125e6, "Gbit", &["gbit", "gbits", "gbps"]),
    ('d', 1.0, "B", &["b", "byte", "bytes"]),
    ('d', 1e3, "KB", &["kb"]),
    ('d', 1e6, "MB", &["mb", "mega", "megas"]),
    ('d', 1e9, "GB", &["gb", "giga", "gigas"]),
    ('d', 1e12, "TB", &["tb", "tera", "teras"]),
    ('d', 1024.0, "KiB", &["kib"]),
    ('d', 1_048_576.0, "MiB", &["mib"]),
    ('d', 1_073_741_824.0, "GiB", &["gib"]),
    ('d', 1_099_511_627_776.0, "TiB", &["tib"]),
    ('t', 1e-3, "ms", &["ms"]),
    ('t', 1.0, "s", &["s", "sec", "secs", "second", "seconds", "seg", "segundo", "segundos"]),
    ('t', 60.0, "min", &["min", "mins", "minute", "minutes", "minuto", "minutos"]),
    ('t', 3600.0, "h", &["h", "hr", "hrs", "hour", "hours", "hora", "horas"]),
    ('t', 86_400.0, "d", &["d", "day", "days", "dia", "dias"]),
    ('t', 604_800.0, "wk", &["wk", "week", "weeks", "semana", "semanas"]),
    ('t', 31_557_600.0, "yr", &["yr", "year", "years", "año", "años", "ano", "anos"]),
    ('a', 1.0, "m²", &["m2", "m²"]),
    ('a', 1e6, "km²", &["km2", "km²"]),
    ('a', 1e4, "ha", &["ha", "hectare", "hectares", "hectarea", "hectareas"]),
    ('a', 4_046.856_422_4, "ac", &["ac", "acre", "acres"]),
    ('a', 0.092_903_04, "ft²", &["ft2", "ft²", "sqft"]),
    ('g', 1.0, "rad", &["rad", "radian", "radians", "radianes"]),
    ('g', std::f64::consts::PI / 180.0, "°", &["deg", "°", "degree", "degrees", "grados"]),
    // Kelvin: `temperature` moves the zero.
    ('k', 1.0, "K", &["k", "kelvin"]),
    ('k', 1.0, "°C", &["c", "°c", "celsius", "centigrados"]),
    ('k', 5.0 / 9.0, "°F", &["f", "°f", "fahrenheit"]),
];

fn unit(name: &str) -> Option<&'static Unit> {
    let name: String = super::apps::fold(name).into_iter().collect();
    // `Mb` and `MB` are not told apart: bytes are what is meant.
    UNITS.iter().find(|u| u.3.contains(&name.as_str()) || (name == "ano" && u.2 == "yr"))
}

/// Kelvin at the zero of the scale.
fn zero(u: &Unit) -> f64 {
    match u.2 {
        "°C" => 273.15,
        "°F" => 459.67 * 5.0 / 9.0,
        _ => 0.0,
    }
}

/// `10 km to mi`, `5'` + `en cm`, `(3+2) gb in mb`.
fn convert(text: &str) -> Option<Answer> {
    let low = text.to_lowercase();
    let (left, to) = [" to ", " in ", " a ", " en ", " as ", "->", "=", " → "]
        .iter()
        .filter_map(|w| low.rsplit_once(w))
        .filter_map(|(l, r)| Some((l.trim(), unit(r.trim())?)))
        .next()?;
    // The unit is the last word of the left side, glued to the number or not.
    let cut = left
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphabetic() || matches!(c, '/' | '°' | '"' | '\'' | '²') || (*c == '2' && left.ends_with('2')))
        .last()?
        .0;
    let (amount, from) = (left[..cut].trim(), unit(left[cut..].trim())?);
    if from.0 != to.0 || from.2 == to.2 {
        return None;
    }
    let tokens = tokens(amount)?;
    let v = match tokens.as_slice() {
        [Token::Num(v, _)] => *v,
        t => Parser { t, at: 0, did: false, depth: 0 }.all()?.0,
    };
    let value = (v * from.1 + zero(from) - zero(to)) / to.1;
    if !value.is_finite() {
        return None;
    }
    // Not more digits than anyone reads: 6.21371 mi.
    let whole = if value == 0.0 { 1 } else { value.abs().log10().floor() as i32 + 1 };
    let p = 10f64.powi((7 - whole).clamp(0, 12));
    let plain = number((value * p).round() / p);
    Some(Answer { sum: format!("{} {}", grouped(&number(v)), from.2), shown: format!("{} {}", grouped(&plain), to.2), plain })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(s: &str) -> Option<String> {
        answer(s).map(|a| a.plain)
    }

    #[test]
    fn sums() {
        for (s, r) in [
            ("1+1", "2"),
            ("=2+2", "4"),
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("2^10", "1024"),
            ("2**3**2", "512"),
            ("-2^2", "-4"),
            ("10/4", "2.5"),
            ("0.1+0.2", "0.3"),
            ("1/3", "0.333333333333"),
            ("3x4", "12"),
            ("3 x 4", "12"),
            ("6 × 7 ÷ 2", "21"),
            ("2(3+4)", "14"),
            ("2 pi", "6.28318530718"),
            ("sqrt 16", "4"),
            ("raíz(9)*2", "6"),
            ("3²+1", "10"),
            ("5!", "120"),
            ("1,234 + 1", "1235"),
            ("1,5 + 1", "2.5"),
            ("1.5e3 * 2", "3000"),
            ("0xff", "255"),
            ("0xff + 0b1", "256"),
            ("17 mod 5", "2"),
            ("17 % 5", "2"),
            ("1000000 * 1000000000000", "1e18"),
            ("1/1000000000", "1e-9"),
        ] {
            assert_eq!(of(s).as_deref(), Some(r), "{s}");
        }
        assert_eq!(answer("1234567*2").unwrap().shown, "2,469,134");
    }

    #[test]
    fn percentages() {
        for (s, r) in [
            ("200 + 15%", "230"),
            ("200 - 15%", "170"),
            ("200*15%", "30"),
            ("15% of 80", "12"),
            ("15% de 80", "12"),
            ("50%", "0.5"),
            ("10% + 5%", "0.15"),
        ] {
            assert_eq!(of(s).as_deref(), Some(r), "{s}");
        }
    }

    #[test]
    fn while_it_is_being_typed() {
        for (s, r) in [("12+3+", "15"), ("2*(3+4", "14"), ("5+5*(", "10"), ("sqrt(16", "4")] {
            assert_eq!(of(s).as_deref(), Some(r), "{s}");
        }
    }

    #[test]
    fn not_a_sum() {
        for s in [
            "", "42", "pi", "e", "firefox", "7-zip", "c++", "5+", "-3", "1/0", "2 3", "(", "))", "10.10.11.5", "a4", "x", "%", "200!",
            "mod", "de", "=", "3d", "exe", "log",
        ] {
            assert_eq!(answer(s), None, "{s}");
        }
        assert_eq!(answer(&"(".repeat(150)), None);
        assert_eq!(answer(&format!("1{}", "-".repeat(120))), None);
        assert_eq!(answer(&format!("{}1", "-".repeat(120))), None, "no stack to run out of");
    }

    #[test]
    fn units() {
        let shown = |s: &str| answer(s).map(|a| a.shown);
        for (s, r) in [
            ("10 km to mi", "6.213712 mi"),
            ("10km a millas", "6.213712 mi"),
            ("72 f a c", "22.22222 °C"),
            ("100 c in f", "212 °F"),
            ("0 k to c", "-273.15 °C"),
            ("6 ft en cm", "182.88 cm"),
            ("5 lb = kg", "2.267962 kg"),
            ("1 gib in mb", "1,073.742 MB"),
            ("(1+1) h en minutos", "120 min"),
            ("100 mbps to mb", "12.5 MB"),
            ("90 km/h -> m/s", "25 m/s"),
            ("3 m2 to ft2", "32.29173 ft²"),
            ("2 días a horas", "48 h"),
            ("1 año a días", "365.25 d"),
        ] {
            assert_eq!(shown(s).as_deref(), Some(r), "{s}");
        }
        for s in ["10 km to kg", "km to mi", "10 to mi", "notes to self", "3 in", "10 km to km", "welcome in c"] {
            assert_eq!(shown(s), None, "{s}");
        }
        assert_eq!(answer("10 km to mi").unwrap().sum, "10 km");
    }

    #[test]
    fn nothing_typed_breaks_it() {
        for sample in ["200 + 15% * (3,5 - 2^3^2)! / 1.5e3 mod 7", "0x1f + 0b11 x 3 sqrt pi", "10 km/h to mph", "72°f a °c", "5'2 en cm"] {
            for text in crate::garbage::texts_like(sample, 500) {
                answer(&text);
            }
        }
        for deep in ["(", "-", "2^", "sqrt ", "2(", "!", "%"] {
            for n in [1, 60, 100, 199] {
                answer(&format!("1{}1", deep.repeat(n)));
                answer(&deep.repeat(n / deep.len()));
            }
        }
    }
}
