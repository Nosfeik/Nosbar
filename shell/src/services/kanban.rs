//! The notch's board on disk: `~/.local/share/nosbar/kanban.json`.
//!
//! ```json
//! { "todo": [{"text": "Call the bank", "color": "pink"}], "doing": [], "done": [] }
//! ```
//!
//! Every change is written at once (temporary file, fsync, rename), with a
//! copy in `kanban.json.bak`. The file can be edited by hand: it is read
//! again each time the board opens, a card may be just its text, and what
//! this version doesn't know is written back. Nothing written by hand is
//! lost: one that can't be read is set aside (`kanban.json.damaged-…`, and
//! the board comes from the copy), and so is one edited while the board was
//! open (`kanban.json.replaced-…`). A board that could not be written (a
//! full disk) stays in memory, ahead of the file, and is tried again.
//!
//! Topic `kanban`: `{"seq": N, "board": {…the file…}, "damaged": "path"|null}`,
//! only when `load` is called; the page owns the board while it is open.

use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

/// Column names in the file, in order.
pub const COLUMNS: [&str; 3] = ["todo", "doing", "done"];
pub const COLORS: [&str; 6] = ["pink", "peach", "yellow", "green", "sky", "violet"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    /// Only for this run.
    pub id: u64,
    pub text: String,
    /// One of `COLORS`, or empty.
    pub color: &'static str,
    /// Keys of the file this version doesn't know.
    extra: Map<String, Value>,
}

impl Card {
    pub fn new(text: String) -> Self {
        static ID: AtomicU64 = AtomicU64::new(1);
        Self { id: ID.fetch_add(1, Ordering::Relaxed), text, ..Default::default() }
    }

    fn parse(v: &Value) -> Option<Self> {
        let (text, mut extra) = match v {
            Value::String(s) => (s.as_str(), Map::new()),
            Value::Object(o) => (o.get("text")?.as_str()?, o.clone()),
            _ => return None,
        };
        extra.remove("text");
        let mut card = Self::new(clean(text));
        if let Some(c) = extra.get("color").and_then(Value::as_str) {
            // An unknown color stays in `extra` as it was.
            if let Some(known) = COLORS.iter().find(|k| **k == c) {
                card.color = known;
                extra.remove("color");
            }
        }
        card.extra = extra;
        (!card.text.is_empty()).then_some(card)
    }

    fn to_json(&self) -> Value {
        let mut o = self.extra.clone();
        o.insert("text".into(), self.text.as_str().into());
        if !self.color.is_empty() {
            o.insert("color".into(), self.color.into());
        }
        Value::Object(o)
    }
}

/// One line: a card is edited in a one-line field.
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub cols: [Vec<Card>; 3],
    extra: Map<String, Value>,
}

impl Board {
    /// None = not a board at all.
    pub fn parse(v: &Value) -> Option<Self> {
        let mut extra = v.as_object()?.clone();
        let mut cols: [Vec<Card>; 3] = Default::default();
        for (col, name) in cols.iter_mut().zip(COLUMNS) {
            match extra.remove(name) {
                Some(Value::Array(list)) => *col = list.iter().filter_map(Card::parse).collect(),
                Some(Value::Null) | None => {}
                Some(_) => return None,
            }
        }
        Some(Self { cols, extra })
    }

    pub fn to_json(&self) -> Value {
        let mut o = self.extra.clone();
        for (col, name) in self.cols.iter().zip(COLUMNS) {
            o.insert(name.into(), col.iter().map(Card::to_json).collect());
        }
        Value::Object(o)
    }

    /// The file: the columns first and in order.
    fn to_text(&self) -> String {
        let all = self.to_json();
        let rest = self.extra.keys().map(String::as_str).filter(|k| !COLUMNS.contains(k));
        let parts: Vec<String> = COLUMNS
            .into_iter()
            .chain(rest)
            .map(|k| {
                let v = serde_json::to_string_pretty(&all[k]).unwrap_or_default().replace('\n', "\n  ");
                format!("  {}: {v}", Value::from(k))
            })
            .collect();
        format!("{{\n{}\n}}\n", parts.join(",\n"))
    }

    /// (column, row) of a card.
    pub fn find(&self, id: u64) -> Option<(usize, usize)> {
        self.cols.iter().enumerate().find_map(|(c, l)| Some((c, l.iter().position(|k| k.id == id)?)))
    }

    /// Take a card to `col`, at `row` among the others there.
    pub fn place(&mut self, id: u64, col: usize, row: usize) -> bool {
        let Some((c, r)) = self.find(id) else { return false };
        let card = self.cols[c].remove(r);
        let row = row.min(self.cols[col].len());
        self.cols[col].insert(row, card);
        (c, r) != (col, row)
    }
}

// ---------------------------------------------------------------- the file

pub fn path() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| super::util::home().join(".local/share"));
    data.join("nosbar/kanban.json")
}

