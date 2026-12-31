//! The shortcuts: one table of ours (id, keys, command) with
//! GNOME's ids. Hyprland doesn't say what a bind runs, so they are data here
//! and binds in the file of `config`.
//!
//! A bind is `hl.dsp.event("nosbar notch dash")`: it comes back through the
//! event socket and runs here (`command`), with no process in between. What
//! only the compositor does (focus, close, a workspace) it does itself, and
//! works without the bar.
//!
//! A change goes to Hyprland at once and to the files after it. Two binds on
//! a key both run, so what had the key loses it first (`change_lua`).
//!
//! Methods: `atajos.*`. Topics: `atajos`, `atajos.super`.

use crate::i18n::english;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::super::hyprland::{self, lua_string};
use super::super::idle;
use super::config::{self, Data, Own};

mod grab;
mod table;

use table::{Cut, Run, TABLE};

/// While a recording goes: the table has keys that are only for then.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Recording {
    /// One with a project, which has marks and can be thrown away.
    pub project: bool,
    pub camera: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Clash {
    id: String,
    key: String,
    /// (id, name in English, name in Spanish)
    with: Vec<(String, String, Option<String>)>,
}

#[derive(Default)]
struct State {
    capture: Option<String>,
    clash: Option<Clash>,
    recording: Option<Recording>,
    muted: bool,
}

static STATE: Mutex<State> = Mutex::new(State { capture: None, clash: None, recording: None, muted: false });

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

pub fn init() {
    // A Hyprland with somebody else's files: its binds are not of this table.
    if !config::ours() {
        return;
    }
    super::serve("atajos.lista", |_| {
        tell();
        Ok(Value::Null)
    });
    super::serve("atajos.capturar", |a| capture(id_of(a)?));
    super::serve("atajos.poner", |a| put(&id_of(a)?, a["tecla"].as_str().unwrap_or("")));
    super::serve("atajos.reemplazar", |_| replace());
    super::serve("atajos.cancelar", |_| {
        grab::stop();
        state(|s| (s.capture, s.clash) = (None, None));
        tell();
        Ok(Value::Null)
    });
    super::serve("atajos.restablecer", |a| reset(&id_of(a)?));
    super::serve("atajos.mudos", |a| {
        let on = a["si"] == true;
        state(|s| s.muted = on);
        hyprland::command(&format!("eval nosbar.mute({on})")).map(|()| Value::Null)
    });
    // A bar that died with the page open, or in the middle of a recording.
    let _ = hyprland::command("eval nosbar.mute(false)");
}

fn id_of(a: &Value) -> Result<String, String> {
    let id = a["id"].as_str().unwrap_or("");
    let own = |d: &Data| d.own.iter().any(|o| personal(o) == id);
    if id == "all" || rows().any(|r| r.id == id) || config::with(own) {
        return Ok(id.to_owned());
    }
    Err(format!("no shortcut {id}"))
}

// ---------------------------------------------------------------- the rows

/// One of the table, with its number put in.
#[derive(Clone, Debug)]
struct Row {
    id: String,
    cut: &'static Cut,
    n: Option<u32>,
}

/// `#`: 1 to 10, and their key is the last digit.
fn rows() -> impl Iterator<Item = Row> {
    TABLE.iter().flat_map(|cut| {
        let numbers = if cut.id.contains('#') { (1..=10).map(Some).collect() } else { vec![None] };
        numbers.into_iter().map(move |n| Row { id: numbered(cut.id, n), cut, n })
    })
}

fn numbered(text: &str, n: Option<u32>) -> String {
    n.map_or_else(|| text.to_owned(), |n| text.replace('#', &n.to_string()))
}

impl Row {
    fn first_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.cut.keys.iter().map(|k| numbered(k, self.n.map(|n| n % 10))).collect();
        if self.n == Some(1) {
            keys.extend(self.cut.one.iter().map(|k| (*k).to_owned()));
        }
        keys
    }
    fn keys(&self, d: &Data) -> Vec<String> {
        d.keys.get(&self.id).cloned().unwrap_or_else(|| self.first_keys())
    }
    fn name(&self, english: bool) -> String {
        let name = if english { self.cut.name.1 } else { self.cut.name.0 };
        self.n.map_or_else(|| name.to_owned(), |n| format!("{name} {n}"))
    }
}

