//! Keys, pointer and clipboard of the text fields (`Input` and `TextArea`),
//! the same on both backends: they pass what came in and do what `Done`
//! says.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::edit::{clean, pos, Cmd, Edit, Motion, Pos};
use super::element::{shown_input, Element, Key, KeyPress, Kind};
use super::keys;
use super::layout::{child_at, child_count, Ctx, LNode};
use super::state::ViewState;
use super::style::Inherit;
use super::text::{TextEngine, TextSpec};
use super::Effect;
use crate::lock::compose::{Compose, Step};

/// Presses closer than this, and this near, are a double click.
const DOUBLE: Duration = Duration::from_millis(400);
const NEAR: f32 = 6.0;
/// A selection dragged outside a text area scrolls it this often.
const SCROLL_EVERY: Duration = Duration::from_millis(30);
/// Text taken from the clipboard at most.
pub(super) const PASTE_MAX: usize = 16 << 20;

/// What the fields need of a window.
pub(super) struct Win<'a, M> {
    pub id: u32,
    pub tree: Option<&'a Element<M>>,
    pub node: Option<&'a LNode>,
    pub vs: &'a mut ViewState,
    /// Value of an input whose change the tree does not have yet.
    pub pending: &'a mut Option<(Key, String)>,
}

/// What is left for the backend after a field took something.
pub(super) struct Done<M> {
    pub msgs: Vec<M>,
    pub copy: Option<String>,
    /// Field that wants the clipboard.
    pub paste: Option<Key>,
}

impl<M> Default for Done<M> {
    fn default() -> Self {
        Self { msgs: Vec::new(), copy: None, paste: None }
    }
}

/// Last press: field, when, where and the clicks in a row.
type Click = (u32, Key, Instant, (f32, f32), u32);

#[derive(Default)]
pub(super) struct Fields {
    compose: Option<Compose>,
    composing: bool,
    click: Option<Click>,
    /// Field with the button down, and where the pointer is.
    held: Option<(u32, Key, (f32, f32))>,
    /// When it scrolls again, with the pointer outside.
    pub next_scroll: Option<Instant>,
    /// `Effect::Focus` waiting for its field: window, field, select it all.
    pub wanted: Vec<(String, String, bool)>,
    /// `Effect::Reveal` of a window that opens with it.
    pub reveals: Vec<Effect>,
}

struct Found<'a, M> {
    el: &'a Element<M>,
    node: Option<&'a LNode>,
    inh: Inherit,
}

fn find<'a, M>(el: &'a Element<M>, node: Option<&'a LNode>, inh: Inherit, k: &Key) -> Option<Found<'a, M>> {
    let inh = inh.child(&el.style);
    if let Kind::Input { key, .. } | Kind::TextArea { key, .. } = &el.kind {
        if key == k {
            return Some(Found { el, node, inh });
        }
    }
    (0..child_count(el)).find_map(|i| find(child_at(el, i)?, node.and_then(|n| n.children.get(i)), inh, k))
}

/// The command of a key in a text field.
fn command(press: &KeyPress, sym: u32, mods: u16) -> Option<Cmd> {
    let (shift, ctrl) = (mods & 0x01 != 0, mods & 0x04 != 0);
    // Alt and Super belong to shortcuts.
    if mods & (0x08 | 0x40) != 0 {
        return None;
    }
    let by = |plain: Motion, with_ctrl: Motion| Some(Cmd::Move(if ctrl { with_ctrl } else { plain }, shift));
    match sym {
        // The keypad's without NumLock too.
        0xff51 | 0xff96 => return by(Motion::Left, Motion::WordLeft),
        0xff53 | 0xff98 => return by(Motion::Right, Motion::WordRight),
        0xff52 | 0xff97 => return by(Motion::Up, Motion::Up),
        0xff54 | 0xff99 => return by(Motion::Down, Motion::Down),
        0xff50 | 0xff95 => return by(Motion::Home, Motion::Start),
        0xff57 | 0xff9c => return by(Motion::RowEnd, Motion::End),
        0xff55 | 0xff9a => return by(Motion::PageUp, Motion::PageUp),
        0xff56 | 0xff9b => return by(Motion::PageDown, Motion::PageDown),
        0xff08 => return Some(Cmd::Erase { back: true, word: ctrl }),
        0xffff | 0xff9f if shift => return Some(Cmd::Cut),
        0xffff | 0xff9f => return Some(Cmd::Erase { back: false, word: ctrl }),
        0xff63 | 0xff9e if ctrl => return Some(Cmd::Copy),
        0xff63 | 0xff9e if shift => return Some(Cmd::Paste),
        0xff0d | 0xff8d => return Some(if ctrl { Cmd::Tick } else { Cmd::Enter }),
        0xff09 | 0xfe20 if !ctrl => return Some(if shift || sym == 0xfe20 { Cmd::Untab } else { Cmd::Tab }),
        _ => {}
    }
    if ctrl {
        return Some(match char::from_u32(sym)?.to_ascii_lowercase() {
            'a' => Cmd::SelectAll,
            'c' => Cmd::Copy,
            'x' => Cmd::Cut,
            'v' => Cmd::Paste,
            'z' if shift => Cmd::Redo,
            'z' => Cmd::Undo,
            'y' => Cmd::Redo,
            'b' => Cmd::Wrap("**"),
            'i' => Cmd::Wrap("*"),
            'd' => Cmd::Wrap("~~"),
            'e' => Cmd::Wrap("`"),
            'k' => Cmd::Link,
            _ => return None,
        });
    }
    match press {
        KeyPress::Char(s) => Some(Cmd::Insert(s.clone())),
        _ => None,
    }
}

