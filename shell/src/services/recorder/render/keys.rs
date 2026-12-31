//! The keys that were pressed, drawn over the video: what they are is only in
//! the log (`cursor.jsonl`), and is worked out of it each time. A combination
//! is its keycaps, the same one again counts, and what was typed is a word
//! that grows. One at a time: the next one takes the place of the last.

use std::sync::Arc;

use tiny_skia::{FillRule, Transform};

use super::super::project::{Clip, KeysLook, Project};
use super::back::Rgba;
use super::camera::Card;
use super::layout::Laid;
use super::notes;
use super::scene::Sprite;
pub use super::track::{Pressed, What};
use super::words::{self, Hand};
use crate::editor::frame;

/// The same again within this is one more time of it, ms.
const AGAIN: f64 = 1200.0;
/// A word goes on for this long without a letter.
const TYPING: f64 = 1500.0;
/// Super alone, and then something with it, is only the last.
const HOLDING: f64 = 1500.0;
/// Of a longer word only its end is seen, letters.
const LONGEST: usize = 28;

pub const PLACES: &[&str] = &["top-left", "top", "top-right", "bottom-left", "bottom", "bottom-right"];

#[derive(Clone, PartialEq)]
pub enum Face {
    /// The caps from left to right, and how many times.
    Caps(Vec<String>, u32),
    Word(String),
}

/// Not what it says, wherever it may be printed.
impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Face::Caps(..) => "Caps",
            Face::Word(_) => "Word",
        })
    }
}

impl Face {
    /// On its block of the timeline.
    pub fn says(&self) -> String {
        match self {
            Face::Caps(caps, 1) => caps.join(" + "),
            Face::Caps(caps, n) => format!("{} ×{n}", caps.join(" + ")),
            Face::Word(w) => w.clone(),
        }
    }
}

/// Something to show, from when it was pressed. ms of its clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub clip: u32,
    pub at: u64,
    pub len: u64,
    /// When the last key of it was pressed.
    pub last: u64,
    pub hidden: bool,
    /// It comes right after another one, and another one right after it.
    after: bool,
    before: bool,
    steps: Vec<(f64, Face)>,
}

impl Stroke {
    /// What it is at `t`.
    pub fn face(&self, t: f64) -> &Face {
        let i = self.steps.partition_point(|s| s.0 <= t).max(1) - 1;
        &self.steps[i].1
    }

    /// What it ends up being.
    pub fn whole(&self) -> &Face {
        &self.steps[self.steps.len() - 1].1
    }

    fn at(at: f64, face: Face) -> Stroke {
        Stroke { clip: 0, at: at as u64, len: 0, last: at as u64, hidden: false, after: false, before: false, steps: vec![(at, face)] }
    }
}

/// As a keycap says it: what is printed on them, in any language.
fn label(name: &str) -> String {
    match name {
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        _ => {
            let mut c = name.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        }
    }
}

fn caps(name: &str, mods: &str) -> Vec<String> {
    mods.split('+').filter(|m| !m.is_empty()).chain([name]).map(label).collect()
}

/// What is typed, pressed again or held, put together.
fn grouped(keys: &[Pressed]) -> Vec<Stroke> {
    let mut out: Vec<Stroke> = vec![];
    // The last one is a word that can still grow.
    let mut open = false;
    for k in keys {
        let near = |s: &Stroke, ms: f64| k.t - s.last as f64 <= ms;
        match &k.what {
            What::Text(text) => {
                // A space ends a word; what comes at once may bring its own.
                for part in text.split_inclusive(char::is_whitespace) {
                    let word = part.trim_end();
                    if !word.is_empty() {
                        match out.last_mut().filter(|s| open && near(s, TYPING)) {
                            Some(s) => {
                                let Face::Word(mut w) = s.whole().clone() else { continue };
                                w.push_str(word);
                                s.steps.push((k.t, Face::Word(w)));
                                s.last = k.t as u64;
                            }
                            None => out.push(Stroke::at(k.t, Face::Word(word.to_owned()))),
                        }
                    }
                    open = part.len() == word.len();
                }
            }
            What::Key { name, mods, rep } => {
                if name == "backspace" && mods.is_empty() {
                    if let Some(s) = out.last_mut().filter(|s| open && near(s, TYPING)) {
                        let Face::Word(mut w) = s.whole().clone() else { continue };
                        if w.pop().is_some() && !w.is_empty() {
                            s.steps.push((k.t, Face::Word(w)));
                            s.last = k.t as u64;
                            continue;
                        }
                    }
                }
                open = false;
                let caps = caps(name, mods);
                let same = out.last_mut().filter(|s| matches!(s.whole(), Face::Caps(c, _) if *c == caps) && near(s, AGAIN));
                if let Some(s) = same {
                    if !rep {
                        let Face::Caps(_, n) = s.whole() else { continue };
                        let n = n + 1;
                        s.steps.push((k.t, Face::Caps(caps, n)));
                    }
                    s.last = k.t as u64;
                    continue;
                }
                let held = |s: &Stroke| matches!(s.whole(), Face::Caps(c, _) if *c == ["Super"]) && near(s, HOLDING);
                if mods.split('+').any(|m| m == "super") && out.last().is_some_and(held) {
                    out.pop();
                }
                out.push(Stroke::at(k.t, Face::Caps(caps, 1)));
            }
        }
    }
    out
}