fn personal(o: &Own) -> String {
    format!("personal/{}", o.id)
}

/// Its keys now, whoever's it is.
fn keys_of(d: &Data, id: &str) -> Vec<String> {
    d.own
        .iter()
        .find(|o| personal(o) == id)
        .map(|o| o.keys.clone())
        .or_else(|| rows().find(|r| r.id == id).map(|r| r.keys(d)))
        .unwrap_or_default()
}

fn set_keys(d: &mut Data, id: &str, keys: Vec<String>) {
    if let Some(o) = d.own.iter_mut().find(|o| personal(o) == id) {
        o.keys = keys;
    } else if let Some(r) = rows().find(|r| r.id == id) {
        // As in the table: nothing to keep.
        if r.first_keys() == keys {
            d.keys.remove(id);
        } else {
            d.keys.insert(id.to_owned(), keys);
        }
    }
}

/// Everybody: id, English and Spanish names, keys.
fn everybody(d: &Data) -> Vec<(String, String, Option<String>, Vec<String>)> {
    let own = d.own.iter().map(|o| (personal(o), if o.name.is_empty() { o.command.clone() } else { o.name.clone() }, None, o.keys.clone()));
    rows().map(|r| (r.id.clone(), r.name(true), Some(r.name(false)), r.keys(d))).chain(own).collect()
}

pub(crate) fn topic() -> Value {
    let (capture, clash) = state(|s| (s.capture.clone(), s.clash.clone()));
    let moved: BTreeSet<String> = config::with(|d| d.keys.keys().cloned().collect());
    let row = |(id, en, es, keys): (String, String, Option<String>, Vec<String>)| {
        let mut row = json!({"id": id, "nombre": en, "es": es, "teclas": keys});
        if moved.contains(&id) {
            row["cambiado"] = true.into();
        }
        row
    };
    let fixed = |id: &str| rows().any(|r| r.id == id && r.cut.has(table::FIXED));
    let (fixed, bindings): (Vec<_>, Vec<_>) = config::with(everybody).into_iter().partition(|(id, ..)| fixed(id));
    json!({
        "bindings": bindings.into_iter().map(row).collect::<Vec<_>>(),
        "fijos": fixed.into_iter().map(row).collect::<Vec<_>>(),
        // As GNOME's settings say it: Super and the left button, or the right one.
        "raton": {"overlay-key": "", "edge-tiling": false, "mouse-button-modifier": "<Super>", "resize-with-right-button": true, "enable-hot-corners": false},
        "captura": capture,
        "choque": clash.map(|c| json!({
            "id": c.id,
            "tecla": c.key,
            "con": c.with.iter().map(|(id, en, es)| json!({"id": id, "nombre": en, "es": es})).collect::<Vec<_>>(),
        })),
    })
}

fn tell() {
    super::publish("atajos", topic());
}

// ---------------------------------------------------------------- keys

/// GNOME's `<Shift><Super>s`: its modifiers in Hyprland's order, and the key.
fn parts(accel: &str) -> ([bool; 4], &str) {
    let (mut mods, mut rest) = ([false; 4], accel);
    while let Some((m, r)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        match m.to_ascii_lowercase().as_str() {
            "super" | "mod4" => mods[0] = true,
            "control" | "ctrl" | "ctl" | "primary" => mods[1] = true,
            "alt" | "mod1" => mods[2] = true,
            "shift" => mods[3] = true,
            _ => {}
        }
        rest = r;
    }
    (mods, rest)
}

const MODS: [&str; 4] = ["SUPER", "CTRL", "ALT", "SHIFT"];

/// The same as Hyprland writes it: `SUPER + SHIFT + s`. None: not a key.
pub(super) fn combo(accel: &str) -> Option<String> {
    let (mods, key) = parts(accel);
    let key = match key {
        "" => return None,
        // The one over Tab, which writes something else in each layout.
        "Above_Tab" => "code:49",
        k if k.chars().any(|c| !c.is_ascii_alphanumeric() && c != '_') => return None,
        k => k,
    };
    let mods = MODS.into_iter().zip(mods).filter(|(_, on)| *on).map(|(m, _)| m);
    Some(mods.chain([key]).collect::<Vec<_>>().join(" + "))
}