/// Characters before `p`.
fn chars_to(e: &Edit, p: Pos) -> usize {
    e.lines[..p.line].iter().map(|l| l.text.chars().count() + 1).sum::<usize>() + e.lines[p.line].text[..p.byte].chars().count()
}

fn pos_of(e: &Edit, mut chars: usize) -> Pos {
    for (i, l) in e.lines.iter().enumerate() {
        let n = l.text.chars().count();
        if chars <= n {
            return pos(i, l.text.char_indices().nth(chars).map_or(l.text.len(), |(b, _)| b));
        }
        chars -= n + 1;
    }
    e.end()
}

/// Edit the value of an `Input`: its new value, if it changed.
fn edit_input(vs: &mut ViewState, k: &Key, value: &str, masked: bool, f: impl FnOnce(&mut Edit)) -> Option<String> {
    let kept = vs.edits.remove(k).filter(|e| e.text() == value);
    let mut e = kept.unwrap_or_else(|| Edit::new(value));
    let caret = vs.cursor.get(k).map_or(e.end(), |c| pos_of(&e, *c));
    let anchor = vs.anchor.get(k).map_or(caret, |c| pos_of(&e, *c));
    if (e.caret, e.anchor) != (caret, anchor) {
        e.select(anchor, caret);
    }
    let rev = e.rev();
    f(&mut e);
    vs.cursor.insert(k.clone(), chars_to(&e, e.caret));
    if e.caret == e.anchor {
        vs.anchor.remove(k);
    } else {
        vs.anchor.insert(k.clone(), chars_to(&e, e.anchor));
    }
    let new = (e.rev() != rev).then(|| e.text());
    // A password leaves no history behind.
    if !masked {
        vs.edits.insert(k.clone(), e);
    }
    new
}