/// The keys in the log of a clip.
pub fn pressed(clip: &Clip) -> Vec<Pressed> {
    super::plan::log(clip).keys
}

/// The stretches of a log, ms, of what begins at each of `starts`.
pub fn stretches(keys: &[Pressed], starts: &[u64]) -> Vec<(u64, u64)> {
    grouped(keys).iter().filter(|s| starts.contains(&s.at)).map(|s| (s.at, s.last)).collect()
}

/// Everything to show of a clip, without what was deleted. What is hidden
/// takes no place from the others.
pub fn strokes(p: &Project, clip: &Clip, keys: &[Pressed]) -> Vec<Stroke> {
    let look = &p.keys;
    let mut all = grouped(keys);
    for s in &mut all {
        s.clip = clip.id;
    }
    let of = |s: &Stroke| look.out.iter().find(|o| o.clip == clip.id && o.at == s.at);
    all.retain(|s| !of(s).is_some_and(|o| o.gone));
    for s in &mut all {
        s.hidden = of(s).is_some();
    }
    let seen: Vec<u64> = all.iter().filter(|s| !s.hidden).map(|s| s.at).collect();
    let mut until = 0;
    for s in &mut all {
        // It stays as long whatever the speed it goes at.
        let speed = p.timeline.iter().find(|x| x.clip == clip.id && (x.from..x.to).contains(&s.at)).map_or(1.0, |x| x.speed);
        let speed = if speed.is_finite() { f64::from(speed).clamp(0.05, 100.0) } else { 1.0 };
        let mut end = s.last + (f64::from(look.stay.clamp(200, 10_000)) * speed) as u64;
        if !s.hidden {
            let next = seen.iter().find(|t| **t > s.at).copied().unwrap_or(u64::MAX);
            s.before = next <= end;
            s.after = until > 0 && s.at <= until;
            end = end.min(next);
            until = end;
        }
        s.len = end.min(clip.len).saturating_sub(s.at).max(1);
    }
    all
}

const PLATE: Rgba = [10, 10, 12, 226];
/// A cap and the edge under it: the ones that are held, and the one that does it.
const HELD: (Rgba, Rgba, Rgba) = ([58, 58, 66, 255], [32, 32, 37, 255], [240, 240, 244, 255]);
const HIT: (Rgba, Rgba, Rgba) = ([242, 242, 246, 255], [160, 160, 170, 255], [18, 18, 22, 255]);
const TIMES: Rgba = [255, 255, 255, 190];
const TYPED: Rgba = [248, 248, 250, 255];

/// In letters: a cap, the air in it and around it, its corner and its edge.
const CAP: f64 = 1.7;
const AIR: f64 = 0.52;
const GAP: f64 = 0.2;
const PAD: f64 = 0.3;
const ROUND: f64 = 0.4;
const EDGE: f64 = 0.11;

/// Where the plate can be: in what the platforms leave, and inside of the
/// recording, not on its edges, whatever there is around it.
fn room(laid: &Laid, size: (f64, f64)) -> Card {
    let (area, over) = (laid.words(), laid.window.unwrap_or(laid.card));
    let whole = over.x <= 0.0 && over.y <= 0.0 && over.x + over.w >= size.0 && over.y + over.h >= size.1;
    if laid.window.is_none() && whole {
        return area;
    }
    let inset = laid.short() * 0.025;
    let cut = |a: (f64, f64), b: (f64, f64)| {
        let (from, to) = (a.0.max(b.0) + inset, (a.0 + a.1).min(b.0 + b.1) - inset);
        // So little of it that nothing fits: over what is around, then.
        if to - from < a.1 * 0.2 { a } else { (from, to - from) }
    };
    let ((x, w), (y, h)) = (cut((area.x, area.w), (over.x, over.w)), cut((area.y, area.h), (over.y, over.h)));
    Card { x, y, w, h }
}