/// The same combination, however it is written.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (parts(a), parts(b));
    !a.1.is_empty() && a.0 == b.0 && a.1.eq_ignore_ascii_case(b.1)
}

// ---------------------------------------------------------------- binds

/// The keys and the line of each bind.
fn binds(d: &Data, recording: Option<Recording>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut add = |accel: &str, run: String, name: &str, how: String| {
        if let Some(keys) = combo(accel) {
            let line = format!("nosbar.bind({}, {run}, {}{how})", lua_string(&keys), lua_string(name));
            out.push((keys, line));
        }
    };
    for r in rows() {
        let cut = r.cut;
        let now = |r: Recording| !(cut.has(table::PROJECT) && !r.project || cut.has(table::CAMERA) && !r.camera);
        if cut.has(table::RECORDING) && !recording.is_some_and(now) {
            continue;
        }
        let how: Vec<&str> = [(table::LOCKED, "locked = true"), (table::REPEAT, "repeating = true")].iter().filter(|(f, _)| cut.has(*f)).map(|(_, t)| *t).collect();
        let how = if how.is_empty() { String::new() } else { format!(", {{ {} }}", how.join(", ")) };
        for accel in r.keys(d) {
            let words = |w: &str| format!("nosbar.bar({})", lua_string(&numbered(w, r.n)));
            let run = match cut.run {
                Run::Bar(w) => words(w),
                Run::Ways(on, back) => words(if parts(&accel).0[3] { back } else { on }),
                Run::Lua(code) => numbered(code, r.n),
                Run::Shell(line) => format!("hl.dsp.exec_cmd({})", lua_string(line)),
                Run::Lock => format!("hl.dsp.exec_cmd({})", lua_string(&lock_line(&config::bin()))),
            };
            add(&accel, run, &r.name(english()), how.clone());
        }
    }
    for o in &d.own {
        let name = if o.name.is_empty() { &o.command } else { &o.name };
        for accel in &o.keys {
            add(accel, format!("hl.dsp.exec_cmd({})", lua_string(&o.command)), name, String::new());
        }
    }
    out
}

/// Through the bar, which closes what is open and looks after the lock; by
/// itself without it; and never in silence if nothing locked.
fn lock_line(bin: &str) -> String {
    let bin = idle::shell_quote(bin);
    format!("{bin} power lock || {bin} lock || hyprlock || notify-send -u critical {}", idle::shell_quote(idle::not_locked()))
}

/// What they are called in the file is in the bar's language (`hyprctl binds`
/// says it); Hyprland takes it when it reads the file again.
pub fn again() {
    if config::ours() {
        config::later();
    }
}

/// For `nosbar.lua`.
pub fn lua(d: &Data) -> String {
    binds(d, None).into_iter().map(|(_, line)| line + "\n").collect()
}

/// From some binds to others: what changes loses its key, and then whoever
/// has it now gets it.
fn change_lua(old: &[(String, String)], new: &[(String, String)]) -> String {
    let (was, is): (BTreeSet<_>, BTreeSet<_>) = (old.iter().collect(), new.iter().collect());
    let touched: BTreeSet<&String> = was.symmetric_difference(&is).map(|(keys, _)| keys).collect();
    let mut out: Vec<String> = touched.iter().filter(|k| old.iter().any(|(o, _)| o == **k)).map(|k| format!("hl.unbind({})", lua_string(k))).collect();
    out.extend(new.iter().filter(|(keys, _)| touched.contains(keys)).map(|(_, line)| line.clone()));
    out.join("; ")
}

fn eval(lua: &str) -> Result<(), String> {
    if lua.is_empty() {
        return Ok(());
    }
    hyprland::command(&format!("eval {lua}"))
}