/// Run a command on the focused field; None if it has no use for it.
fn run<M: Clone>(tx: &mut TextEngine, w: &mut Win<M>, k: &Key, cmd: Cmd) -> Option<Done<M>> {
    let mut done = Done::default();
    let field = find(w.tree?, None, Inherit::default(), k)?;
    match &field.el.kind {
        Kind::TextArea { area, on_change, .. } => {
            let out = area.lock().run(tx, cmd);
            done.copy = out.copy;
            done.paste = out.paste.then(|| k.clone());
            done.msgs.extend(out.changed.then(|| on_change.clone()));
        }
        Kind::Input { value, on_change, on_submit, masked, .. } => {
            // Several keys may come before the next view: edit the latest
            // value, not the one of the tree on screen.
            let value = w.pending.as_ref().filter(|(key, _)| key == k).map_or(value.as_str(), |(_, v)| v.as_str());
            let end = !w.vs.anchor.contains_key(k) && w.vs.cursor.get(k).is_none_or(|&c| c >= value.chars().count());
            let cmd = match cmd {
                Cmd::Enter | Cmd::Tick => {
                    done.msgs.push(on_submit.clone()?);
                    return Some(done);
                }
                Cmd::Move(Motion::Home, s) => Cmd::Move(Motion::Start, s),
                Cmd::Move(Motion::RowEnd, s) => Cmd::Move(Motion::End, s),
                Cmd::Move(Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown, _) => return None,
                // Nothing to delete here: it is for what the page has chosen.
                Cmd::Erase { back: false, .. } if end => return None,
                // In an empty field the arrows are for the grid under it.
                Cmd::Move(Motion::Left | Motion::Right, _) if value.is_empty() => return None,
                Cmd::Tab | Cmd::Untab | Cmd::Wrap(_) | Cmd::Link => return None,
                Cmd::Insert(t) => Cmd::Insert(t.trim_end_matches('\n').replace('\n', " ")),
                Cmd::Paste => {
                    done.paste = Some(k.clone());
                    return Some(done);
                }
                Cmd::Copy | Cmd::Cut if *masked || !w.vs.anchor.contains_key(k) => return None,
                cmd => cmd,
            };
            let mut copy = None;
            let new = edit_input(w.vs, k, value, *masked, |e| {
                if !e.apply(&cmd) {
                    copy = e.selected();
                    if cmd == Cmd::Cut {
                        e.insert("");
                    }
                }
            });
            done.copy = copy;
            if let Some(v) = new {
                done.msgs.push(on_change(v.clone()));
                *w.pending = Some((k.clone(), v));
            }
        }
        _ => return None,
    }
    Some(done)
}

/// A key for the focused field. None if it was not for it.
pub(super) fn key<M: Clone>(tx: &mut TextEngine, mut w: Win<M>, key: &keys::Key, mods: u16) -> Option<Done<M>> {
    let k = w.vs.focus.clone()?;
    let field = find(w.tree?, None, Inherit::default(), &k)?;
    let area = matches!(field.el.kind, Kind::TextArea { .. });
    match command(&key.press, key.sym, mods) {
        Some(cmd) => run(tx, &mut w, &k, cmd),
        // A combination nobody uses types nothing; function keys go on.
        None => (area && key.sym < 0xff00 || matches!(key.press, KeyPress::Char(_))).then(Done::default),
    }
}

/// The cursor of the focused field is after its last letter.
pub(super) fn at_end<M>(tree: Option<&Element<M>>, vs: &ViewState, pending: &Option<(Key, String)>) -> bool {
    let Some(k) = &vs.focus else { return true };
    let Some(field) = tree.and_then(|t| find(t, None, Inherit::default(), k)) else { return true };
    let Kind::Input { value, .. } = &field.el.kind else { return false };
    let value = pending.as_ref().filter(|(key, _)| key == k).map_or(value.as_str(), |(_, v)| v.as_str());
    vs.cursor.get(k).is_none_or(|&c| c >= value.chars().count())
}

/// Clipboard text for `field`.
pub(super) fn paste<M: Clone>(tx: &mut TextEngine, mut w: Win<M>, field: &Key, text: &str) -> Option<Done<M>> {
    let text = clean(text);
    if text.is_empty() {
        return None;
    }
    run(tx, &mut w, field, Cmd::Insert(text))
}

impl Fields {
    /// Dead keys and Compose: the key once it types something. None while
    /// a sequence goes on (or was cancelled).
    pub fn compose(&mut self, key: keys::Key) -> Option<keys::Key> {
        let starts = matches!(key.sym, 0xfe50..=0xfe93 | 0xff20);
        if !starts && !self.composing {
            return Some(key);
        }
        let mut buf = [0u8; 64];
        let step = self.compose.get_or_insert_with(Compose::ui).feed(key.sym, &mut buf);
        self.composing = step == Step::Wait && self.compose.as_ref().is_some_and(Compose::is_composing);
        match step {
            Step::Pass => {
                // Modifiers leave the sequence as it was.
                self.composing = self.compose.as_ref().is_some_and(Compose::is_composing);
                Some(key)
            }
            Step::Wait => None,
            Step::Composed(n) => {
                let text = std::str::from_utf8(&buf[..n]).unwrap_or_default();
                (!text.is_empty()).then(|| keys::Key { press: KeyPress::Char(text.to_owned()), sym: 0 })
            }
        }
    }