/// What a file says.
struct Read {
    board: Board,
    /// Its copy, if it could not be read; `board` is then the last good one.
    aside: Option<PathBuf>,
    /// Its bytes, to tell later if someone else wrote it.
    bytes: Vec<u8>,
}

fn blank(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_whitespace)
}
fn parse(bytes: &[u8]) -> Option<Board> {
    Board::parse(&serde_json::from_slice(bytes).ok()?)
}

fn read(path: &Path) -> Read {
    let (bytes, missing) = match std::fs::read(path) {
        Ok(b) => (b, false),
        Err(e) => (Vec::new(), e.kind() == std::io::ErrorKind::NotFound),
    };
    if let Some(board) = parse(&bytes) {
        return Read { board, aside: None, bytes };
    }
    if missing {
        return Read { board: Board::default(), aside: None, bytes };
    }
    // Damaged, or empty (a power cut in an editor).
    let last = std::fs::read(with(path, ".bak")).ok().and_then(|b| parse(&b)).unwrap_or_default();
    let aside = (!blank(&bytes)).then(|| set_aside(path, "damaged"));
    Read { board: last, aside, bytes }
}

fn with(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn set_aside(path: &Path, why: &str) -> PathBuf {
    // Named by the file's own time: opening the board again makes no other copy.
    let time = std::fs::metadata(path).and_then(|m| m.modified()).map_or_else(|_| chrono::Local::now(), Into::into);
    let copy = with(path, &format!(".{why}-{}", time.format("%Y%m%d-%H%M%S")));
    if super::guard::may_write(&copy) {
        if let Err(e) = std::fs::copy(path, &copy) {
            eprintln!("nosbar: kanban: {}: {e}", copy.display());
        }
    }
    copy
}

/// `path` has the old text or the new one, never half of it.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = with(path, ".tmp");
    let whole = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    whole.and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `seen`: what the file had when it was last read or written here.
fn write(path: &Path, text: &str, seen: &[u8]) -> std::io::Result<()> {
    // A board kept in a dotfiles repo is a link: write the file behind it.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let dir = path.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir)?;
    match std::fs::read(path) {
        Ok(now) if !blank(&now) && now != seen && now != text.as_bytes() => {
            set_aside(path, "replaced");
        }
        // It is there and can't be read: not something to write over.
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    replace(path, text)?;
    std::fs::File::open(dir)?.sync_all()?;
    replace(&with(path, ".bak"), text)
}

// ---------------------------------------------------------------- off the UI thread

#[derive(Default)]
struct Queue {
    /// The newest board not written yet.
    next: Option<Board>,
    /// The last one, when it could not be written.
    unsaved: Option<Board>,
    busy: bool,
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue { next: None, unsaved: None, busy: false });
static DONE: Condvar = Condvar::new();
/// `Read::bytes` of the last read or write.
static SEEN: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn seen() -> MutexGuard<'static, Vec<u8>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read the file and publish it.
pub fn load() {
    if !crate::settings::live() {
        return;
    }
    static SEQ: AtomicU64 = AtomicU64::new(1);
    std::thread::spawn(|| {
        flush();
        let unsaved = queue().unsaved.clone();
        if let Some(board) = unsaved {
            save(&board);
            flush();
        }
        let Read { mut board, aside, bytes } = read(&path());
        // Not written yet: what the user has is newer than the file.
        let mine = queue().unsaved.clone();
        match mine {
            Some(mine) => board = mine,
            None => *seen() = bytes,
        }
        crate::bus::publish(
            "kanban",
            &json!({"seq": SEQ.fetch_add(1, Ordering::Relaxed), "board": board.to_json(), "damaged": aside}),
        );
    });
}

/// Write the board; several changes in a row end up in the last one.
pub fn save(board: &Board) {
    if !crate::settings::live() {
        return;
    }
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| super::shutdown::on_exit(flush));
    let mut q = queue();
    q.next = Some(board.clone());
    if q.busy {
        return;
    }
    q.busy = true;
    drop(q);
    std::thread::spawn(|| loop {
        let mut q = queue();
        let Some(board) = q.next.take() else {
            q.busy = false;
            DONE.notify_all();
            return;
        };
        drop(q);
        let path = path();
        if !super::guard::may_write(&path) {
            continue;
        }
        let text = board.to_text();
        let mut seen = seen();
        let res = write(&path, &text, &seen).map_err(|e| format!("{}: {e}", path.display()));
        super::unsaved::check(("Tablero", "Board"), &res);
        let mut q = queue();
        q.unsaved = res.is_err().then_some(board);
        if res.is_ok() {
            *seen = text.into_bytes();
        }
    });
}

/// Wait for what is being written (a clean exit, a reload).
fn flush() {
    let q = queue();
    let _ = DONE.wait_timeout_while(q, std::time::Duration::from_secs(2), |q| q.busy);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(cols: [&[&str]; 3]) -> Board {
        let mut b = Board::default();
        for (col, texts) in b.cols.iter_mut().zip(cols) {
            *col = texts.iter().map(|t| Card::new((*t).into())).collect();
        }
        b
    }
    fn texts(b: &Board) -> [Vec<&str>; 3] {
        [0, 1, 2].map(|i| b.cols[i].iter().map(|c| c.text.as_str()).collect())
    }

    #[test]
    fn a_hand_edited_file_keeps_everything_it_says() {
        let v = json!({
            "note": "mine",
            "todo": ["just  text\n", {"text": "with color", "color": "sky", "due": "2027-01-02"}, {"color": "pink"}, 7],
            "doing": null,
            "done": [{"text": "odd", "color": "#123456"}],
        });
        let b = Board::parse(&v).unwrap();
        assert_eq!(texts(&b), [vec!["just text", "with color"], vec![], vec!["odd"]]);
        assert_eq!(b.cols[0][1].color, "sky");
        let back = b.to_json();
        assert_eq!(back["note"], "mine");
        assert_eq!(back["todo"][1], json!({"text": "with color", "color": "sky", "due": "2027-01-02"}));
        assert_eq!(back["done"][0]["color"], "#123456");
        assert!(Board::parse(&json!([1, 2])).is_none() && Board::parse(&json!({"todo": "x"})).is_none());
    }

    #[test]
    fn cards_move_within_and_between_columns() {
        let mut b = board([&["a", "b", "c"], &["d"], &[]]);
        let id = |b: &Board, c: usize, r: usize| b.cols[c][r].id;
        let a = id(&b, 0, 0);
        assert!(b.place(a, 0, 1));
        assert_eq!(texts(&b)[0], ["b", "a", "c"]);
        assert!(!b.place(a, 0, 1), "already there");
        assert!(b.place(a, 1, 99));
        assert_eq!(texts(&b), [vec!["b", "c"], vec!["d", "a"], vec![]]);
        assert_eq!(b.find(a), Some((1, 1)));
        assert!(!b.place(u64::MAX, 0, 0));
    }

    #[test]
    fn the_text_keeps_the_order_of_the_columns() {
        let mut b = board([&["a \"quoted\""], &[], &["z"]]);
        b.extra.insert("before".into(), json!({"x": [1]}));
        let text = b.to_text();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), b.to_json());
        let at = |w: &str| text.find(w).unwrap();
        assert!(at("\"todo\"") < at("\"doing\"") && at("\"done\"") < at("\"before\""), "{text}");
    }

    #[test]
    fn nothing_written_by_hand_is_lost() {
        let dir = std::env::temp_dir().join(format!("nosbar-kanban-{}", std::process::id()));
        let file = dir.join("nosbar/kanban.json");
        let others = |why: &str| -> Vec<String> {
            let list = std::fs::read_dir(file.parent().unwrap()).unwrap().flatten();
            let list = list.filter(|e| e.file_name().to_string_lossy().contains(why));
            list.map(|e| std::fs::read_to_string(e.path()).unwrap()).collect()
        };
        assert_eq!(read(&file).board, Board::default());
        let one = board([&["one"], &[], &[]]).to_text();
        write(&file, &one, b"").unwrap();
        let two = board([&["one", "two"], &[], &[]]).to_text();
        write(&file, &two, one.as_bytes()).unwrap();
        let r = read(&file);
        assert_eq!((texts(&r.board)[0].clone(), r.aside), (vec!["one", "two"], None));
        // A slip while editing: the last good board, and a copy of the file.
        let slip = "{\"todo\": [\"one\", \"two\", \"three\",]}";
        std::fs::write(&file, slip).unwrap();
        let r = read(&file);
        assert_eq!(texts(&r.board)[0], ["one", "two"]);
        assert_eq!(std::fs::read_to_string(r.aside.unwrap()).unwrap(), slip);
        write(&file, &two, &r.bytes).unwrap();
        assert_eq!((others("replaced").len(), others(".tmp").len()), (0, 0));
        // Edited while the board was open.
        std::fs::write(&file, &one).unwrap();
        write(&file, &board([&["three"], &[], &[]]).to_text(), two.as_bytes()).unwrap();
        assert_eq!(others("replaced"), [one]);
        // Emptied.
        std::fs::write(&file, "\n").unwrap();
        let r = read(&file);
        assert_eq!((texts(&r.board)[0].clone(), r.aside), (vec!["three"], None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn garbage_is_no_board_or_a_whole_one() {
        let sample = r#"{"todo": [{"text": "a 👨‍👩‍👧‍👦", "color": "pink", "due": 1}, "b"], "doing": [], "done": null, "x": {"y": [1]}}"#;
        for text in crate::garbage::texts_like(sample, 400) {
            if let Some(b) = parse(text.as_bytes()) {
                assert_eq!(parse(b.to_text().as_bytes()).unwrap().to_json(), b.to_json());
            }
        }
    }
}