/// Change the keys: in Hyprland now, in the files after.
fn edit(f: impl FnOnce(&mut Data)) -> super::Reply {
    let recording = state(|s| s.recording);
    let old = config::with(|d| binds(d, recording));
    config::change(f);
    let new = config::with(|d| binds(d, recording));
    let done = eval(&change_lua(&old, &new));
    tell();
    done.map(|()| Value::Null)
}

/// Its first key is another; the rest stay. With none it goes without any.
fn assign(d: &mut Data, id: &str, key: &str) {
    let rest = keys_of(d, id).into_iter().skip(1).filter(|k| !same(k, key));
    let keys = if key.is_empty() { Vec::new() } else { std::iter::once(key.to_owned()).chain(rest).collect() };
    set_keys(d, id, keys);
}

/// Who else has that key: ours, and the ones of the user's own file.
fn clashes(d: &Data, id: &str, key: &str) -> Vec<(String, String, Option<String>)> {
    let ours = everybody(d);
    let mut out: Vec<_> = ours
        .iter()
        .filter(|(other, .., keys)| other != id && keys.iter().any(|k| same(k, key)))
        .map(|(id, en, es, _)| (id.clone(), en.clone(), es.clone()))
        .collect();
    if out.is_empty() && !ours.iter().any(|(.., keys)| keys.iter().any(|k| same(k, key))) {
        let live: Value = hyprland::query("binds").unwrap_or_default();
        out.extend(foreign(&live, key).map(|name| ("user.lua".to_owned(), name, None)));
    }
    out
}

/// The one of `j/binds` on that key, by what it says of itself.
fn foreign(binds: &Value, key: &str) -> Option<String> {
    let (mods, name) = parts(key);
    let mask: u64 = [64, 4, 8, 1].into_iter().zip(mods).filter(|(_, on)| *on).map(|(bit, _)| bit).sum();
    let is = |b: &&Value| b["modmask"] == mask && b["submap"] == "" && b["key"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(name));
    let b = binds.as_array()?.iter().find(is)?;
    Some(b["description"].as_str().filter(|d| !d.is_empty()).unwrap_or("user.lua").to_owned())
}

/// With a clash nothing changes: Ajustes asks whether to take it.
fn put(id: &str, key: &str) -> super::Reply {
    if !key.is_empty() && combo(key).is_none() {
        return Err(format!("not a key: {key}"));
    }
    let with = if key.is_empty() { Vec::new() } else { config::with(|d| clashes(d, id, key)) };
    let clash = (!with.is_empty()).then(|| Clash { id: id.to_owned(), key: key.to_owned(), with });
    state(|s| s.clash.clone_from(&clash));
    if clash.is_some() {
        tell();
        return Ok(topic()["choque"].clone());
    }
    edit(|d| assign(d, id, key))
}

fn replace() -> super::Reply {
    let Some(c) = state(|s| s.clash.take()) else { return Ok(Value::Null) };
    edit(|d| {
        for (other, ..) in &c.with {
            let left = keys_of(d, other).into_iter().filter(|k| !same(k, &c.key)).collect();
            set_keys(d, other, left);
        }
        assign(d, &c.id, &c.key);
    })
}

/// The keys of the table again. One that somebody else got meanwhile is asked
/// for, as any other; with "all" they come back whoever has them.
fn reset(id: &str) -> super::Reply {
    if id == "all" {
        return edit(|d| {
            d.keys.clear();
            let table: Vec<String> = rows().flat_map(|r| r.first_keys()).collect();
            d.own.iter_mut().for_each(|o| o.keys.retain(|k| !table.iter().any(|t| same(t, k))));
        });
    }
    let first = rows().find(|r| r.id == id).map(|r| r.first_keys()).unwrap_or_default();
    let taken = config::with(|d| first.iter().find(|k| !clashes(d, id, k).is_empty()).cloned());
    match taken {
        Some(key) => put(id, &key),
        None => edit(|d| set_keys(d, id, first)),
    }
}