    /// The left button went down on the field `k`: it takes the focus.
    pub fn press<M: Clone>(&mut self, cx: &mut Ctx, w: Win<M>, k: &Key, at: (f32, f32), shift: bool) -> Option<Done<M>> {
        let mut done = Done::default();
        let field = find(w.tree?, w.node, cx.inherit(), k)?;
        let c = field.node?.content;
        let now = Instant::now();
        let clicks = match &self.click {
            Some((id, key, t, p, n))
                if *id == w.id && key == k && now - *t < DOUBLE && (p.0 - at.0).abs().max((p.1 - at.1).abs()) < NEAR =>
            {
                n + 1
            }
            _ => 1,
        };
        self.click = Some((w.id, k.clone(), now, at, clicks));
        let had_focus = w.vs.has_focus(k);
        w.vs.focus = Some(k.clone());
        w.vs.blink_on = true;
        match &field.el.kind {
            Kind::TextArea { area, on_change, .. } => {
                let mut a = area.lock();
                let ticked = a.press(&mut cx.text, at.0 - c.x, at.1 - c.y, clicks, shift && had_focus);
                done.msgs.extend(ticked.then(|| on_change.clone()));
                if a.is_dragging() {
                    self.held = Some((w.id, k.clone(), at));
                }
            }
            Kind::Input { value, masked, .. } => {
                let p = input_at(cx, &field, w.vs, at.0, !had_focus);
                let value = w.pending.as_ref().filter(|(key, _)| key == k).map_or(value.as_str(), |(_, v)| v.as_str());
                edit_input(w.vs, k, value, *masked, |e| {
                    let p = pos_of(e, p);
                    match clicks % 3 {
                        2 if !masked => {
                            let (a, b) = e.word_at(p);
                            e.select(a, b);
                        }
                        0 | 2 => e.select_all(),
                        _ => e.go(p, shift && had_focus),
                    }
                });
                if clicks == 1 {
                    self.held = Some((w.id, k.clone(), at));
                }
            }
            _ => return None,
        }
        Some(done)
    }

    /// Field with the button down in the window `id`.
    pub fn held(&self, id: u32) -> Option<Key> {
        self.held.as_ref().filter(|h| h.0 == id).map(|h| h.1.clone())
    }

    pub fn held_window(&self) -> Option<u32> {
        self.held.as_ref().map(|h| h.0)
    }

    /// The pointer moved with the button down (`at` None: it is still out
    /// of the box). True if something changed.
    pub fn drag<M>(&mut self, cx: &mut Ctx, w: Win<M>, at: Option<(f32, f32)>) -> bool {
        self.next_scroll = None;
        let Some((id, k, last)) = &mut self.held else { return false };
        if *id != w.id {
            return false;
        }
        let at = at.unwrap_or(*last);
        *last = at;
        let Some(field) = w.tree.and_then(|t| find(t, w.node, cx.inherit(), k)) else { return false };
        let Some(c) = field.node.map(|n| n.content) else { return false };
        match &field.el.kind {
            Kind::TextArea { area, .. } => {
                if area.lock().drag(&mut cx.text, at.0 - c.x, at.1 - c.y) {
                    self.next_scroll = Some(Instant::now() + SCROLL_EVERY);
                }
            }
            Kind::Input { value, masked, .. } => {
                let p = input_at(cx, &field, w.vs, at.0, false);
                edit_input(w.vs, k, value, *masked, |e| e.go(pos_of(e, p), true));
            }
            _ => return false,
        }
        true
    }

    /// The button went up. True if a field was being selected in.
    pub fn release<M>(&mut self, w: Win<M>) -> bool {
        self.next_scroll = None;
        let Some((_, k, _)) = self.held.take() else { return false };
        if let Some(Kind::TextArea { area, .. }) = w.tree.and_then(|t| find(t, None, Inherit::default(), &k)).map(|f| &f.el.kind) {
            area.lock().release();
        }
        true
    }

    /// Give the focus asked for in `window` once its field exists.
    pub fn give_focus<M>(&mut self, window: &str, tree: &Element<M>, vs: &mut ViewState) {
        self.wanted.retain(|(name, field, all)| {
            if name != window {
                return true;
            }
            if field.is_empty() {
                vs.focus = None;
                return false;
            }
            let k: Key = field.as_str().into();
            let Some(f) = find(tree, None, Inherit::default(), &k) else { return true };
            vs.cursor.remove(&k);
            vs.anchor.remove(&k);
            if let (Kind::Input { value, .. }, true) = (&f.el.kind, *all) {
                if !value.is_empty() {
                    vs.anchor.insert(k.clone(), 0);
                }
            }
            vs.focus = Some(k);
            vs.blink_on = true;
            false
        });
    }
}

