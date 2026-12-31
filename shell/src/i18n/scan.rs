//! Reads the code of the bar looking for what a person reads: every string
//! outside the comments and the tests, with what is around it. Only for the
//! tests (`super::tests`), and only std, so that `rustc` alone builds it.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// A string, with the escapes undone.
    Str(String),
    Word(String),
    Punct(char),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub line: usize,
    pub tok: Tok,
}

impl Token {
    pub fn str(&self) -> Option<&str> {
        match &self.tok {
            Tok::Str(s) => Some(s),
            _ => None,
        }
    }
    fn is(&self, c: char) -> bool {
        self.tok == Tok::Punct(c)
    }
    fn word(&self) -> Option<&str> {
        match &self.tok {
            Tok::Word(s) => Some(s),
            _ => None,
        }
    }
}

/// The words, strings and signs of a Rust file. Comments are gone.
pub fn tokens(code: &str) -> Vec<Token> {
    let c: Vec<char> = code.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let (mut i, mut line, mut out) = (0, 1, Vec::new());
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            line += 1;
            i += 1;
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && at(i + 1) == '/' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && at(i + 1) == '*' {
            let mut deep = 0;
            loop {
                match (at(i), at(i + 1)) {
                    ('/', '*') => (deep, i) = (deep + 1, i + 2),
                    ('*', '/') => (deep, i) = (deep - 1, i + 2),
                    (n, _) => {
                        line += usize::from(n == '\n');
                        i += 1;
                    }
                }
                if deep == 0 || i >= c.len() {
                    break;
                }
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            let from = i;
            while at(i).is_alphanumeric() || at(i) == '_' {
                i += 1;
            }
            let word: String = c[from..i].iter().collect();
            let raw = matches!(word.as_str(), "r" | "br" | "cr") && matches!(at(i), '"' | '#');
            if raw {
                let hashes = c[i..].iter().take_while(|&&x| x == '#').count();
                if at(i + hashes) == '"' {
                    let (start, begins) = (i + hashes + 1, line);
                    let mut j = start;
                    while j < c.len() && !(c[j] == '"' && (1..=hashes).all(|k| at(j + k) == '#')) {
                        line += usize::from(c[j] == '\n');
                        j += 1;
                    }
                    out.push(Token { line: begins, tok: Tok::Str(c[start..j.min(c.len())].iter().collect()) });
                    i = j + 1 + hashes;
                    continue;
                }
            }
            // b"…" and c"…" are bytes for a program, not words for a person.
            if matches!(word.as_str(), "b" | "c") && at(i) == '"' {
                let (_, next, lines) = string(&c, i + 1);
                (i, line) = (next, line + lines);
                continue;
            }
            out.push(Token { line, tok: Tok::Word(word) });
        } else if ch == '"' {
            let (text, next, lines) = string(&c, i + 1);
            out.push(Token { line, tok: Tok::Str(text) });
            (i, line) = (next, line + lines);
        } else if ch == '\'' {
            // A letter ('x', '\n', '\u{1f}') or a lifetime ('a).
            if at(i + 1) == '\\' {
                i += 3;
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if at(i + 2) == '\'' {
                i += 3;
            } else {
                i += 1;
            }
        } else {
            out.push(Token { line, tok: Tok::Punct(ch) });
            i += 1;
        }
    }
    out
}

/// The string that starts at `i`, where it ends and how many lines it took.
fn string(c: &[char], mut i: usize) -> (String, usize, usize) {
    let (mut text, mut lines) = (String::new(), 0);
    while i < c.len() && c[i] != '"' {
        if c[i] != '\\' {
            lines += usize::from(c[i] == '\n');
            text.push(c[i]);
            i += 1;
            continue;
        }
        i += 1;
        match c.get(i) {
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('u') => {
                let hex: String = c[i + 2..].iter().take_while(|&&x| x != '}').collect();
                text.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                i += hex.len() + 2;
            }
            Some('\n') => {
                lines += 1;
                while c.get(i + 1).is_some_and(|x| x.is_whitespace()) {
                    i += 1;
                    lines += usize::from(c[i] == '\n');
                }
            }
            Some(&x) => text.push(x),
            None => {}
        }
        i += 1;
    }
    (text, i + 1, lines)
}

/// Without what only the tests build: `#[cfg(test)]` and `#[test]` with the
/// thing they are over. The second list is the files of its test modules.
pub fn shipped(t: Vec<Token>) -> (Vec<Token>, Vec<String>) {
    let (mut out, mut tests, mut i) = (Vec::with_capacity(t.len()), Vec::new(), 0);
    while i < t.len() {
        if !(t[i].is('#') && t.get(i + 1).is_some_and(|x| x.is('['))) {
            out.push(t[i].clone());
            i += 1;
            continue;
        }
        let close = closes(&t, i + 1);
        let words: Vec<&str> = t[i..close].iter().filter_map(Token::word).collect();
        let only_tests = words == ["test"] || words.first() == Some(&"cfg") && words.contains(&"test") && !words.contains(&"not") && !words.contains(&"any");
        if !only_tests {
            // The attributes themselves are read by nobody (doc, serde…).
            i = close + 1;
            continue;
        }
        i = close + 1;
        // More attributes, and then up to its `;` or its block.
        while t.get(i).is_some_and(|x| x.is('#')) {
            i = closes(&t, i + 1) + 1;
        }
        let from = i;
        let mut deep = 0i32;
        while i < t.len() {
            match &t[i].tok {
                Tok::Punct('(' | '[') => deep += 1,
                Tok::Punct(')' | ']') => deep -= 1,
                Tok::Punct('{') if deep == 0 => {
                    i = closes(&t, i);
                    // `let x = {…};`, `Foo {…},`
                    if t.get(i + 1).is_some_and(|x| x.is(';') || x.is(',')) {
                        i += 1;
                    }
                    break;
                }
                Tok::Punct(';' | ',') if deep == 0 => break,
                _ => {}
            }
            if deep < 0 {
                i -= 1;
                break;
            }
            i += 1;
        }
        let what: Vec<&str> = t[from..i.min(t.len())].iter().filter_map(Token::word).collect();
        if let Some(m) = what.iter().position(|w| *w == "mod") {
            if t.get(i).is_some_and(|x| x.is(';')) {
                tests.extend(what.get(m + 1).map(|w| (*w).to_owned()));
            }
        }
        i += 1;
    }
    (out, tests)
}

/// Where what opens at `i` closes.
fn closes(t: &[Token], i: usize) -> usize {
    let mut deep = 0;
    for (k, x) in t.iter().enumerate().skip(i) {
        match x.tok {
            Tok::Punct('(' | '[' | '{') => deep += 1,
            Tok::Punct(')' | ']' | '}') => {
                deep -= 1;
                if deep == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    t.len().saturating_sub(1)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Through the mechanism: `tr("es", "en")`, `either(…)`, a pair of a table.
    Pair(String, String),
    /// Alone.
    One(String),
}

#[derive(Clone, Debug)]
pub struct Found {
    pub file: String,
    pub line: usize,
    /// What it is given to: the name before the parenthesis it is in.
    pub to: String,
    pub said: Said,
}

/// Two strings one after the other are a pair when they are the two of `tr`
/// or all the text of a `(…)` or of a call: `(…, "Sonido", "Sound", …)`.
fn paired(a: &str, b: &str, call: &str) -> bool {
    call.ends_with("tr") || prose(a) && prose(b) && (spanish(a) || a.to_lowercase() != b.to_lowercase() || a == b)
}

/// The English two of `("es", "es"), ("en", "en")`, from the first.
fn counted(t: &[Token], i: usize) -> Option<[&str; 2]> {
    let sign = |k: usize, c: char| t.get(i + k).is_some_and(|x| x.is(c));
    let four = i > 0 && t[i - 1].is('(') && sign(1, ',') && sign(3, ')') && sign(4, ',') && sign(5, '(') && sign(7, ',') && sign(9, ')');
    let word = |k: usize| t.get(i + k).and_then(Token::str);
    four.then(|| Some([word(6)?, word(8)?])).flatten().filter(|_| word(2).is_some())
}

pub fn found(file: &str, t: &[Token]) -> Vec<Found> {
    let mut out = Vec::new();
    // The name before each thing that is open.
    let mut open: Vec<String> = Vec::new();
    let mut i = 0;
    while i < t.len() {
        match &t[i].tok {
            Tok::Punct(c @ ('(' | '[' | '{')) => {
                let mut k = i;
                // A macro's `!`.
                if k > 0 && t[k - 1].is('!') {
                    k -= 1;
                }
                let name = k.checked_sub(1).and_then(|k| t[k].word()).filter(|_| *c != '{').unwrap_or("");
                open.push(name.to_owned());
            }
            Tok::Punct(')' | ']' | '}') => drop(open.pop()),
            Tok::Str(a) => {
                let to = open.last().cloned().unwrap_or_default();
                let place = |said| Found { file: file.to_owned(), line: t[i].line, to: to.clone(), said };
                // `count(n, ("ventana", "ventanas"), ("window", "windows"))`.
                let whole = open.get(open.len().wrapping_sub(2)).cloned().unwrap_or_default();
                if let Some([one, many]) = counted(t, i).filter(|_| whole.starts_with("count")) {
                    out.extend([(a.as_str(), one), (t[i + 2].str().unwrap_or(""), many)].map(|(es, en)| Found { to: whole.clone(), ..place(Said::Pair(es.to_owned(), en.to_owned())) }));
                    i += 9;
                    continue;
                }
                // `Section { es: "Barra", en: "Bar" }`.
                let field = |k: usize, name: &str| t.get(k).and_then(Token::word) == Some(name) && t.get(k + 1).is_some_and(|x| x.is(':'));
                if i > 1 && field(i - 2, "es") && field(i + 2, "en") {
                    if let Some(b) = t.get(i + 4).and_then(Token::str) {
                        out.push(place(Said::Pair(a.clone(), b.to_owned())));
                        i += 5;
                        continue;
                    }
                }
                let next = t.get(i + 1).filter(|x| x.is(',')).and_then(|_| t.get(i + 2)).and_then(Token::str);
                let said = match next {
                    Some(b) if paired(a, b, &to) => {
                        i += 2;
                        Said::Pair(a.clone(), b.to_owned())
                    }
                    _ => Said::One(a.clone()),
                };
                out.push(Found { file: file.to_owned(), line: t[i].line, to, said });
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Something with a word a person reads, not a name for a program: no
/// `snake_case`, path, url, `--option` nor format alone.
pub fn prose(s: &str) -> bool {
    let bare = without_holes(s);
    let letters = bare.chars().filter(|c| c.is_alphabetic()).count();
    letters > 1
        && !bare.contains('_')
        && !bare.trim_start().starts_with(['/', '-', '<', '$', '@', '.'])
        && !(bare.starts_with('#') && !bare.starts_with("# "))
        && !bare.contains("://")
        && (bare.trim().contains(' ') || bare.trim().chars().next().is_some_and(char::is_uppercase) || !bare.is_ascii())
}

/// Without the `{…}` of a format.
pub fn without_holes(s: &str) -> String {
    let (mut out, mut deep) = (String::new(), 0);
    for c in s.chars() {
        match c {
            '{' => deep += 1,
            '}' => deep = (deep - 1i32).max(0),
            _ if deep == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

const LETTERS: &str = "áéíóúñü¿¡ÁÉÍÓÚÑÜ";
/// Words that are Spanish and no English one, nor of a program.
const WORDS: &[&str] = &[
    "abrir", "abre", "activar", "activado", "actualizar", "actualizaciones", "agregar", "ahora", "ajustes", "al", "ancho", "apagar", "apagado", "aplicar", "archivo",
    "archivos", "arriba", "abajo", "atajo", "atajos", "barra", "bloquear", "borrar", "brillo", "buscar", "buscando", "calidad", "cambiar", "cambia", "cambios", "cancelar",
    "carpeta", "captura", "cerrar", "cierra", "ciudad", "claro", "clave", "conectar", "conectado", "conectando", "con", "copiar", "copiado", "cuando", "de", "del", "demasiado", "derecha",
    "descartar", "descargar", "deshacer", "desde", "disco", "dispositivo", "duerme", "el", "elegir", "ella", "en", "encendido", "encender", "enfocar", "entrada", "equipo", "error al", "es", "escribe", "escritorio",
    "ese", "esta", "este", "esto", "fondo", "fondos", "formato", "fue", "grabar", "grabando", "guardar", "guardado", "hay", "hora", "hoy", "idioma", "iniciar", "izquierda",
    "la", "lanzador", "las", "limpiar", "listo", "lleno", "los", "lugar", "mover", "mueve", "muestra", "mostrar", "nada", "ninguna", "ninguno", "nombre", "nueva", "nuevo", "ocultar", "otra", "otro",
    "oscuro", "pantalla", "para", "pausa", "pegar", "perfil", "permiso", "por", "prueba", "pulsa", "puede", "pudo", "que", "quitar", "raya", "recorte", "red", "redes", "reiniciar", "reintentar", "reloj", "salida",
    "salir", "se", "segundo", "segundos", "seguir", "siguiente", "sin", "solo", "sonido", "subir", "bajar", "su", "suspender", "tablero", "tarde", "teclado", "tema", "tiempo", "todas", "todo", "todos", "traer", "un", "una",
    "usar", "vacío", "ventana", "ventanas", "ver", "volumen", "volver", "ya", "zona",
];

/// Whether a person would say this text is Spanish. It is a guess: a letter
/// or a word that only Spanish has. "Error", "Color" or "Final" alone pass.
pub fn spanish(s: &str) -> bool {
    let bare = without_holes(s);
    if bare.contains(|c| LETTERS.contains(c)) {
        return true;
    }
    let words = bare.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/' && c != '.').map(|w| w.trim_matches('.'));
    words.map(str::to_lowercase).any(|w| WORDS.contains(&w.as_str()))
}

/// Every string of the program under `src`, without its tests.
pub fn all(src: &Path) -> Vec<Found> {
    let mut files = Vec::new();
    walk(src, &mut files);
    files.sort();
    let read: Vec<(PathBuf, Vec<Token>, Vec<String>)> = files
        .into_iter()
        .map(|f| {
            let (t, tests) = shipped(tokens(&std::fs::read_to_string(&f).unwrap()));
            (f, t, tests)
        })
        .collect();
    let mut skip: Vec<PathBuf> = Vec::new();
    for (f, _, tests) in &read {
        // `a/mod.rs` has its modules in `a/`, `a.rs` too.
        let dir = if f.file_name().is_some_and(|n| n == "mod.rs" || n == "lib.rs" || n == "main.rs") { f.parent().unwrap().to_owned() } else { f.with_extension("") };
        skip.extend(tests.iter().flat_map(|m| [dir.join(m), dir.join(format!("{m}.rs"))]));
    }
    let shown = |f: &Path| f.strip_prefix(src).unwrap_or(f).display().to_string();
    read.iter().filter(|(f, ..)| !skip.iter().any(|s| f.starts_with(s))).flat_map(|(f, t, _)| found(&shown(f), t)).collect()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}