/// Where the plate of `w` by `h` goes: at its place in the `room` there is,
/// and off the captions and the webcam.
fn place(look: &KeysLook, laid: &Laid, size: (f64, f64), (w, h): (f64, f64), busy: &[Card]) -> (f64, f64) {
    let area = room(laid, size);
    let gap = laid.short() * 0.02;
    let name = if PLACES.contains(&look.place.as_str()) { look.place.as_str() } else { "bottom" };
    let x = match name {
        n if n.ends_with("left") => area.x,
        n if n.ends_with("right") => area.x + area.w - w,
        _ => area.x + (area.w - w) / 2.0,
    };
    let top = name.starts_with("top");
    let floor = (area.y + area.h).min(size.1 * notes::FLOOR);
    let mut y = if top { area.y.max(size.1 * (1.0 - notes::FLOOR)) } else { floor - h };
    // Out of the way of one it can fall on the other.
    for _ in 0..busy.len() {
        for b in busy {
            if x < b.x + b.w && b.x < x + w && y < b.y + b.h && b.y < y + h {
                y = if top { b.y + b.h + gap } else { b.y - gap - h };
            }
        }
    }
    (x, y.clamp(0.0, (size.1 - h).max(0.0)))
}

/// Where captions of two rows are.
pub fn captions(p: &Project, laid: &Laid, (w, h): (u32, u32)) -> Option<Card> {
    if !p.captions.on || p.captions.lines.is_empty() {
        return None;
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let size = if p.captions.size > 0.0 { p.captions.size.min(0.3) } else { 0.045 };
    let tall = f64::from(size) * w.min(h) * 2.94;
    let wide = w * notes::WIDEST;
    let (x, y) = laid.spot(p.captions.place).middle((wide, tall), (w, h));
    Some(Card { x: x - wide / 2.0, y: y - tall / 2.0, w: wide, h: tall })
}

/// `face` on its plate, and where.
pub fn draw(face: &Face, look: &KeysLook, laid: &Laid, (w, h): (u32, u32), busy: &[Card]) -> Option<Sprite> {
    let size = (f64::from(w), f64::from(h));
    let hand = Hand { font: "", bold: true, center: false, wrap: None };
    let texts: Vec<Arc<words::Words>> = match face {
        Face::Caps(caps, times) => {
            let more = (*times > 1).then(|| format!("×{times}"));
            caps.iter().cloned().chain(more).map(|t| words::words(&t, hand)).collect()
        }
        Face::Word(word) => {
            let n = word.chars().count();
            let end: String = word.chars().skip(n.saturating_sub(LONGEST)).collect();
            vec![words::words(&if n > LONGEST { format!("…{end}") } else { end }, hand)]
        }
    };
    let caps = match face {
        Face::Caps(caps, _) => caps.len(),
        Face::Word(_) => 0,
    };
    let em = |t: &words::Words| f64::from(t.w) / 100.0;
    // The caps, square at least; the rest is as wide as it is.
    let wide = |i: usize| if i < caps { (em(&texts[i]) + 2.0 * AIR).max(CAP) } else { em(&texts[i]) + 2.0 * PAD };
    let long: f64 = (0..texts.len()).map(wide).sum::<f64>() + GAP * (texts.len() - 1) as f64 + 2.0 * PAD;
    let look_size = if look.size.is_finite() && look.size > 0.0 { f64::from(look.size).clamp(0.01, 0.2) } else { f64::from(KeysLook::default().size) };
    let px = (look_size * size.0.min(size.1)).min(room(laid, size).w / long);
    let (bw, bh) = (long * px, (CAP + EDGE + 2.0 * PAD) * px);
    let (x, y) = place(look, laid, size, (bw, bh), busy);
    let (mut pm, sx, sy, at) = notes::sheet(x, y, bw, bh, 1.0, (w, h))?;
    let fill = |pm: &mut tiny_skia::Pixmap, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba| {
        let r = frame::rrect(frame::R::new(at.0 + x as f32, at.1 + y as f32, w as f32, h as f32), r as f32)?;
        pm.fill_path(&r, &frame::paint(c), FillRule::Winding, Transform::identity(), None);
        Some(())
    };
    fill(&mut pm, 0.0, 0.0, bw, bh, (ROUND + PAD) * px, PLATE)?;
    let mut x = PAD * px;
    for (i, t) in texts.iter().enumerate() {
        let w = wide(i) * px;
        let mut ink = if caps == 0 { TYPED } else { TIMES };
        if i < caps {
            let (cap, edge, letters) = if i + 1 == caps { HIT } else { HELD };
            fill(&mut pm, x, PAD * px, w, (CAP + EDGE) * px, ROUND * px, edge)?;
            fill(&mut pm, x, PAD * px, w, CAP * px, ROUND * px, cap)?;
            ink = letters;
        }
        let (tw, th) = (em(t) * px, f64::from(t.h) / 100.0 * px);
        let mid = if caps == 0 { bh / 2.0 } else { (PAD + CAP / 2.0) * px };
        t.draw(&mut pm, (at.0 + (x + (w - tw) / 2.0) as f32, at.1 + (mid - th / 2.0) as f32), px as f32, ink);
        x += w + GAP * px;
    }
    Some(Sprite { pix: Arc::new(pm), x: sx, y: sy, alpha: 1.0 })
}

/// How much of it is seen: it comes and goes, but not between two in a row.
pub fn solid(s: &Stroke, t: f64, speed: f64) -> f32 {
    let age = if s.after { f64::INFINITY } else { (t - s.at as f64) / speed };
    let left = if s.before { f64::INFINITY } else { ((s.at + s.len) as f64 - t) / speed };
    notes::fade(age, left)
}

#[cfg(test)]
mod tests {
    use super::super::super::project::{KeyOut, Piece};
    use super::*;

    fn key(t: f64, name: &str, mods: &str) -> Pressed {
        Pressed { t, what: What::Key { name: name.into(), mods: mods.into(), rep: false } }
    }

    fn held(t: f64, name: &str) -> Pressed {
        Pressed { t, what: What::Key { name: name.into(), mods: String::new(), rep: true } }
    }

    fn typed(from: f64, text: &str) -> Vec<Pressed> {
        text.chars().enumerate().map(|(i, c)| Pressed { t: from + 100.0 * i as f64, what: What::Text(c.to_string()) }).collect()
    }

    fn says(keys: &[Pressed]) -> Vec<String> {
        grouped(keys).iter().map(|s| s.whole().says()).collect()
    }

    #[test]
    fn combinations_and_repeats() {
        let keys = [
            key(0.0, "p", "ctrl+shift"),
            key(2000.0, "left", ""),
            key(2300.0, "left", ""),
            key(2600.0, "left", ""),
            key(9000.0, "left", ""),
            // Held: one time, for as long as it was.
            key(12_000.0, "backspace", ""),
            held(12_500.0, "backspace"),
            held(12_530.0, "backspace"),
            // Super on its way to something else, and on its own.
            key(20_000.0, "super", ""),
            key(20_200.0, "left", "super"),
            key(30_000.0, "super", ""),
            key(40_000.0, "pagedown", ""),
        ];
        assert_eq!(says(&keys), ["Ctrl + Shift + P", "← ×3", "←", "Backspace", "Super + ←", "Super", "Page Down"]);
        let all = grouped(&keys);
        assert_eq!((all[1].at, all[1].last), (2000, 2600));
        assert_eq!(all[3].last, 12_530);
        // It counts as it goes.
        assert_eq!(all[1].face(2000.0).says(), "←");
        assert_eq!(all[1].face(2400.0).says(), "← ×2");
    }

    #[test]
    fn words_as_they_are_typed() {
        let mut keys = typed(0.0, "hola, mundo");
        keys.push(key(1200.0, "backspace", ""));
        keys.push(key(1300.0, "backspace", ""));
        keys.extend(typed(1400.0, "it"));
        keys.push(key(1700.0, "enter", ""));
        keys.extend(typed(1800.0, "ls"));
        keys.extend(typed(9000.0, "x"));
        keys.push(key(9100.0, "backspace", ""));
        assert_eq!(says(&keys), ["hola,", "munit", "Enter", "ls", "x", "Backspace"]);
        let all = grouped(&keys);
        assert_eq!(all[0].face(250.0).says(), "hol");
        assert_eq!(all[1].face(1250.0).says(), "mund");
        // All of it at once, from an input method.
        assert_eq!(says(&[Pressed { t: 5.0, what: What::Text("dos palabras ".into()) }]), ["dos", "palabras"]);
        assert!(!format!("{:?}", all).contains("hol"), "it says nothing of what was typed");
    }

    fn project() -> (Project, Vec<Pressed>) {
        let mut p = Project::default();
        p.clips.push(Clip { id: 1, len: 20_000, width: 1920, height: 1080, ..Clip::default() });
        p.timeline.push(Piece { clip: 1, from: 0, to: 20_000, ..Piece::default() });
        let keys = vec![key(1000.0, "c", "ctrl"), key(1500.0, "v", "ctrl"), key(9000.0, "enter", "")];
        (p, keys)
    }

    #[test]
    fn one_at_a_time_for_as_long_as_it_says() {
        let (mut p, keys) = project();
        p.keys.stay = 1000;
        let of = |p: &Project| strokes(p, &p.clips[0], &keys).iter().map(|s| (s.at, s.len, s.hidden)).collect::<Vec<_>>();
        assert_eq!(of(&p), [(1000, 500, false), (1500, 1000, false), (9000, 1000, false)]);
        // Twice as fast it still stays a second.
        p.timeline[0].speed = 2.0;
        assert_eq!(of(&p)[2], (9000, 2000, false));
        p.timeline[0].speed = 1.0;
        // Hidden it is still there, but it takes nothing from the one before.
        p.keys.out.push(KeyOut { clip: 1, at: 1500, gone: false });
        assert_eq!(of(&p), [(1000, 1000, false), (1500, 1000, true), (9000, 1000, false)]);
        p.keys.out[0].gone = true;
        assert_eq!(of(&p), [(1000, 1000, false), (9000, 1000, false)]);
        p.keys.out[0].clip = 2;
        assert_eq!(of(&p).len(), 3);
        // No fade between two in a row.
        let all = strokes(&p, &p.clips[0], &keys);
        assert_eq!((solid(&all[0], 1499.0, 1.0), solid(&all[1], 1500.0, 1.0)), (1.0, 1.0));
        assert!(solid(&all[0], 1001.0, 1.0) < 0.1 && solid(&all[1], 2499.0, 1.0) < 0.1 && solid(&all[2], 9001.0, 1.0) < 0.1);
    }

    #[test]
    fn inside_the_safe_area_and_off_the_captions() {
        let (mut p, _) = project();
        let face = Face::Caps(vec!["Ctrl".into(), "Shift".into(), "P".into()], 1);
        // Of the shape of the recording, to its edges and with something around.
        for (w, h, pad) in [(1920u32, 1080u32, 0.0f32), (1920, 1080, 0.06), (1920, 1080, 0.2), (1080, 1920, 0.06), (1080, 1080, 0.06)] {
            p.frame.pad = [pad; 4];
            let laid = super::super::layout::lay(&p, 0, w, h);
            let area = laid.words();
            let over = laid.window.unwrap_or(laid.card);
            for at in PLACES.iter().chain(&["", "nowhere"]) {
                p.keys.place = (*at).to_string();
                let s = draw(&face, &p.keys, &laid, (w, h), &[]).unwrap();
                let (x, y, sw, sh) = (f64::from(s.x), f64::from(s.y), f64::from(s.pix.width()), f64::from(s.pix.height()));
                assert!(x >= area.x - 2.0 && x + sw <= area.x + area.w + 3.0, "{at} {w}x{h}");
                assert!(y >= area.y - 2.0 && y + sh <= area.y + area.h + 3.0, "{at} {w}x{h}: {y}+{sh} {area:?}");
                assert_eq!(y > f64::from(h) / 2.0, !at.starts_with("top"), "{at}");
                assert!(x > over.x && y > over.y && x + sw < over.x + over.w && y + sh < over.y + over.h, "{at} {w}x{h} {pad}: out of {over:?}");
                let busy = Card { x: 0.0, y: y - 5.0, w: f64::from(w), h: 60.0 };
                let off = draw(&face, &p.keys, &laid, (w, h), &[busy]).unwrap();
                let (oy, oh) = (f64::from(off.y), f64::from(off.pix.height()));
                assert!(oy + oh <= busy.y + 1.0 || oy >= busy.y + busy.h - 2.0, "{at}: {oy}+{oh} {busy:?}");
            }
        }
        let laid = super::super::layout::lay(&p, 0, 1920, 1080);
        assert!(captions(&p, &laid, (1920, 1080)).is_none());
        // Something endless is made to fit, not cut.
        let long = Face::Word("w".repeat(200));
        let s = draw(&long, &KeysLook { size: 0.2, ..KeysLook::default() }, &laid, (1920, 1080), &[]).unwrap();
        assert!(s.x >= 0 && s.x + s.pix.width() as i32 <= 1920);
    }
}