/// Character of an `Input` nearest to `px`. `rest`: it had no focus, so it
/// showed its text from the start.
fn input_at<M>(cx: &mut Ctx, field: &Found<M>, vs: &ViewState, px: f32, rest: bool) -> usize {
    let (Kind::Input { key, value, masked, .. }, Some(node)) = (&field.el.kind, field.node) else { return 0 };
    let shown = shown_input(value, *masked);
    let spec = TextSpec {
        text: &shown,
        font: field.inh.font,
        size: field.inh.size,
        weight: field.inh.weight,
        wrap: false,
        ellipsize: super::element::Ellipsize::None,
    };
    let count = shown.chars().count();
    let caret = vs.cursor.get(key).map_or(count, |c| *c.min(&count));
    let scroll = if rest { 0.0 } else { input_scroll(cx, &spec, caret, node.content.w) };
    let rel = px - node.content.x + scroll;
    let mut best = (f32::MAX, count);
    for i in 0..=count {
        let d = (cx.text.cursor_x(&spec, i) - rel).abs();
        if d < best.0 {
            best = (d, i);
        }
    }
    best.1
}

/// How much of an `Input`'s text is out on the left, to show its caret.
pub(super) fn input_scroll(cx: &mut Ctx, spec: &TextSpec, caret: usize, w: f32) -> f32 {
    (cx.text.cursor_x(spec, caret) + cx.scale.px(2.0) - w).max(0.0)
}

// ------------------------------------------------------------- clipboard

/// Clipboard text read by a thread: window, field and text.
static PASTED: Mutex<Vec<(u32, Key, String)>> = Mutex::new(Vec::new());

/// From the thread that read it: hand it to the field that asked.
pub(super) fn deliver(id: u32, field: Key, text: Vec<u8>) {
    if text.is_empty() {
        return;
    }
    let text = String::from_utf8(text).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    PASTED.lock().unwrap_or_else(|e| e.into_inner()).push((id, field, text));
    crate::bus::wake_ui();
}