/// Reads the next combination. It answers at once; what was pressed comes in
/// the topic.
fn capture(id: String) -> super::Reply {
    static TURN: AtomicU64 = AtomicU64::new(0);
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    grab::stop();
    state(|s| (s.capture, s.clash) = (Some(id.clone()), None));
    tell();
    let read = move || {
        let pressed = grab::read();
        // Another one took its place meanwhile.
        if TURN.load(Ordering::Relaxed) != turn {
            return;
        }
        let waiting = state(|s| s.capture.take().is_some());
        let done = match pressed {
            Ok(Some(key)) if waiting => put(&id, &key).map(drop),
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = done {
            eprintln!("nosbar: Hyprland: shortcut: {e}");
        }
        tell();
    };
    std::thread::Builder::new().name("hypr keys".into()).spawn(read).map(|_| Value::Null).map_err(|e| {
        state(|s| s.capture = None);
        e.to_string()
    })
}

// ---------------------------------------------------------------- from the others

/// A recording starts (or changes: a camera), or ends: its keys come and go
/// with it. For who does not bind them itself with `keys`.
pub fn recording(now: Option<Recording>) {
    if !config::ours() {
        return;
    }
    let old = state(|s| std::mem::replace(&mut s.recording, now));
    if old == now {
        return;
    }
    let (was, is) = config::with(|d| (binds(d, old), binds(d, now)));
    if let Err(e) = eval(&change_lua(&was, &is)) {
        eprintln!("nosbar: Hyprland: the recorder's shortcuts: {e}");
    }
}

/// The first key of one of the table as Hyprland writes it, for who binds it
/// itself (the recorder's `marca`…). Empty: the user left it without any.
pub fn keys(id: &str) -> Option<String> {
    let id = if id.contains('/') { id.to_owned() } else { format!("nuestros/{id}") };
    let row = rows().find(|r| r.id == id)?;
    Some(config::with(|d| row.keys(d)).first().and_then(|k| combo(k)).unwrap_or_default())
}

/// Hyprland read its files again: what was only said by `eval` is gone.
pub fn reloaded() {
    config::ran();
    if !config::ours() {
        return;
    }
    let (recording, muted) = state(|s| (s.recording, s.muted));
    let (was, is) = config::with(|d| (binds(d, None), binds(d, recording)));
    let mut again = change_lua(&was, &is);
    if muted {
        again += if again.is_empty() { "" } else { "; " };
        again += "nosbar.mute(true)";
    }
    if let Err(e) = eval(&again) {
        eprintln!("nosbar: Hyprland: {e}");
    }
    tell();
}

/// `custom>>nosbar WORDS` on the event socket: a shortcut of ours. The same
/// words as in a terminal, in order. False: the event was not for us.
pub fn command(event: &str) -> bool {
    if event == "nosbar-monitors" {
        config::monitors_changed();
        return true;
    }
    let Some(words) = words(event) else { return false };
    super::super::gnome::run(words);
    true
}

fn words(event: &str) -> Option<Vec<String>> {
    let rest = event.strip_prefix("nosbar ")?;
    let words: Vec<String> = rest.split_whitespace().map(str::to_owned).collect();
    (!words.is_empty()).then_some(words)
}

/// `nosbar input shortcut add NAME KEYS COMMAND…`: one of the user's own,
/// and its id.
pub fn add_own(name: &str, key: &str, command: &str) -> Result<String, String> {
    if command.trim().is_empty() || !key.is_empty() && combo(key).is_none() {
        return Err("input shortcut add: expected NAME KEYS COMMAND, with KEYS as <Super>g".into());
    }
    let id = config::with(|d| (0..).map(|n| format!("own{n}")).find(|id| !d.own.iter().any(|o| o.id == *id))).unwrap_or_default();
    let own = Own { id: id.clone(), name: name.to_owned(), keys: Vec::new(), command: command.to_owned() };
    edit(|d| d.own.push(own))?;
    // With a clash it stays without a key, and Ajustes asks.
    let id = format!("personal/{id}");
    if !key.is_empty() {
        put(&id, key)?;
    }
    Ok(id)
}

pub fn remove_own(id: &str) -> Result<(), String> {
    let id = id.strip_prefix("personal/").unwrap_or(id);
    if !config::with(|d| d.own.iter().any(|o| o.id == id)) {
        return Err(format!("no shortcut {id}"));
    }
    edit(|d| d.own.retain(|o| o.id != id)).map(drop)
}

#[cfg(test)]
mod tests;