pub(super) fn delivered() -> Vec<(u32, Key, String)> {
    std::mem::take(&mut *PASTED.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{self, AreaColors, AreaRef, Color};

    const COLORS: AreaColors = AreaColors {
        dim: Color::rgb(1, 1, 1),
        accent: Color::rgb(2, 2, 2),
        on_accent: Color::rgb(3, 3, 3),
        code: Color::rgb(4, 4, 4),
        selection: Color::rgb(5, 5, 5),
        bar: [Color::rgb(6, 6, 6); 2],
    };

    struct Bench {
        cx: Ctx,
        vs: ViewState,
        pending: Option<(Key, String)>,
        fields: Fields,
        /// None: an area instead of an input.
        value: Option<String>,
        area: AreaRef,
        clip: String,
    }

    impl Bench {
        fn new(value: Option<&str>, area: &str) -> Self {
            let vs = ViewState { focus: Some("f".into()), ..Default::default() };
            Self { cx: Ctx::default(), vs, pending: None, fields: Fields::default(), value: value.map(str::to_owned), area: AreaRef::new(area), clip: String::new() }
        }
        fn tree(&self) -> (Element<String>, bool) {
            match &self.value {
                Some(v) => (ui::input("f", v.clone(), "", |t| t, Some("submit".into())), false),
                None => (ui::text_area("f", &self.area, COLORS, "changed".into()), true),
            }
        }
        #[allow(clippy::type_complexity)]
        fn act(&mut self, f: &mut dyn FnMut(&mut Fields, &mut Ctx, Win<String>) -> Option<Done<String>>) -> Option<Vec<String>> {
            let (tree, area) = self.tree();
            let node = ui::layout::Layouter::new(&mut self.cx, &self.vs).layout(&tree, 200.0, 100.0);
            let w = Win { id: 1, tree: Some(&tree), node: Some(&node), vs: &mut self.vs, pending: &mut self.pending };
            let done = f(&mut self.fields, &mut self.cx, w)?;
            if let Some(t) = done.copy {
                self.clip = t;
            }
            for m in &done.msgs {
                if !area && m != "submit" {
                    self.value = Some(m.clone());
                }
            }
            self.pending = None;
            if done.paste.is_some() {
                let clip = self.clip.clone();
                return self.act(&mut |_, cx, w| paste(&mut cx.text, w, &"f".into(), &clip));
            }
            Some(done.msgs)
        }
        fn key(&mut self, sym: u32, mods: u16) -> Option<Vec<String>> {
            let press = match char::from_u32(sym) {
                Some(c) if sym < 0xff00 && mods & 4 == 0 => KeyPress::Char(c.to_string()),
                _ => KeyPress::Other,
            };
            self.act(&mut |_, cx, w| key(&mut cx.text, w, &keys::Key { press: press.clone(), sym }, mods))
        }
        fn text(&self) -> String {
            self.value.clone().unwrap_or_else(|| self.area.lock().text())
        }
    }

    const CTRL: u16 = 4;
    const SHIFT: u16 = 1;
    const LEFT: u32 = 0xff51;
    const BACK: u32 = 0xff08;

    #[test]
    fn an_input_selects_copies_and_undoes() {
        let mut b = Bench::new(Some("hola mundo"), "");
        assert_eq!(b.key('!' as u32, 0), Some(vec!["hola mundo!".into()]));
        b.key(LEFT, 0);
        b.key(LEFT, CTRL | SHIFT);
        b.key('x' as u32, CTRL);
        assert_eq!((b.text().as_str(), b.clip.as_str()), ("hola !", "mundo"));
        b.key('v' as u32, CTRL);
        b.key('v' as u32, CTRL);
        assert_eq!(b.text(), "hola mundomundo!");
        b.key('z' as u32, CTRL);
        assert_eq!(b.text(), "hola mundo!");
        b.key('z' as u32, CTRL | SHIFT);
        assert_eq!(b.text(), "hola mundomundo!");
        b.key('a' as u32, CTRL);
        b.key('ñ' as u32, 0);
        assert_eq!(b.text(), "ñ");
        b.key(BACK, 0);
        assert_eq!(b.text(), "");
        // Enter submits, arrows up and down and Tab belong to the page.
        assert_eq!(b.key(0xff0d, 0), Some(vec!["submit".into()]));
        assert!([0xff52, 0xff54, 0xff09, 0xffbf].iter().all(|k| b.key(*k, 0).is_none()));
        // Nothing selected: Ctrl+C is the page's too.
        assert!(b.key('c' as u32, CTRL).is_none());
        // Alt+letter types nothing.
        assert_eq!(b.key('q' as u32, 8), Some(vec![]));
        assert_eq!(b.text(), "");
    }

    #[test]
    fn a_value_set_by_the_app_starts_clean() {
        let mut b = Bench::new(Some("uno"), "");
        b.key('x' as u32, 0);
        b.value = Some("otro".into());
        b.key('z' as u32, CTRL);
        assert_eq!(b.text(), "otro");
        // Pasted lines become one.
        b.clip = "a\nb\r\n".into();
        b.key(0xff57, 0);
        b.key('v' as u32, CTRL);
        assert_eq!(b.text(), "otroa b");
    }

    #[test]
    fn passwords_are_not_copied_and_leave_no_history() {
        let mut vs = ViewState { focus: Some("f".into()), ..Default::default() };
        let mut pending = None;
        let tree = ui::input::<String>("f", "secreto", "", |t| t, None).masked(true);
        let mut tx = TextEngine::new();
        let mut go = |sym: char, mods| {
            let w = Win { id: 1, tree: Some(&tree), node: None, vs: &mut vs, pending: &mut pending };
            key(&mut tx, w, &keys::Key { press: KeyPress::Other, sym: sym as u32 }, mods)
        };
        go('a', CTRL);
        assert!(go('c', CTRL).is_none() && go('x', CTRL).is_none());
        assert!(vs.edits.is_empty());
    }

    #[test]
    fn an_area_takes_every_editing_key() {
        let mut b = Bench::new(None, "- [ ] leche");
        b.area.lock().edit.go(pos(0, 11), false);
        assert_eq!(b.key(0xff0d, 0), Some(vec!["changed".into()]));
        for c in "pan".chars() {
            b.key(c as u32, 0);
        }
        assert_eq!(b.text(), "- [ ] leche\n- [ ] pan");
        b.key(0xff0d, CTRL);
        assert_eq!(b.text(), "- [ ] leche\n- [x] pan");
        b.key(0xff09, 0);
        assert_eq!(b.text(), "- [ ] leche\n\t- [x] pan");
        b.key(0xfe20, SHIFT);
        assert_eq!(b.text(), "- [ ] leche\n- [x] pan");
        // Twice Enter ends the list.
        b.key(0xff0d, 0);
        b.key(0xff0d, 0);
        assert_eq!(b.text(), "- [ ] leche\n- [x] pan\n");
        // Without a selection, cut takes the line.
        b.key(0xff52, 0);
        b.key('x' as u32, CTRL);
        assert_eq!((b.text().as_str(), b.clip.as_str()), ("- [ ] leche\n", "- [x] pan\n"));
        // Moving is no change, and unknown combinations type nothing.
        assert_eq!(b.key(0xff52, 0), Some(vec![]));
        assert_eq!(b.key('p' as u32, CTRL), Some(vec![]));
        // F2 is the page's.
        assert!(b.key(0xffbf, 0).is_none());
        // Bold, and back.
        b.area = AreaRef::new("uno dos");
        b.area.lock().edit.go(pos(0, 5), false);
        b.key('b' as u32, CTRL);
        assert_eq!(b.text(), "uno **dos**");
        b.key('i' as u32, CTRL);
        assert_eq!(b.text(), "uno ***dos***");
        b.key('i' as u32, CTRL);
        b.key('b' as u32, CTRL);
        assert_eq!(b.text(), "uno dos");
    }

    #[test]
    fn dead_keys_type_spanish() {
        let mut f = Fields::default();
        let mut key = |sym: u32| {
            let press = char::from_u32(sym).filter(|_| sym < 0xfe00).map_or(KeyPress::Other, |c| KeyPress::Char(c.into()));
            f.compose(keys::Key { press, sym }).map(|k| k.press)
        };
        let c = |t: &str| Some(KeyPress::Char(t.into()));
        // ´ + a, ~ + n, ¨ + u; a Shift in the middle changes nothing.
        assert_eq!((key(0xfe51), key(0x61)), (None, c("á")));
        assert_eq!((key(0xfe53), key(0x6e)), (None, c("ñ")));
        assert_eq!((key(0xfe57), key(0xffe1), key(0x55)), (None, Some(KeyPress::Other), c("Ü")));
        assert_eq!((key(0xfe51), key(0x20)), (None, c("'")));
        // Compose ? ? is ¿.
        assert_eq!((key(0xff20), key(0x3f), key(0x3f)), (None, None, c("¿")));
        // One that does not exist, and what comes after is itself.
        assert_eq!((key(0xfe51), key(0x78), key(0x61)), (None, None, c("a")));
    }

    #[test]
    fn clicks_place_and_select() {
        let mut b = Bench::new(None, "uno dos\ntres");
        let press = |b: &mut Bench, x: f32, y: f32, shift| {
            b.act(&mut |f, cx, w| f.press(cx, w, &"f".into(), (x, y), shift));
        };
        press(&mut b, 190.0, 5.0, false);
        assert_eq!(b.area.lock().edit.caret, pos(0, 7));
        press(&mut b, 190.0, 5.0, false);
        assert_eq!(b.area.lock().edit.selected().unwrap(), "dos");
        press(&mut b, 190.0, 5.0, false);
        assert_eq!(b.area.lock().edit.selected().unwrap(), "uno dos");
        press(&mut b, 0.0, 95.0, false);
        assert_eq!(b.area.lock().edit.caret, pos(1, 0));
        press(&mut b, 190.0, 95.0, true);
        assert_eq!(b.area.lock().edit.selected().unwrap(), "tres");
        // Dragging goes on from there.
        b.act(&mut |f, cx, w| f.drag(cx, w, Some((0.0, 0.0))).then(Done::default));
        assert_eq!(b.area.lock().edit.selected().unwrap(), "uno dos\n");
        b.act(&mut |f, _, w| f.release(w).then(Done::default));
        assert!(!b.area.lock().is_dragging());
        // An input: a double click on its second word.
        let mut b = Bench::new(Some("uno dos"), "");
        press(&mut b, 190.0, 50.0, false);
        press(&mut b, 190.0, 50.0, false);
        b.key('c' as u32, CTRL);
        assert_eq!(b.clip, "dos");
    }
}
