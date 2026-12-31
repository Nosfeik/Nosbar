//! Icons that move when it says something. How it is written is in
//! `assets/icons/MOTION.md`: on the parts of the SVG themselves, in
//! `data-pose` (held) and `data-play` (once, there and back).
//! `Element::moves` has the same for a glyph of the font, all of it at once.
//!
//! What sets one off (`When`, Ajustes → Animaciones → Íconos):
//! - A click or a key that did something: the icons of that control, once
//!   (`Playing::used`, `press`). The engine knows it, no view says anything.
//! - What it stands for is something else: once, where the view says what that
//!   is (`Element::tells`).
//! - The pointer over the control: only where the view says that the movement
//!   shows what the click will do (`Element::hints`), or everywhere if that is
//!   what was chosen.
//!
//! `Playing::look` and `viewed` find them, `step` puts them where they are at
//! the time of the frame, and `at` is what is painted. One that is at rest is
//! the picture everybody else gets (`icons::raster`), and while none moves no
//! frame is asked for.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Display;
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use cosmic_text::SwashImage;
use resvg::usvg;
use tiny_skia::{FillRule, Mask, MaskType, Paint, Path as Shape, PathBuilder, PathSegment, Pixmap, PixmapPaint, Stroke, Transform};

use super::element::{Element, Key, Kind};
use super::icons;
use super::layout::{child_at, child_count, element_at};
use super::morph::Ease;
use super::state::Path;
use super::transition::{self, lerp, Motion};

/// The longest a play and a pose take, with their delay.
pub const PLAY_MOST: u32 = 450;
pub const POSE_MOST: u32 = 250;
const PLAY: u32 = 320;
const POSE: u32 = 200;
/// The way back of a pose: all its parts together.
const BACK: u32 = 160;

/// For `Element::moves`: what a glyph of the font can do.
pub const NUDGE_RIGHT: &str = "move 2.25 0";
pub const NUDGE_LEFT: &str = "move -2.25 0";
pub const NUDGE_UP: &str = "move 0 -2.25";
pub const NUDGE_DOWN: &str = "move 0 2.25";
pub const QUARTER_TURN: &str = "from turn -90";
pub const POP: &str = "scale 0.85 > 1.12";
/// A bell, from where it hangs.
pub const RING: &str = "turn 14 > -11 > 6 at 12 3 in 440";
/// Something that is gone, or was refused.
pub const SHAKE: &str = "move -2.25 0 > 2.25 0 > -1.125 0 in 360";

/// Ajustes → Animaciones → Íconos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// A click, a change, and the few that hint (`Element::hints`).
    Used,
    /// And all of them under the pointer.
    Hover,
    Never,
}

/// Like the ones of `transition`: the process's, and in the tests each one's.
fn set<T>(f: impl FnOnce(&AtomicU8) -> T) -> T {
    #[cfg(not(test))]
    {
        static SET: AtomicU8 = AtomicU8::new(0);
        f(&SET)
    }
    #[cfg(test)]
    {
        thread_local!(static SET: AtomicU8 = const { AtomicU8::new(0) });
        SET.with(f)
    }
}
pub fn set_when(w: When) {
    set(|s| s.store(w as u8, Ordering::Relaxed));
}
pub fn when() -> When {
    match set(|s| s.load(Ordering::Relaxed)) {
        0 => When::Used,
        1 => When::Hover,
        _ => When::Never,
    }
}

/// What an icon stands for (`Element::tells`).
#[derive(Clone, Debug, PartialEq)]
pub struct Tells {
    /// Whose it is: the icon may go to another place of the view.
    pub key: Key,
    pub is: i64,
    pub news: News,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// That it is something else.
    Other,
    /// That there is more of it, or some where there was none.
    More,
    /// The same as `Other`, and that it is there at all: its window opens to say it.
    There,
}

/// What a glyph of the font that is pressed, or that tells `news`, does if
/// its view says nothing (`Element::moves`). None: it stays still.
fn usual(glyph: &str, news: bool) -> Option<&'static str> {
    Some(match glyph.chars().next()? {
        // Bells: ringing, asleep, crossed out.
        '\u{e0ce}' | '\u{e5e8}' | '\u{e5ee}' | '\u{e0d4}' => RING,
        // Without a network, without sound, a warning.
        '\u{e4f4}' | '\u{e45c}' | '\u{e4e0}' if news => SHAKE,
        _ if news => POP,
        // Again, undo.
        '\u{e036}' => "from turn -360 in 440",
        '\u{e038}' => "from turn 360 in 440",
        // Back, and carets.
        '\u{e058}' | '\u{e138}' | '\u{e5a4}' => NUDGE_LEFT,
        '\u{e13a}' | '\u{e5a6}' => NUDGE_RIGHT,
        '\u{e13c}' => NUDGE_UP,
        '\u{e136}' => NUDGE_DOWN,
        // Close, new.
        '\u{e4f6}' | '\u{e3d4}' => QUARTER_TURN,
        // Delete, copy, pin.
        '\u{e4a6}' | '\u{e1ca}' | '\u{e3e2}' | '\u{e3e4}' => POP,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verb {
    Move,
    Turn,
    Scale,
    Fade,
    Draw,
    Become,
}

/// What a part goes through: at rest first and last, except `from`.
#[derive(Debug)]
enum Keys {
    Num(Vec<[f32; 2]>),
    Shape(Vec<Shape>),
    /// While it is read: which of the `Reader`'s.
    Later { shapes: usize, from: bool },
}

#[derive(Debug)]
struct Track {
    verb: Verb,
    keys: Keys,
    /// A pose, not a play.
    held: bool,
    /// It does not start at rest.
    from: bool,
    around: (f32, f32),
    after: u32,
    ms: u32,
    pace: Pace,
    /// A `fade` of a part that is hidden at rest.
    hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    Out,
    Spring,
    Even,
}

impl Track {
    fn legs(&self) -> usize {
        match &self.keys {
            Keys::Num(k) => k.len() - 1,
            Keys::Shape(k) => k.len() - 1,
            Keys::Later { .. } => 1,
        }
    }

    /// Where it is along its keys with nobody over it.
    fn rest(&self) -> f32 {
        if self.held { 0.0 } else { self.legs() as f32 }
    }

    /// The same, `ms` after it started.
    fn along(&self, ms: f32) -> f32 {
        let t = ((ms - self.after as f32) / self.ms as f32).clamp(0.0, 1.0);
        let legs = self.legs();
        let leg = ((t * legs as f32) as usize).min(legs - 1);
        let t = t * legs as f32 - leg as f32;
        leg as f32
            + match self.pace {
                Pace::Even => t,
                Pace::Spring if leg == legs - 1 => Ease::Spring.at(t),
                _ if leg == 0 => transition::ease_out(t),
                // From a standstill: the same curve, also to start.
                _ if t < 0.5 => (1.0 - transition::ease_out(1.0 - 2.0 * t)) / 2.0,
                _ => (1.0 + transition::ease_out(2.0 * t - 1.0)) / 2.0,
            }
    }

    fn ends(&self) -> u32 {
        self.after + self.ms
    }

    fn num(&self, at: f32) -> [f32; 2] {
        let Keys::Num(k) = &self.keys else { return [0.0; 2] };
        let i = (at.max(0.0) as usize).min(k.len() - 2);
        let t = at - i as f32;
        [lerp(k[i][0], k[i + 1][0], t), lerp(k[i][1], k[i + 1][1], t)]
    }

    fn shape(&self, at: f32) -> Option<Shape> {
        let Keys::Shape(k) = &self.keys else { return None };
        let i = (at.max(0.0) as usize).min(k.len() - 2);
        blend(&k[i], &k[i + 1], at - i as f32)
    }

    fn transform(&self, at: f32) -> Transform {
        let ([x, y], (cx, cy)) = (self.num(at), self.around);
        match self.verb {
            Verb::Move => Transform::from_translate(x, y),
            Verb::Turn => Transform::from_rotate_at(x, cx, cy),
            Verb::Scale => Transform::from_row(x, 0.0, 0.0, y, cx - cx * x, cy - cy * y),
            _ => Transform::identity(),
        }
    }
}

/// A shape on its way to another with the same commands.
fn blend(a: &Shape, b: &Shape, t: f32) -> Option<Shape> {
    let mix = |p: tiny_skia::Point, q: tiny_skia::Point| (lerp(p.x, q.x, t), lerp(p.y, q.y, t));
    let mut out = PathBuilder::new();
    for pair in a.segments().zip(b.segments()) {
        match pair {
            (PathSegment::MoveTo(p), PathSegment::MoveTo(q)) => {
                let (x, y) = mix(p, q);
                out.move_to(x, y);
            }
            (PathSegment::LineTo(p), PathSegment::LineTo(q)) => {
                let (x, y) = mix(p, q);
                out.line_to(x, y);
            }
            (PathSegment::QuadTo(p1, p), PathSegment::QuadTo(q1, q)) => {
                let ((x1, y1), (x, y)) = (mix(p1, q1), mix(p, q));
                out.quad_to(x1, y1, x, y);
            }
            (PathSegment::CubicTo(p1, p2, p), PathSegment::CubicTo(q1, q2, q)) => {
                let ((x1, y1), (x2, y2), (x, y)) = (mix(p1, q1), mix(p2, q2), mix(p, q));
                out.cubic_to(x1, y1, x2, y2, x, y);
            }
            (PathSegment::Close, PathSegment::Close) => out.close(),
            _ => return None,
        }
    }
    out.finish()
}

fn alike(a: &Shape, b: &Shape) -> bool {
    a.verbs() == b.verbs()
}

/// The piece of a stroke from `a` to `b`, of 0 to 1.
fn piece(path: &Shape, a: f32, b: f32) -> Option<Shape> {
    const STEPS: usize = 16;
    // Each contour as a line of points, close to one another in the curves.
    let mut lines: Vec<Vec<tiny_skia::Point>> = Vec::new();
    for s in path.segments() {
        let from = lines.last().and_then(|l| l.last()).copied().unwrap_or_default();
        let mut curve = |f: &dyn Fn(f32) -> (f32, f32)| {
            let to = (1..=STEPS).map(|i| tiny_skia::Point::from(f(i as f32 / STEPS as f32)));
            lines.last_mut().expect("a contour").extend(to);
        };
        match s {
            PathSegment::MoveTo(p) => lines.push(vec![p]),
            PathSegment::LineTo(p) => lines.last_mut()?.push(p),
            PathSegment::QuadTo(p1, p) => curve(&|t| {
                let u = 1.0 - t;
                let f = |a: f32, b: f32, c: f32| u * u * a + 2.0 * u * t * b + t * t * c;
                (f(from.x, p1.x, p.x), f(from.y, p1.y, p.y))
            }),
            PathSegment::CubicTo(p1, p2, p) => curve(&|t| {
                let u = 1.0 - t;
                let f = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
                (f(from.x, p1.x, p2.x, p.x), f(from.y, p1.y, p2.y, p.y))
            }),
            PathSegment::Close => {
                let line = lines.last_mut()?;
                line.push(line[0]);
            }
        }
    }
    let far = |p: &[tiny_skia::Point]| (p[1].x - p[0].x).hypot(p[1].y - p[0].y);
    let whole: f32 = lines.iter().flat_map(|l| l.windows(2)).map(far).sum();
    let (a, b) = (a.max(0.0) * whole, b.min(1.0) * whole);
    let mut out = PathBuilder::new();
    let mut gone = 0.0;
    for line in &lines {
        let mut on = false;
        for w in line.windows(2) {
            let d = far(w);
            let (s, e) = ((a - gone).max(0.0), (b - gone).min(d));
            gone += d;
            if d <= 0.0 || e - s <= 0.0 {
                continue;
            }
            let at = |t: f32| (lerp(w[0].x, w[1].x, t / d), lerp(w[0].y, w[1].y, t / d));
            if !on {
                let (x, y) = at(s);
                out.move_to(x, y);
                on = true;
            }
            let (x, y) = at(e);
            out.line_to(x, y);
        }
    }
    out.finish()
}

#[derive(Debug)]
enum Node {
    Group { tracks: Range<usize>, mask: Option<Vec<Node>>, kids: Vec<Node> },
    /// `place`: what the `transform`s of the file do to it, stroke and all.
    Part { tracks: Range<usize>, place: Transform, path: Shape, fill: Option<(u8, FillRule)>, stroke: Option<(u8, Stroke)>, visible: bool },
}

/// The movement of an icon, or of a whole glyph (with nothing in `nodes`).
#[derive(Debug)]
pub struct Moves {
    nodes: Vec<Node>,
    tracks: Vec<Track>,
}

// ---------------------------------------------------------------- reading

fn said<T, E: Display>(r: Result<T, E>, of: &str) -> Result<T, String> {
    r.map_err(|e| format!("{of}: {e}"))
}

/// What `become` turns into, drawn like the element it is on.
type Shapes<'a> = (&'a str, Option<&'a str>, &'a mut Vec<String>);

/// One movement: `[from] verb numbers [> numbers]… [at X Y] [after MS] [in MS] [pace]`.
/// What a `become` turns into is left at the end of `shapes`.
fn track(text: &str, held: bool, hidden: bool, shapes: Option<Shapes>) -> Result<Track, String> {
    let mut words = text.split_whitespace().peekable();
    let from = words.next_if_eq(&"from").is_some();
    let verb = match words.next().unwrap_or_default() {
        "move" => Verb::Move,
        "turn" => Verb::Turn,
        "scale" => Verb::Scale,
        "fade" => Verb::Fade,
        "draw" => Verb::Draw,
        "become" => Verb::Become,
        w => return Err(format!("“{text}”: “{w}” is none of move, turn, scale, fade, draw, become")),
    };
    let mut steps: Vec<Vec<&str>> = vec![Vec::new()];
    let number = |w: Option<&str>| w.and_then(|w| w.parse::<f32>().ok()).filter(|n| n.is_finite()).ok_or(format!("“{text}”: a number is missing"));
    let (mut around, mut after, mut ms, mut pace) = ((12.0, 12.0), 0, if held { POSE } else { PLAY }, Pace::Out);
    let mut timed = false;
    while let Some(w) = words.next() {
        match w {
            ">" if !timed => steps.push(Vec::new()),
            "at" => around = (number(words.next())?, number(words.next())?),
            "after" => after = number(words.next())? as u32,
            "in" => ms = number(words.next())? as u32,
            "out" => pace = Pace::Out,
            "spring" => pace = Pace::Spring,
            "even" => pace = Pace::Even,
            w if timed => return Err(format!("“{text}”: “{w}” after the timing")),
            w => {
                steps.last_mut().expect("a step").push(w);
                continue;
            }
        }
        timed = w != ">";
    }
    if ms == 0 {
        return Err(format!("“{text}”: in 0"));
    }
    if held && (from || steps.len() > 1) {
        return Err(format!("“{text}”: a pose is one place, without from or steps"));
    }
    let rest = match verb {
        Verb::Move | Verb::Turn => [0.0; 2],
        Verb::Scale => [1.0; 2],
        Verb::Fade => [if hidden { 0.0 } else { 1.0 }; 2],
        Verb::Draw => [0.0, 1.0],
        Verb::Become => {
            let Some((tag, rx, made)) = shapes else { return Err(format!("“{text}”: only a shape can become another")) };
            for s in &steps {
                made.push(shape_of(tag, rx, s).ok_or(format!("“{text}”: not the shape of a {tag}"))?);
            }
            // The shapes come once they are read (`Reader::node`).
            let keys = Keys::Later { shapes: 0, from };
            return Ok(Track { verb, keys, held, from, around, after, ms, pace, hidden });
        }
    };
    let mut keys = Vec::new();
    for s in &steps {
        let n = s.iter().map(|w| number(Some(w))).collect::<Result<Vec<f32>, _>>()?;
        keys.push(match (verb, n.as_slice()) {
            (Verb::Move, [x, y]) | (Verb::Scale | Verb::Draw, [x, y]) => [*x, *y],
            (Verb::Draw, [b]) => [0.0, *b],
            (Verb::Turn | Verb::Scale | Verb::Fade, [x]) => [*x, *x],
            _ => return Err(format!("“{text}”: not the numbers of {verb:?}")),
        });
    }
    Ok(Track { verb, keys: Keys::Num(ends(keys, rest, from, held)), held, from, around, after, ms, pace, hidden: hidden && verb == Verb::Fade })
}

/// The steps with the rest where it goes: before them, after them.
fn ends<T: Clone>(mut steps: Vec<T>, rest: T, from: bool, held: bool) -> Vec<T> {
    if !from {
        steps.insert(0, rest.clone());
    }
    if !held {
        steps.push(rest);
    }
    steps
}

fn shape_of(tag: &str, rx: Option<&str>, words: &[&str]) -> Option<String> {
    let names: &[&str] = match tag {
        "path" => return Some(format!(r#"<path d="{}"/>"#, words.join(" "))),
        "rect" => &["x", "y", "width", "height", "rx"],
        "circle" => &["cx", "cy", "r"],
        "line" => &["x1", "y1", "x2", "y2"],
        _ => return None,
    };
    let mut values = words.to_vec();
    if tag == "rect" && values.len() == 4 {
        values.push(rx.unwrap_or("0"));
    }
    if values.len() != names.len() || values.iter().any(|v| v.parse::<f32>().is_err()) {
        return None;
    }
    let all: String = names.iter().zip(values).map(|(n, v)| format!(r#" {n}="{v}""#)).collect();
    Some(format!("<{tag}{all}/>"))
}

/// The tracks of what has some, by the id it has or is given.
struct Reader {
    of: HashMap<String, Range<usize>>,
    tracks: Vec<Track>,
    /// What each `become` turns into.
    shapes: Vec<Vec<Shape>>,
}

impl Reader {
    fn nodes(&mut self, group: &usvg::Group) -> Result<Vec<Node>, String> {
        group.children().iter().map(|n| self.node(n)).collect()
    }

    fn node(&mut self, node: &usvg::Node) -> Result<Node, String> {
        let tracks = self.of.get(node.id()).cloned().unwrap_or_default();
        match node {
            usvg::Node::Group(g) => {
                if g.clip_path().is_some() || !g.filters().is_empty() || g.mask().is_some_and(|m| m.mask().is_some()) {
                    return Err("only plain masks".into());
                }
                let mask = g.mask().map(|m| self.nodes(m.root())).transpose()?;
                Ok(Node::Group { tracks, mask, kids: self.nodes(g)? })
            }
            usvg::Node::Path(p) => {
                let ink = |paint: &usvg::Paint| if let usvg::Paint::Color(c) = paint { Ok(c.red) } else { Err("one color".to_owned()) };
                let path = p.data().clone();
                for t in &mut self.tracks[tracks.clone()] {
                    if let Keys::Later { shapes, from } = t.keys {
                        let to = std::mem::take(&mut self.shapes[shapes]);
                        if to.iter().any(|s| !alike(s, &path)) {
                            return Err("become: it does not have the same commands as the shape".into());
                        }
                        t.keys = Keys::Shape(ends(to, path.clone(), from, t.held));
                    }
                }
                let rule = |r| if r == usvg::FillRule::EvenOdd { FillRule::EvenOdd } else { FillRule::Winding };
                // (A line has nothing to fill.)
                let flat = p.data().bounds().width() == 0.0 || p.data().bounds().height() == 0.0;
                let fill = p.fill().filter(|_| !flat).map(|f| Ok::<_, String>((ink(f.paint())?, rule(f.rule())))).transpose()?;
                let stroke = p.stroke().map(|s| Ok::<_, String>((ink(s.paint())?, s.to_tiny_skia()))).transpose()?;
                Ok(Node::Part { tracks, place: p.abs_transform(), path, fill, stroke, visible: p.is_visible() })
            }
            _ => Err("only shapes".into()),
        }
    }
}

const HEAD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" stroke="#000">"##;

impl Moves {
    /// The ones of an icon. None: it has none.
    pub fn read(svg: &str) -> Result<Option<Self>, String> {
        if !svg.contains("data-") {
            return Ok(None);
        }
        let doc = said(usvg::roxmltree::Document::parse(svg), "XML")?;
        let mut tracks = Vec::new();
        let mut of = HashMap::new();
        // How many shapes each `become` has.
        let mut shapes: Vec<String> = Vec::new();
        let mut each: Vec<usize> = Vec::new();
        let mut ids: Vec<(usize, String)> = Vec::new();
        for n in doc.descendants().filter(|n| n.is_element()) {
            let (first, tag) = (tracks.len(), n.tag_name().name());
            let hidden = n.ancestors().any(|a| a.attribute("visibility") == Some("hidden"));
            if let Some(a) = n.attributes().find(|a| a.name().starts_with("data-") && !["data-pose", "data-play"].contains(&a.name())) {
                return Err(format!("{} is neither data-pose nor data-play", a.name()));
            }
            for (name, held) in [("data-pose", true), ("data-play", false)] {
                for text in n.attribute(name).into_iter().flat_map(|t| t.split(';')).filter(|t| !t.trim().is_empty()) {
                    let had = shapes.len();
                    let made = (tag != "g").then_some((tag, n.attribute("rx"), &mut shapes));
                    let mut t = track(text, held, hidden, made)?;
                    if let Keys::Later { shapes: at, .. } = &mut t.keys {
                        *at = each.len();
                        each.push(shapes.len() - had);
                    }
                    tracks.push(t);
                }
            }
            let mine = first..tracks.len();
            if mine.is_empty() {
                continue;
            }
            if !["g", "path", "rect", "circle", "line"].contains(&tag) {
                return Err(format!("a {tag} does not move"));
            }
            if tag != "g" && n.has_attribute("mask") {
                return Err("a movement on a shape with a mask: put it in a <g>".into());
            }
            for once in [Verb::Fade, Verb::Draw, Verb::Become] {
                if tracks[mine.clone()].iter().filter(|t| t.verb == once).count() > 1 {
                    return Err(format!("{once:?} twice in the same part"));
                }
            }
            // The scale last, on the shape as it is; then the turns.
            tracks[mine.clone()].sort_by_key(|t| t.verb as u8);
            let id = n.attribute("id").map_or_else(|| format!("moves-{first}"), str::to_owned);
            if n.attribute("id").is_none() {
                ids.push((n.range().start + 1 + tag.len(), format!(r#" id="{id}""#)));
            }
            of.insert(id, mine);
        }
        if tracks.is_empty() {
            return Ok(None);
        }
        let mut named = svg.to_owned();
        for (at, id) in ids.iter().rev() {
            named.insert_str(*at, id);
        }
        let opt = usvg::Options::default();
        let made = said(usvg::Tree::from_str(&format!("{HEAD}{}</svg>", shapes.concat()), &opt), "become")?;
        let mut made = made.root().children().iter().filter_map(|n| match n {
            usvg::Node::Path(p) => Some(p.data().clone()),
            _ => None,
        });
        let shapes: Vec<Vec<Shape>> = each.iter().map(|n| made.by_ref().take(*n).collect()).collect();
        if shapes.iter().zip(&each).any(|(s, n)| s.len() != *n) {
            return Err("become: a shape that cannot be drawn".into());
        }
        let tree = said(usvg::Tree::from_str(&named, &opt), "SVG")?;
        let mut r = Reader { of, tracks, shapes };
        let nodes = r.nodes(tree.root())?;
        if r.tracks.iter().any(|t| matches!(t.keys, Keys::Later { .. })) {
            return Err("become on something that is not drawn".into());
        }
        Ok(Some(Self { nodes, tracks: r.tracks }))
    }

    /// The one of `Element::moves`: it plays once.
    pub fn glyph(text: &str) -> Result<Self, String> {
        let tracks = text.split(';').map(|t| track(t, false, false, None)).collect::<Result<Vec<_>, _>>()?;
        if tracks.iter().any(|t| !matches!(t.verb, Verb::Move | Verb::Turn | Verb::Scale)) {
            return Err(format!("“{text}”: a glyph moves, turns and scales"));
        }
        Ok(Self { nodes: Vec::new(), tracks })
    }

    // ------------------------------------------------------------ time

    fn rest(&self) -> Vec<f32> {
        self.tracks.iter().map(Track::rest).collect()
    }

    fn is_rest(&self, at: &[f32]) -> bool {
        self.tracks.iter().zip(at).all(|(t, at)| t.rest() == *at || *at == 0.0 && !t.from)
    }

    fn lasts(&self, held: bool) -> u32 {
        self.tracks.iter().filter(|t| t.held == held).map(Track::ends).max().unwrap_or(0)
    }

    /// `ms` after the pointer came in, and stayed.
    pub fn on(&self, ms: f32) -> Vec<f32> {
        self.tracks.iter().map(|t| t.along(ms)).collect()
    }

    /// `ms` after it left, from where it was.
    pub fn off(&self, from: &[f32], ms: f32) -> Vec<f32> {
        let left = 1.0 - transition::ease_out(ms / BACK as f32);
        self.tracks.iter().zip(from).map(|(t, from)| if t.held { from * left } else { t.rest() }).collect()
    }

    // ------------------------------------------------------------ pictures

    /// All of it moves as one.
    pub fn whole(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Where the movements that are not of a part put what they are on.
    pub fn transform(&self, tracks: Range<usize>, at: &[f32]) -> Transform {
        tracks.fold(Transform::identity(), |t, i| t.pre_concat(self.tracks[i].transform(at[i])))
    }

    pub fn all(&self) -> Range<usize> {
        0..self.tracks.len()
    }

    /// `icons::raster` with its parts where they are at `at`.
    pub fn raster(&self, at: &[f32], size: f32, (w, h): (f32, f32)) -> Option<SwashImage> {
        let mut pm = Pixmap::new(w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)?;
        self.draw(&self.nodes, at, icons::fit(size, (w, h)), 1.0, false, &mut pm)?;
        Some(icons::coverage(&pm))
    }

    fn draw(&self, nodes: &[Node], at: &[f32], to: Transform, alpha: f32, shown: bool, pm: &mut Pixmap) -> Option<()> {
        for node in nodes {
            let (Node::Group { tracks, .. } | Node::Part { tracks, .. }) = node;
            let to = to.pre_concat(self.transform(tracks.clone(), at));
            let (mut alpha, mut shown) = (alpha, shown);
            let mut mine = tracks.clone().map(|i| (&self.tracks[i], at[i]));
            for (t, at) in mine.clone().filter(|(t, _)| t.verb == Verb::Fade) {
                (alpha, shown) = (alpha * t.num(at)[0].clamp(0.0, 1.0), shown || t.hidden);
            }
            if alpha < 1.0 / 255.0 {
                continue;
            }
            match node {
                Node::Group { mask: None, kids, .. } => self.draw(kids, at, to, alpha, shown, pm)?,
                Node::Group { mask: Some(mask), kids, .. } => {
                    let (mut layer, mut hole) = (Pixmap::new(pm.width(), pm.height())?, Pixmap::new(pm.width(), pm.height())?);
                    self.draw(kids, at, to, alpha, shown, &mut layer)?;
                    self.draw(mask, at, to, 1.0, false, &mut hole)?;
                    layer.apply_mask(&Mask::from_pixmap(hole.as_ref(), MaskType::Luminance));
                    pm.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
                Node::Part { visible, .. } if !visible && !shown => {}
                Node::Part { place, path, fill, stroke, .. } => {
                    let to = to.pre_concat(*place);
                    let other = mine.clone().find_map(|(t, at)| t.shape(at));
                    let path = other.as_ref().unwrap_or(path);
                    let ink = |v: u8| {
                        let mut p = Paint::default();
                        p.set_color_rgba8(v, v, v, (alpha * 255.0).round() as u8);
                        p
                    };
                    if let Some((v, rule)) = fill {
                        pm.fill_path(path, &ink(*v), *rule, to, None);
                    }
                    if let Some((v, stroke)) = stroke {
                        let [a, b] = mine.find(|(t, _)| t.verb == Verb::Draw).map_or([0.0, 1.0], |(t, at)| t.num(at));
                        if a <= 0.0 && b >= 1.0 {
                            pm.stroke_path(path, &ink(*v), stroke, to, None);
                        } else if let Some(path) = piece(path, a, b) {
                            pm.stroke_path(&path, &ink(*v), stroke, to, None);
                        }
                    }
                }
            }
        }
        Some(())
    }
}

// ---------------------------------------------------------------- what sets them off

thread_local! {
    /// What was read already, by the glyph or by what `Element::moves` says.
    static READ: RefCell<HashMap<String, Option<&'static Moves>>> = RefCell::default();
    /// A key did what a click on the control of this name does (`press`).
    static PRESSED: RefCell<Option<(Key, Instant)>> = const { RefCell::new(None) };
}

/// The keyboard did what a click on the control named `key` does: its icon
/// says so in the window that has it.
pub fn press(key: impl Into<Key>) {
    if when() != When::Never {
        PRESSED.set(Some((key.into(), transition::now())));
    }
}

/// A sign of an icon font: one character of the ranges for private use.
fn is_glyph(text: &str) -> bool {
    let mut c = text.chars();
    c.next().is_some_and(|c| matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{fffff}')) && c.next().is_none()
}

/// The movement of the icon or the glyph `text`, which has `moves` of the
/// view. One that is wrong is none (the tests look at each).
fn moves_of(text: &str, moves: Option<&'static str>) -> Option<&'static Moves> {
    let own = icons::find(text);
    let key = own.map(|_| text).or(moves.filter(|_| is_glyph(text)))?;
    READ.with_borrow_mut(|all| {
        if let Some(m) = all.get(key) {
            return *m;
        }
        let read = match own {
            Some(svg) => Moves::read(svg).ok().flatten(),
            None => Moves::glyph(key).ok(),
        };
        let m = read.map(|m| &*Box::leak(Box::new(m)));
        all.insert(key.to_owned(), m);
        m
    })
}

/// An icon that was set off, until it is at rest again.
struct Play {
    path: Path,
    /// What is at `path`.
    text: String,
    moves: &'static Moves,
    /// It is the pointer's: a pose is held while it stays. If not, it goes
    /// there and back by itself, wherever the pointer is.
    held: bool,
    /// The pointer is over its control, or not, since `turned`; and where it
    /// was then.
    over: bool,
    turned: Instant,
    from: Vec<f32>,
    /// When what plays once started.
    played: Instant,
    at: Vec<f32>,
    still: bool,
}

impl Play {
    fn new((path, text, moves): Icon, held: bool, now: Instant) -> Self {
        let from = moves.rest();
        Self { path, text, moves, held, over: true, turned: now, at: from.clone(), from, played: now, still: false }
    }

    fn step(&mut self, now: Instant) {
        // In the milliseconds they are written in, whatever the speed is.
        let ms = |t: Instant| now.saturating_duration_since(t).as_secs_f32() * 1e5 / transition::scaled_ms(100).max(1) as f32;
        let (turned, played) = (ms(self.turned), ms(self.played));
        let back = if self.over { 0.0 } else { 1.0 - transition::ease_out(turned / BACK as f32) };
        for ((t, from), at) in self.moves.tracks.iter().zip(&self.from).zip(&mut self.at) {
            *at = match (t.held, self.over) {
                (true, true) => from + (1.0 - from) * t.along(turned),
                (true, false) => from * back,
                (false, _) => t.along(played),
            };
        }
        let pose = if !self.over {
            BACK
        } else if self.held {
            self.moves.lasts(true)
        } else if turned >= self.moves.lasts(true) as f32 {
            // Nobody holds it there.
            self.turn(false, now);
            return;
        } else {
            u32::MAX
        };
        self.still = played >= self.moves.lasts(false) as f32 && turned >= pose as f32;
    }

    fn ended(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.played).as_millis() >= u128::from(transition::scaled_ms(self.moves.lasts(false)))
    }

    fn turn(&mut self, over: bool, now: Instant) {
        if self.over == over {
            return;
        }
        if over && self.ended(now) {
            self.played = now;
        }
        self.from.clone_from(&self.at);
        (self.over, self.turned, self.still) = (over, now, false);
    }

    /// Something else sets it off: from its start, if it is not on its way.
    fn again(&mut self, now: Instant) {
        if self.ended(now) {
            (self.played, self.still) = (now, false);
            if !self.held {
                self.turn(true, now);
            }
        }
    }
}

/// A click that did something, until what it did is there.
struct Used {
    path: Path,
    key: Option<Key>,
    /// The names of what it is in. One without a name is itself while it is
    /// in the same things.
    around: Vec<Option<Key>>,
    at: Instant,
    /// The icons it set off, from `path`. None: its view is not made yet.
    icons: Option<Vec<(Path, String)>>,
    /// Another one took the place of one of them already.
    turned: bool,
}

/// The icons of a window that move, or are held.
#[derive(Default)]
pub struct Playing {
    all: Vec<Play>,
    /// Their clocks stand: until when at most, and up to when they did.
    waits: Option<(Instant, Instant)>,
    /// And the pieces of glass under the pointer, that go by the same frames.
    pub drops: super::glass::piece::Touches,
    /// And the lenses of its rows and its sliders.
    pub lenses: super::glass::lens::Lenses,
    used: Option<Used>,
    /// What each one that `tells` told in the view before. None: there was none.
    told: Option<HashMap<Key, i64>>,
}

/// Where an icon is, which one, and what it does.
type Icon = (Path, String, &'static Moves);

/// How long a window takes to be out, or nearly.
const OUT: u32 = 240;

/// An icon that changes this long after the click on it is what it did.
const DID: Duration = Duration::from_millis(1200);

fn moves_now() -> bool {
    transition::motion() == Motion::Full && when() != When::Never
}

/// For the tests: what was set off, and by what.
fn note(icons: &[Icon], by: &'static str) {
    #[cfg(test)]
    if !icons.is_empty() {
        PLAYED.with_borrow_mut(|all| all.push((by, icons.iter().map(|i| i.1.clone()).collect())));
    }
    #[cfg(not(test))]
    let _ = (icons, by);
}
#[cfg(test)]
thread_local!(static PLAYED: RefCell<Vec<(&'static str, Vec<String>)>> = const { RefCell::new(Vec::new()) });
#[cfg(test)]
pub fn played() -> Vec<(&'static str, Vec<String>)> {
    PLAYED.take()
}

/// The pointer finds something to do here, and the icon in it says so.
fn control<M>(el: &Element<M>) -> bool {
    el.hover.is_some() || el.on_click.is_some() || el.on_drag.is_some() || el.on_pointer.is_some()
}
/// Something in it is one.
fn holds<M>(el: &Element<M>) -> bool {
    (0..child_count(el)).filter_map(|i| child_at(el, i)).any(|c| c.visible && (control(c) || holds(c)))
}
/// A panel that takes the clicks so that they do not go through it is no
/// control: it has others inside.
fn acts<M>(el: &Element<M>) -> bool {
    control(el) && (el.hover.is_some() || !holds(el))
}

/// The icons of the controls the pointer is over: each one is of the closest
/// control around it. `all` of them, or the ones that hint.
fn found<M>(tree: &Element<M>, hover: &[u32], all: bool) -> Vec<Icon> {
    struct In<'a> {
        hover: &'a [u32],
        all: bool,
        path: Path,
        out: Vec<Icon>,
    }
    fn rec<M>(el: &Element<M>, on: bool, hints: bool, moves: Option<&'static str>, s: &mut In) {
        let over = s.hover.starts_with(&s.path);
        if !el.visible || !on && !over {
            return;
        }
        let (on, hints, moves) = if acts(el) { (over, false, None) } else { (on, hints, moves) };
        let (hints, moves) = (hints || el.hints, el.moves.or(moves));
        if let (Kind::Text { text, .. }, true) = (&el.kind, on && (s.all || hints)) {
            if let Some(m) = moves_of(text, moves) {
                s.out.push((s.path.clone(), text.clone(), m));
            }
        }
        for i in 0..child_count(el) {
            if let Some(c) = child_at(el, i) {
                s.path.push(i as u32);
                rec(c, on, hints, moves, s);
                s.path.pop();
            }
        }
    }
    let mut s = In { hover, all, path: Vec::new(), out: Vec::new() };
    rec(tree, false, false, None, &mut s);
    s.out
}

/// The icons in the element at `path`. Of a control (`own`), without the ones
/// of the controls in it.
fn icons_in<M>(tree: &Element<M>, path: &[u32], own: bool) -> Vec<Icon> {
    fn rec<M>(el: &Element<M>, own: bool, told: bool, moves: Option<&'static str>, path: &mut Path, out: &mut Vec<Icon>) {
        if !el.visible {
            return;
        }
        let (moves, told) = (el.moves.or(moves), told || el.tells.is_some());
        if let Kind::Text { text, .. } = &el.kind {
            // What says how something is does something when it is pressed too.
            let how = moves.or_else(|| usual(text, !own).or(told.then_some(POP)));
            if let Some(m) = moves_of(text, how) {
                out.push((path.clone(), text.clone(), m));
            }
        }
        for i in 0..child_count(el) {
            if let Some(c) = child_at(el, i).filter(|c| !own || !acts(c)) {
                path.push(i as u32);
                rec(c, own, told, moves, path, out);
                path.pop();
            }
        }
    }
    let mut out = Vec::new();
    if let Some(el) = element_at(tree, path).filter(|el| !own || acts(el)) {
        rec(el, own, false, None, &mut path.to_vec(), &mut out);
    }
    out
}

/// Each element that is seen, with where it is, until `f` says so.
fn each<M>(el: &Element<M>, path: &mut Path, f: &mut impl FnMut(&Element<M>, &[u32]) -> bool) -> bool {
    if !el.visible {
        return false;
    }
    f(el, path)
        || (0..child_count(el)).any(|i| {
            path.push(i as u32);
            let end = child_at(el, i).is_some_and(|c| each(c, path, f));
            path.pop();
            end
        })
}
fn named<M>(tree: &Element<M>, key: &Key) -> Option<Path> {
    let mut at = None;
    each(tree, &mut Vec::new(), &mut |el, path| {
        let it = el.key.as_ref() == Some(key);
        if it {
            at = Some(path.to_vec());
        }
        it
    });
    at
}

/// The names of what the element at `path` is in.
fn around<M>(tree: &Element<M>, path: &[u32]) -> Vec<Option<Key>> {
    (0..path.len()).map(|n| element_at(tree, &path[..n]).and_then(|el| el.key.clone())).collect()
}

impl Playing {
    /// The pointer is over something else, or the view is another one. An
    /// icon that takes the place of another one under the pointer plays too.
    pub fn look<M>(&mut self, tree: &Element<M>, hover: Option<&[u32]>) {
        self.drops.look(tree, hover);
        self.lenses.look(tree);
        if self.all.is_empty() && hover.is_none() {
            return;
        }
        if !moves_now() {
            self.all.clear();
            return;
        }
        let now = transition::now();
        let waits = self.stand(now);
        let found = hover.map(|h| found(tree, h, when() == When::Hover)).unwrap_or_default();
        self.all.retain(|p| matches!(element_at(tree, &p.path).map(|e| &e.kind), Some(Kind::Text { text, .. }) if *text == p.text));
        for p in &mut self.all {
            let over = found.iter().any(|f| f.0 == p.path);
            if over || p.held {
                // One that plays by itself is the pointer's from here on.
                p.held = true;
                p.turn(over, now);
            }
        }
        let new: Vec<_> = found.into_iter().filter(|f| !self.all.iter().any(|p| p.path == f.0)).collect();
        note(&new, "pointer");
        self.all.extend(new.into_iter().map(|icon| Play::new(icon, true, now)));
        for p in self.all.iter_mut().filter(|_| !waits) {
            p.step(now);
        }
    }

    /// The view was made again: what the click did, and what is news in it.
    pub fn viewed<M>(&mut self, tree: &Element<M>, hover: Option<&[u32]>) {
        self.follow(tree);
        self.look(tree, hover);
        let now = transition::now();
        if let Some((key, at)) = PRESSED.with_borrow(Clone::clone) {
            let here = named(tree, &key);
            if here.is_some() || now.saturating_duration_since(at) > DID {
                PRESSED.set(None);
            }
            if let Some(path) = here {
                self.used(tree, &path);
            }
        }
        self.did(tree, now);
        // What opens a window to say something says it once the window is out: the bell of a
        // notice had rung by half before it could be seen.
        let from = if self.told.is_none() { now + Duration::from_millis(u64::from(transition::scaled_ms(OUT))) } else { now };
        let news = self.news(tree);
        note(&news, "change");
        self.begin(news, from);
    }

    /// The button or a key did something on the control at `path`: its icons
    /// say so in the view that comes of it (`viewed`).
    pub fn used<M>(&mut self, tree: &Element<M>, path: &[u32]) {
        if let Some(el) = element_at(tree, path).filter(|el| moves_now() && acts(el)) {
            self.used = Some(Used { path: path.to_vec(), key: el.key.clone(), around: around(tree, path), at: transition::now(), icons: None, turned: false });
        }
    }

    /// The control that was pressed may be somewhere else now, or gone.
    fn follow<M>(&mut self, tree: &Element<M>) {
        let Some(u) = &mut self.used else { return };
        if element_at(tree, &u.path).is_some_and(|el| el.key == u.key) && (u.key.is_some() || around(tree, &u.path) == u.around) {
            return;
        }
        let Some(path) = u.key.as_ref().and_then(|k| named(tree, k)) else {
            self.used = None;
            return;
        };
        for p in self.all.iter_mut().filter(|p| !p.held && p.path.starts_with(&u.path)) {
            p.path = [&path, &p.path[u.path.len()..]].concat();
        }
        u.path = path;
    }

    /// Sets off the icons of the control that was pressed; and the one that
    /// takes the place of one of them, which is what the click did.
    fn did<M>(&mut self, tree: &Element<M>, now: Instant) {
        let Some(u) = &mut self.used else { return };
        if now.saturating_duration_since(u.at) > DID {
            self.used = None;
            return;
        }
        let mut icons = icons_in(tree, &u.path, true);
        let there: Vec<_> = icons.iter().map(|i| (i.0[u.path.len()..].to_vec(), i.1.clone())).collect();
        match &u.icons {
            None => {
                note(&icons, "click");
                u.icons = Some(there);
            }
            Some(was) if !u.turned && *was != there => {
                let other = |i: &Icon| was.iter().any(|w| i.0[u.path.len()..] == w.0 && i.1 != w.1);
                icons.retain(other);
                u.turned = !icons.is_empty();
            }
            _ => return,
        }
        self.begin(icons, now);
    }

    /// The icons of what is something else than in the view before. It is
    /// looked at also while nothing moves: later it is not news.
    fn news<M>(&mut self, tree: &Element<M>) -> Vec<Icon> {
        let mut told = HashMap::new();
        let mut news = Vec::new();
        each(tree, &mut Vec::new(), &mut |el, path| {
            if let Some(t) = &el.tells {
                let was = self.told.as_ref().map(|all| all.get(&t.key));
                let new = match (was, t.news) {
                    (Some(Some(was)), News::More) => t.is > *was,
                    (Some(Some(was)), _) => t.is != *was,
                    // It was not there at all, or the window was not.
                    (Some(None), News::More) | (_, News::There) => t.is > 0,
                    _ => false,
                };
                told.insert(t.key.clone(), t.is);
                // The click on it said it already.
                if new && !self.used.as_ref().is_some_and(|u| path.starts_with(&u.path)) {
                    news.extend(icons_in(tree, path, false));
                }
            }
            false
        });
        self.told = Some(told);
        if moves_now() { news } else { Vec::new() }
    }

    fn begin(&mut self, icons: Vec<Icon>, now: Instant) {
        for icon in icons {
            match self.all.iter_mut().find(|p| p.path == icon.0) {
                Some(p) => p.again(now),
                None => self.all.push(Play::new(icon, false, now)),
            }
        }
    }

    /// The window is on its way to another view: they go on where they are
    /// once it is there. Each step of an icon (the one of the category that
    /// was clicked) would paint the page that moves again.
    pub fn wait(&mut self) {
        /// Said again in each frame of the transition: this long after the
        /// last one it is over.
        const OVER: Duration = Duration::from_millis(100);
        let now = transition::now();
        self.stand(now);
        self.waits = Some((now + OVER, now));
    }

    /// Sets the clocks back by the time they waited. True: they still do.
    fn stand(&mut self, now: Instant) -> bool {
        let Some((until, since)) = self.waits else { return false };
        let by = now.min(until).saturating_duration_since(since);
        for p in self.all.iter_mut().filter(|p| !p.still) {
            (p.turned, p.played) = (p.turned + by, p.played + by);
        }
        self.waits = (now < until).then_some((until, now));
        now < until
    }

    /// Where they are in this frame. True: some moved, paint it.
    pub fn step(&mut self) -> bool {
        let gave = self.drops.step() | self.lenses.step();
        let moved = self.play();
        if moved {
            let now = transition::now();
            if self.stand(now) {
                return true;
            }
            for p in &mut self.all {
                p.step(now);
            }
            // Back at rest: the picture they always are.
            self.all.retain(|p| p.over || !p.still);
        }
        moved || gave
    }

    /// Another frame is needed.
    pub fn moving(&self) -> bool {
        self.play() || self.drops.moving() || self.lenses.moving()
    }
    fn play(&self) -> bool {
        self.all.iter().any(|p| !p.still)
    }
    /// Where the icons that move are.
    pub fn moving_ones(&self) -> Vec<Path> {
        self.all.iter().filter(|p| !p.still).map(|p| p.path.clone()).collect()
    }

    /// How the icon `text` at `path` is painted now. None: at rest, as always
    /// (or it is the view before, of which a transition takes a picture).
    pub fn at(&self, path: &[u32], text: &str) -> Option<(&'static Moves, &[f32])> {
        let p = self.all.iter().find(|p| p.path == path && p.text == text)?;
        (!p.moves.is_rest(&p.at)).then_some((p.moves, &p.at))
    }
}

// ---------------------------------------------------------------- for the tests and the sheets

/// Each control of a view with an icon that moves in it: its name, where it
/// is, and which ones.
#[cfg(test)]
pub fn controls<M>(tree: &Element<M>) -> Vec<(String, Path, Vec<String>)> {
    let file = |i: &Icon| icons::ALL.iter().find(|a| a.0 == i.1).map_or_else(|| format!("U+{:X}", i.1.chars().next().unwrap() as u32), |a| a.1.to_owned());
    let mut out = Vec::new();
    each(tree, &mut Vec::new(), &mut |el, path| {
        let icons = icons_in(tree, path, true);
        if !icons.is_empty() {
            let name = el.key.as_ref().map(|k| k.to_string()).or(el.tooltip.clone()).unwrap_or_default();
            out.push((name, path.to_vec(), icons.iter().map(file).collect()));
        }
        false
    });
    out
}

/// A drawing and how it moves, for `views::notch::icon_shots`.
#[cfg(test)]
pub struct Film {
    svg: String,
    moves: Option<Moves>,
}

#[cfg(test)]
impl Film {
    pub fn new(svg: &str) -> Result<Self, String> {
        Ok(Self { svg: svg.to_owned(), moves: Moves::read(svg)? })
    }
    /// How long the pointer coming in takes, and leaving.
    pub fn lasts(&self) -> (u32, u32) {
        let Some(m) = &self.moves else { return (0, 0) };
        (m.lasts(true).max(m.lasts(false)), if m.lasts(true) > 0 { BACK } else { 0 })
    }
    /// How much of each pixel it covers, `on` ms after the pointer came in,
    /// or `off` after it left.
    pub fn frame(&self, on: f32, off: Option<f32>, size: f32, (w, h): (u32, u32)) -> Vec<u8> {
        let room = (w as f32, h as f32);
        let at = |m: &Moves| match off {
            None => m.on(on),
            Some(ms) => m.off(&m.on(on), ms),
        };
        let moved = self.moves.as_ref().map(|m| (m, at(m))).filter(|(m, at)| !m.is_rest(at));
        let img = moved.map_or_else(|| icons::still(&self.svg, size, room), |(m, at)| m.raster(&at, size, room));
        img.expect("it draws").data
    }
    /// What is wrong with it, for who drew it.
    pub fn wrong(&self) -> Vec<String> {
        let Some(m) = &self.moves else { return Vec::new() };
        let mut out = Vec::new();
        for (held, most, name) in [(true, POSE_MOST, "pose"), (false, PLAY_MOST, "play")] {
            if m.lasts(held) > most {
                out.push(format!("a {name} of {} ms: {most} at most", m.lasts(held)));
            }
        }
        let (on, off) = self.lasts();
        for (t, at) in m.tracks.iter().zip(m.on(on as f32)) {
            if at != if t.held { 1.0 } else { t.rest() } {
                out.push(format!("a {:?} does not end where it says", t.verb));
            }
        }
        if !m.is_rest(&m.off(&m.on(on as f32), off as f32)) {
            out.push("it does not go back to rest".into());
        }
        let mut most = 0.0f32;
        for size in [16.0, 64.0 / 3.0, 24.0, 32.0] {
            let n = f32::ceil(size) as u32;
            let still = icons::still(&self.svg, size, (n as f32, n as f32)).expect("it draws").data;
            let rest = m.raster(&m.rest(), size, (n as f32, n as f32)).expect("it draws").data;
            // A pixel is covered in sixteenths, and in a mask one may fall at
            // the other side.
            let far = still.iter().zip(&rest).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            if far > 32 {
                out.push(format!("at rest it is not the still icon at {size} px (by {far} of 255)"));
            }
            // With a border, to see what goes out (more than a rounding).
            let wide = n as usize + 8;
            let border = |i: &usize| *i < 4 || *i >= wide - 4;
            let times = (0..=on / 10).map(|i| (i as f32 * 10.0, None)).chain((0..=off / 10).map(|i| (on as f32, Some(i as f32 * 10.0))));
            let cut = times.clone().find(|(on, off)| {
                let img = self.frame(*on, *off, size, (n + 8, n + 8));
                img.iter().enumerate().any(|(i, a)| *a > 16 && (border(&(i % wide)) || border(&(i / wide))))
            });
            if let Some((on, off)) = cut {
                out.push(format!("at {size} px it goes out of its box, {} ms after the pointer {}", off.unwrap_or(on), if off.is_some() { "left" } else { "came" }));
            }
            for (on, off) in times {
                let img = self.frame(on, off, size, (n, n));
                let change = img.iter().zip(&still).map(|(a, b)| f32::from(a.abs_diff(*b))).sum::<f32>() / 255.0;
                most = most.max(change / (size * size));
            }
        }
        // Of its pixels, at the time it is furthest from its rest.
        if most < 0.02 {
            out.push(format!("nobody sees it move ({:.1} % of it changes)", most * 100.0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ui::element::{column, row, text, Style};
    use crate::ui::{Font, FontWeight};

    const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">"#;

    fn read(body: &str) -> Result<Moves, String> {
        Moves::read(&format!("{HEAD}{body}</svg>")).map(|m| m.expect("it moves"))
    }
    fn one(how: &str) -> Track {
        track(how, how.starts_with("pose "), false, None).unwrap()
    }

    /// Each one of the list: it is read, it ends where it says, it is seen,
    /// it stays in its box, and at rest it is the still icon.
    #[test]
    fn every_movement_is_right() {
        let mut wrong = Vec::new();
        let mut moving = 0;
        for (_, file, svg) in icons::ALL {
            match Film::new(svg) {
                Ok(film) => {
                    moving += usize::from(film.moves.is_some());
                    wrong.extend(film.wrong().into_iter().map(|w| format!("{file}: {w}")));
                }
                Err(e) => wrong.push(format!("{file}: {e}")),
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        assert!(moving >= 29);
        for how in [NUDGE_LEFT, NUDGE_RIGHT, NUDGE_UP, NUDGE_DOWN, QUARTER_TURN, POP] {
            let m = Moves::glyph(how).unwrap();
            assert!(m.whole() && m.is_rest(&m.on(m.lasts(false) as f32)) && m.lasts(false) <= PLAY_MOST, "{how}");
        }
    }

    #[test]
    fn it_is_read_as_the_guide_says() {
        let t = one("move 0 -2.25");
        assert_eq!((t.after, t.ms, t.pace, t.legs()), (0, PLAY, Pace::Out, 2));
        assert_eq!((t.num(0.0), t.num(1.0), t.num(2.0)), ([0.0, 0.0], [0.0, -2.25], [0.0, 0.0]));
        let t = one("turn 12 > -12 > 6 at 12 3 after 40 in 380 even");
        assert_eq!((t.legs(), t.around, t.after, t.ends(), t.pace), (4, (12.0, 3.0), 40, 420, Pace::Even));
        assert_eq!((t.num(2.0)[0], t.num(3.5)[0]), (-12.0, 3.0));
        // From there at once, and it waits there.
        let t = one("from draw 0 after 100");
        assert_eq!((t.num(t.along(0.0)), t.num(t.along(100.0)), t.num(t.along(420.0))), ([0.0, 0.0], [0.0, 0.0], [0.0, 1.0]));
        // A pose goes to one place and has its own time.
        let t = track("scale 1.2 1 at 12 21 spring", true, false, None).unwrap();
        assert_eq!((t.rest(), t.num(t.along(500.0)), t.ms), (0.0, [1.2, 1.0], POSE));
        for no in ["", "go 1", "move 1", "move 1 x", "turn 1 2", "turn 3 in 0", "turn 3 in 100 4", "fade", "become 1 2 3", "move 1 1 in"] {
            assert!(track(no, false, false, None).is_err(), "{no}");
        }
        assert!(track("from turn 3", true, false, None).is_err() && track("turn 3 > 4", true, false, None).is_err());
        // On the parts of a drawing.
        for (no, why) in [
            (r#"<path d="M3 3h9" data-hover="turn 3"/>"#, "neither"),
            (r#"<path d="M3 3h9" data-play="fade 0; fade 0.5"/>"#, "twice"),
            (r#"<path d="M3 3h9" data-play="become M3 3v9h3"/>"#, "same commands"),
            (r#"<circle cx="9" cy="9" r="3" data-play="become M3 3v9h3"/>"#, "not the shape"),
            (r#"<g data-play="become 1 2 3"><path d="M3 3h9"/></g>"#, "only a shape"),
            (r#"<mask id="m"><path d="M0 0h9"/></mask><path mask="url(#m)" d="M3 3h9" data-play="turn 9"/>"#, "in a <g>"),
            (r#"<mask id="m" data-play="turn 9"><path d="M0 0h9"/></mask>"#, "does not move"),
        ] {
            let e = read(no).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(Moves::read(HEAD).unwrap().is_none(), "nothing to read");
        assert!(Moves::glyph("fade 0").is_err());
    }

    /// Two that become something else, the one of the mask read after the
    /// one that is drawn, each get their own.
    #[test]
    fn a_shape_becomes_another() {
        let m = read(concat!(
            r##"<mask id="m"><rect x="0" y="0" width="24" height="24" fill="#fff" stroke="none"/><rect x="4" y="4" width="4" height="4" rx="1" fill="#000" stroke="none" data-play="become 4 4 9 9 1"/></mask>"##,
            r##"<circle cx="12" cy="12" r="3" data-pose="become 12 12 6"/><g mask="url(#m)"><path d="M3 3h18v18"/></g>"##,
        ))
        .unwrap();
        let wide = |i: usize, at: f32| m.tracks[i].shape(at).unwrap().bounds().width().round();
        assert_eq!((wide(0, 0.0), wide(0, 1.0), wide(0, 2.0)), (4.0, 9.0, 4.0));
        assert_eq!((wide(1, 0.0), wide(1, 1.0)), (6.0, 12.0));
    }

    #[test]
    fn a_piece_of_a_stroke() {
        let mut p = PathBuilder::new();
        p.move_to(0.0, 0.0);
        p.line_to(10.0, 0.0);
        p.move_to(0.0, 5.0);
        p.line_to(10.0, 5.0);
        let p = p.finish().unwrap();
        let of = |a, b| piece(&p, a, b).map(|p| p.points().iter().map(|p| (p.x, p.y)).collect::<Vec<_>>());
        assert_eq!(of(0.0, 0.25), Some(vec![(0.0, 0.0), (5.0, 0.0)]));
        assert_eq!(of(0.25, 0.75), Some(vec![(5.0, 0.0), (10.0, 0.0), (0.0, 5.0), (5.0, 5.0)]));
        assert_eq!(of(0.5, 0.5), None);
    }

    // ------------------------------------------------------------ hover

    type E = Element<u8>;
    const CODE: &str = icons::RECORD;

    fn glyph(code: &str) -> E {
        text(code).with(|s| (s.font, s.font_size) = (Some(Font::Phosphor), Some(16.0)))
    }
    fn button(code: &str) -> E {
        row(vec![glyph(code)]).on_click(1).hover(Style::new())
    }
    fn at(ms: u64) {
        thread_local!(static T0: Instant = Instant::now());
        transition::set_now(Some(T0.with(|t| *t) + Duration::from_millis(ms)));
    }

    #[test]
    fn the_control_moves_its_icon_and_only_its_own() {
        at(0);
        // A panel that takes the clicks, with a sign of its own and two
        // buttons; the first one has a label.
        let labeled = row(vec![glyph(CODE), text("Record")]).on_click(1).hover(Style::new());
        let tree = column(vec![glyph(icons::MIC), labeled, button(icons::PAUSE)]).on_click(0);
        let moved = |hover: &[u32]| found(&tree, hover, true).into_iter().map(|f| f.1).collect::<Vec<_>>();
        assert_eq!(moved(&[1, 1]), [CODE], "over the label");
        assert_eq!(moved(&[1]), [CODE], "over its padding");
        assert_eq!(moved(&[2, 0]), [icons::PAUSE]);
        assert!(moved(&[]).is_empty() && moved(&[0]).is_empty(), "the panel is no control");
        // A row that lights up moves its icon, not the one of the switch in
        // it; over the switch, both.
        let tree = row(vec![glyph(icons::MIC), button(icons::PAUSE)]).on_click(0).hover(Style::new());
        let moved = |hover: &[u32]| found(&tree, hover, true).into_iter().map(|f| f.1).collect::<Vec<_>>();
        assert_eq!(moved(&[0]), [icons::MIC]);
        assert_eq!(moved(&[1, 0]), [icons::MIC, icons::PAUSE]);
        transition::set_now(None);
    }

    #[test]
    fn it_plays_once_and_nothing_is_left_of_it() {
        at(0);
        set_when(When::Hover);
        let tree = column(vec![button(CODE), button("\u{e4f6}")]);
        let mut p = Playing::default();
        p.look(&tree, None);
        assert!(!p.moving() && !p.step() && p.all.is_empty());
        p.look(&tree, Some(&[0, 0]));
        assert!(p.moving() && p.at(&[0, 0], CODE).is_none(), "it starts at rest");
        at(100);
        assert!(p.step() && p.at(&[0, 0], CODE).is_some() && p.at(&[0], CODE).is_none());
        // The view is made again meanwhile, and the pointer stays.
        p.look(&tree, Some(&[0, 0]));
        at(600);
        assert!(p.step() && !p.moving(), "a last frame");
        assert!(p.at(&[0, 0], CODE).is_none() && !p.step());
        p.look(&tree, Some(&[0]));
        assert!(!p.moving(), "it does not start again while the pointer stays");
        p.look(&tree, None);
        at(900);
        p.step();
        assert!(p.all.is_empty());
        // One of the font that says nothing.
        p.look(&tree, Some(&[1, 0]));
        assert!(p.all.is_empty());
        transition::set_now(None);
        set_when(When::Used);
    }

    /// A click on what the pointer is over turns the page: the icon goes on
    /// from where it was once the page is there.
    #[test]
    fn it_waits_while_the_window_changes() {
        at(0);
        set_when(When::Hover);
        let tree = column(vec![button(CODE)]);
        let mut p = Playing::default();
        p.look(&tree, Some(&[0, 0]));
        at(100);
        p.step();
        let shown = |p: &Playing| p.at(&[0, 0], CODE).map(|(_, at)| at.to_vec());
        let was = shown(&p);
        assert!(was.is_some());
        for ms in (100..=340).step_by(8) {
            at(ms);
            p.step();
            p.wait();
            assert!(shown(&p) == was && p.moving(), "at {ms}");
        }
        // Another view meanwhile, too.
        p.look(&tree, Some(&[0, 0]));
        assert_eq!(shown(&p), was);
        // Nobody says it any more: on from there, and to its end.
        at(500);
        p.step();
        assert!(shown(&p) != was && p.moving());
        at(1100);
        assert!(p.step() && !p.moving() && shown(&p).is_none());
        transition::set_now(None);
        set_when(When::Used);
    }

    #[test]
    fn a_glyph_of_the_font_moves_whole_where_the_view_says() {
        at(0);
        set_when(When::Hover);
        let tree = row(vec![glyph("\u{e4f6}").moves(NUDGE_RIGHT)]).on_click(1);
        let mut p = Playing::default();
        p.look(&tree, Some(&[]));
        at(160);
        p.step();
        assert!(p.at(&[0], "x").is_none(), "another view");
        let (m, x) = p.at(&[0], "\u{e4f6}").unwrap();
        assert!(m.whole());
        assert_eq!(m.transform(m.all(), x).tx.round(), 2.0);
        // Said on the button, it is for the glyph and not for the words.
        let tree = row(vec![glyph("\u{e4f6}"), text("Close"), glyph(CODE)]).on_click(1).moves(QUARTER_TURN);
        let found: Vec<_> = found(&tree, &[], true).into_iter().map(|f| (f.0, f.2.whole())).collect();
        assert_eq!(found, [(vec![0], true), (vec![2], false)]);
        transition::set_now(None);
        set_when(When::Used);
    }

    /// Out half way and in again: it goes on from where it was.
    #[test]
    fn a_pose_turns_back_where_it_is() {
        at(0);
        let m: &'static Moves = Box::leak(Box::new(read(r#"<path d="M3 3h9" data-pose="move 0 -2.25"/>"#).unwrap()));
        let now = transition::now();
        let mut p = Play { path: vec![], text: String::new(), moves: m, held: true, over: true, turned: now, from: vec![0.0], played: now, at: vec![0.0], still: false };
        let step = |p: &mut Play, ms: u64| {
            at(ms);
            p.step(transition::now());
            p.at[0]
        };
        let half = step(&mut p, 60);
        assert!(half > 0.1 && half < 0.9);
        p.turn(false, transition::now());
        assert!((step(&mut p, 60) - half).abs() < 1e-6);
        let less = step(&mut p, 100);
        assert!(less < half && less > 0.0);
        p.turn(true, transition::now());
        assert!((step(&mut p, 100) - less).abs() < 1e-6);
        assert_eq!(step(&mut p, 400), 1.0);
        assert!(p.still);
        p.turn(false, transition::now());
        assert_eq!(step(&mut p, 400 + u64::from(BACK)), 0.0);
        assert!(p.still);
        transition::set_now(None);
    }

    #[test]
    fn another_icon_under_the_pointer_plays_too() {
        at(0);
        set_when(When::Hover);
        let mut p = Playing::default();
        p.look(&button(icons::MIC), Some(&[0]));
        at(1000);
        p.step();
        p.look(&button(icons::MIC_OFF), Some(&[0]));
        assert!(p.moving() && p.all.len() == 1 && p.all[0].text == icons::MIC_OFF);
        // And what is not an icon any more is let go of.
        p.look(&button("x"), Some(&[0]));
        assert!(p.all.is_empty());
        transition::set_now(None);
        set_when(When::Used);
    }

    #[test]
    fn the_settings_of_the_animations() {
        at(0);
        set_when(When::Hover);
        let tree = button(CODE);
        for m in [Motion::Off, Motion::Reduced] {
            transition::set_motion(m);
            let mut p = Playing::default();
            p.look(&tree, Some(&[0]));
            assert!(p.all.is_empty(), "{m:?}");
        }
        transition::set_motion(Motion::Full);
        transition::set_duration_factor(2.0);
        let mut p = Playing::default();
        p.look(&tree, Some(&[0]));
        let long = u64::from(p.all[0].moves.lasts(false));
        at(long + 50);
        p.step();
        assert!(p.moving(), "twice as long");
        at(2 * long);
        p.step();
        assert!(!p.moving());
        // Turned off half way: at rest at once.
        transition::set_duration_factor(1.0);
        p.look(&tree, None);
        p.look(&tree, Some(&[0]));
        transition::set_motion(Motion::Off);
        p.look(&tree, Some(&[0]));
        assert!(p.all.is_empty());
        transition::set_motion(Motion::Full);
        transition::set_now(None);
        set_when(When::Used);
    }

    /// Before, after and while held at rest, what is painted is the picture
    /// that was always painted.
    #[test]
    fn at_rest_it_is_the_same_picture() {
        use crate::ui::layout::{Ctx, Layouter};
        use crate::ui::paint::Painter;
        use crate::ui::state::ViewState;
        let tree = row(vec![glyph(CODE)]).on_click(1).with(|s| (s.width, s.height, s.color) = (Some(40.0), Some(40.0), Some(crate::ui::Color::rgb(255, 0, 0))));
        let mut cx = Ctx::default();
        let mut vs = ViewState::default();
        let mut shot = |vs: &ViewState| {
            let node = Layouter::new(&mut cx, vs).layout(&tree, 40.0, 40.0);
            let mut pm = Pixmap::new(40, 40).unwrap();
            Painter::new(&mut cx, vs).paint_root(&tree, &node, &mut pm);
            (pm, crate::ui::frame_hash(&tree, vs, 40, 40))
        };
        at(0);
        set_when(When::Hover);
        let still = shot(&vs);
        vs.hover = Some(vec![0]);
        vs.look_at_icons(&tree);
        assert!(shot(&vs) == still);
        at(120);
        vs.icons.step();
        let moved = shot(&vs);
        assert!(moved.0 != still.0 && moved.1 != still.1);
        at(500);
        vs.icons.step();
        assert!(!vs.icons.moving() && shot(&vs) == still, "the pointer is still over it");
        transition::set_now(None);
        set_when(When::Used);
    }

    // ------------------------------------------------------------ click, change

    /// A window with its view: what the backends do with it.
    struct Window {
        vs: crate::ui::state::ViewState,
        tree: E,
    }
    impl Window {
        fn new(tree: E) -> Self {
            let mut w = Self { vs: Default::default(), tree: column(vec![]) };
            w.view(tree);
            w
        }
        fn view(&mut self, tree: E) {
            self.tree = tree;
            self.vs.view_icons(&self.tree);
        }
        fn over(&mut self, path: Option<&[u32]>) {
            self.vs.hover = path.map(<[u32]>::to_vec);
            self.vs.look_at_icons(&self.tree);
        }
        fn click(&mut self, path: &[u32]) {
            self.vs.icons.used(&self.tree, path);
        }
        fn shown(&self, path: &[u32]) -> bool {
            let Kind::Text { text, .. } = &element_at(&self.tree, path).unwrap().kind else { panic!() };
            self.vs.icons.at(path, text).is_some()
        }
        /// Frame after frame up to `ms`: how many there were.
        fn run(&mut self, from: u64, ms: u64) -> usize {
            (from..=ms).step_by(8).filter(|t| {
                at(*t);
                self.vs.icons.step()
            }).count()
        }
    }
    fn end() {
        transition::set_now(None);
        set_when(When::Used);
    }

    #[test]
    fn the_pointer_going_by_moves_nothing() {
        at(0);
        played();
        let tree = || column((0..4).map(|_| button(CODE)).collect());
        let mut w = Window::new(tree());
        for i in 0..4 {
            at(u64::from(i) * 100);
            w.over(Some(&[i, 0]));
            assert!(!w.vs.icons.moving() && !w.vs.icons.step());
        }
        w.view(tree());
        w.over(None);
        assert!(played().is_empty() && w.vs.icons.all.is_empty());
        // The one that hints does, each time, and only it.
        let tree = || column(vec![button(CODE).hints(), button(CODE)]);
        w.view(tree());
        for (ms, over) in [(1000, Some([0, 0])), (2000, Some([1, 0])), (3000, Some([0, 0]))] {
            at(ms);
            w.over(over.as_ref().map(|p| &p[..]));
            w.run(ms, ms + 900);
        }
        assert_eq!(played(), vec![("pointer", vec![CODE.to_owned()]); 2]);
        end();
    }

    /// Once, to its end, wherever the pointer goes; and it does not start
    /// again with the pointer back over it.
    #[test]
    fn a_click_moves_its_icon_once() {
        at(0);
        played();
        let tree = || column(vec![button(CODE).key("a"), button(CODE).key("b")]);
        let mut w = Window::new(tree());
        w.over(Some(&[0, 0]));
        w.click(&[0]);
        assert!(!w.vs.icons.moving(), "until its view is there");
        w.view(tree());
        w.run(0, 80);
        assert!(w.shown(&[0, 0]) && !w.shown(&[1, 0]));
        w.over(None);
        w.run(88, 160);
        assert!(w.shown(&[0, 0]), "the pointer left");
        w.over(Some(&[0, 0]));
        w.view(tree());
        w.run(168, 900);
        assert!(!w.vs.icons.moving() && w.vs.icons.all.is_empty(), "the pointer is still over it");
        w.over(None);
        w.over(Some(&[0, 0]));
        w.view(tree());
        assert_eq!(w.run(900, 1500), 0, "no frame at rest");
        assert_eq!(played(), [("click", vec![CODE.to_owned()])]);
        // Twice in a row is once more after it ends, not from its middle.
        at(2000);
        w.click(&[0]);
        w.view(tree());
        at(2100);
        w.vs.icons.step();
        let was = w.vs.icons.at(&[0, 0], CODE).unwrap().1.to_vec();
        w.click(&[0]);
        w.view(tree());
        assert_eq!(w.vs.icons.at(&[0, 0], CODE).unwrap().1, was);
        // A panel that only takes the clicks has nothing to say.
        let panel = || column(vec![glyph(CODE), button(CODE)]).on_click(0);
        let mut w = Window::new(panel());
        played();
        w.click(&[]);
        w.view(panel());
        assert!(played().is_empty());
        end();
    }

    /// What the click turned on or off does its own movement, at once or when
    /// the service says so.
    #[test]
    fn the_icon_of_what_was_done_is_the_one_that_moves() {
        at(0);
        played();
        let tree = |on: bool| column(vec![button(if on { icons::MIC } else { icons::MIC_OFF }).key("mic").tells("mic", on)]);
        let mut w = Window::new(tree(true));
        w.click(&[0]);
        w.view(tree(false));
        w.run(0, 900);
        assert_eq!(played(), [("click", vec![icons::MIC_OFF.to_owned()])], "and the change is not another one");
        at(3000);
        w.click(&[0]);
        w.view(tree(false));
        w.run(3000, 3100);
        w.view(tree(true));
        assert!(w.vs.icons.moving() && w.vs.icons.all[0].text == icons::MIC);
        w.view(tree(true));
        w.run(3108, 3900);
        assert!(!w.vs.icons.moving());
        assert_eq!(played().len(), 1);
        end();
    }

    /// The view the click makes has it in another place.
    #[test]
    fn it_goes_where_its_control_goes() {
        at(0);
        played();
        let mut w = Window::new(column(vec![button(CODE).key("a")]));
        w.click(&[0]);
        w.view(column(vec![button(icons::MIC).key("b"), button(CODE).key("a")]));
        w.run(0, 100);
        assert!(w.shown(&[1, 0]) && !w.shown(&[0, 0]));
        w.view(column(vec![button(CODE).key("a")]));
        w.run(108, 140);
        assert!(w.shown(&[0, 0]));
        // Gone, like the row that was deleted: the next one is not it.
        at(1000);
        w.view(column(vec![button(CODE).key("a"), button(CODE).key("b")]));
        w.click(&[0]);
        w.view(column(vec![button(CODE).key("b")]));
        assert!(!w.vs.icons.moving());
        // Without a name, what is in its place on another page is not it.
        let page = |name: &str| column(vec![column(vec![button(CODE)]).key(name)]);
        at(3000);
        played();
        let mut w = Window::new(page("one"));
        w.click(&[0, 0]);
        w.view(page("two"));
        assert!(played().is_empty());
        w.click(&[0, 0]);
        w.view(page("two"));
        assert_eq!(played().len(), 1);
        end();
    }

    #[test]
    fn a_key_does_what_a_click_does() {
        at(0);
        played();
        let tree = || column(vec![button(CODE).key("a"), button(CODE).key("b")]);
        let mut w = Window::new(tree());
        press("b");
        // The other windows are made again too.
        Window::new(column(vec![button(CODE).key("c")])).view(column(vec![button(CODE).key("c")]));
        w.view(tree());
        w.run(0, 100);
        assert!(w.shown(&[1, 0]) && !w.shown(&[0, 0]));
        assert_eq!(played(), [("click", vec![CODE.to_owned()])]);
        w.run(108, 900);
        w.view(tree());
        assert!(!w.vs.icons.moving());
        // In a window that is not there it is not kept for later.
        press("z");
        at(4000);
        w.view(tree());
        w.view(column(vec![button(CODE).key("z")]));
        assert!(!w.vs.icons.moving() && played().is_empty());
        end();
    }

    #[test]
    fn what_it_stands_for_changes() {
        at(0);
        played();
        let bell = |n: i64, quiet: bool| column(vec![row(vec![glyph("\u{e0ce}").tells("bell", quiet)]).on_click(1), row(vec![glyph("\u{e0ce}").counts("news", n)])]);
        let mut w = Window::new(bell(3, false));
        assert!(!w.vs.icons.moving(), "nothing is news the first time");
        w.view(bell(3, false));
        w.view(bell(2, false));
        assert!(played().is_empty(), "fewer is no news");
        w.view(bell(3, false));
        w.run(0, 80);
        assert!(w.shown(&[1, 0]) && !w.shown(&[0, 0]));
        assert_eq!(played().len(), 1);
        w.run(88, 1000);
        w.view(bell(3, true));
        w.run(1000, 1080);
        assert!(w.shown(&[0, 0]) && !w.shown(&[1, 0]));
        assert_eq!(played(), [("change", vec!["\u{e0ce}".to_owned()])]);
        // One that comes with some; one that was away while it changed does not.
        w.run(1088, 2000);
        w.view(column(vec![]));
        w.view(bell(0, false));
        assert!(!w.vs.icons.moving());
        w.view(column(vec![]));
        w.view(bell(1, true));
        assert_eq!(played().len(), 1);
        // A window that opens to say something.
        let note = |id: &str| column(vec![row(vec![glyph("\u{e0ce}")]).arrives(id, true)]);
        let mut w = Window::new(note("a"));
        w.view(note("a"));
        assert_eq!(played().len(), 1);
        // It waits for the window to be out.
        w.run(2000, 2000 + u64::from(OUT) - 20);
        assert!(!w.shown(&[0, 0]) && w.vs.icons.moving());
        w.run(2000 + u64::from(OUT), 2000 + u64::from(OUT) + 80);
        assert!(w.shown(&[0, 0]));
        w.view(note("b"));
        assert_eq!(played().len(), 1);
        end();
    }

    #[test]
    fn the_three_choices() {
        let tree = |on: bool| column(vec![button(CODE), button(CODE).hints(), row(vec![glyph(CODE).tells("x", on)])]);
        for (choice, pointer, hint, click, change) in [(When::Used, 0, 1, 1, 1), (When::Hover, 1, 1, 1, 1), (When::Never, 0, 0, 0, 0)] {
            at(0);
            played();
            set_when(choice);
            let mut w = Window::new(tree(false));
            let count = |w: &mut Window, from: u64| {
                w.run(from, from + 900);
                played().len()
            };
            w.over(Some(&[0, 0]));
            assert_eq!(count(&mut w, 0), pointer, "{choice:?}");
            w.over(Some(&[1, 0]));
            assert_eq!(count(&mut w, 1000), hint, "{choice:?}");
            w.over(None);
            w.click(&[0]);
            w.view(tree(false));
            assert_eq!(count(&mut w, 2000), click, "{choice:?}");
            at(5000);
            w.view(tree(true));
            assert_eq!(count(&mut w, 5000), change, "{choice:?}");
            assert!(w.vs.icons.all.is_empty());
        }
        // With less motion none of it, and what changed meanwhile is no news later.
        set_when(When::Used);
        let mut w = Window::new(tree(false));
        transition::set_motion(Motion::Reduced);
        w.click(&[0]);
        w.view(tree(true));
        assert!(!w.vs.icons.moving());
        transition::set_motion(Motion::Full);
        w.view(tree(true));
        assert!(!w.vs.icons.moving() && played().is_empty());
        end();
    }

    /// Nobody holds the pose of a click: there and back.
    #[test]
    fn a_pose_goes_there_and_back() {
        at(0);
        let (code, _, _) = icons::ALL.iter().find(|a| a.2.contains("data-pose") && !a.2.contains("data-play")).expect("one with a pose alone");
        let tree = || column(vec![button(code)]);
        let mut w = Window::new(tree());
        w.click(&[0]);
        w.view(tree());
        w.run(0, 120);
        assert!(w.shown(&[0, 0]));
        w.run(128, 700);
        assert!(!w.shown(&[0, 0]) && !w.vs.icons.moving() && w.vs.icons.all.is_empty());
        end();
    }

    /// `scripts/dev/cargo-prueba test --profile prueba --lib cost_of_a_frame -- --ignored --nocapture`
    #[test]
    #[ignore = "measure"]
    fn cost_of_a_frame() {
        use crate::ui::text::{TextEngine, TextSpec};
        let mut all: Vec<(&str, &Moves, [f32; 2])> = Vec::new();
        for (code, file, svg) in icons::ALL {
            let t = Instant::now();
            let Some(m) = Moves::read(svg).unwrap() else { continue };
            let read = t.elapsed().as_secs_f32() * 1e6;
            let m: &'static Moves = Box::leak(Box::new(m));
            let mut us = [0.0; 2];
            for (us, size) in us.iter_mut().zip([64.0 / 3.0, 32.0]) {
                let mut engine = TextEngine::new();
                let spec = TextSpec { text: code, font: Font::Phosphor, size, weight: FontWeight::Normal, wrap: false, ellipsize: crate::ui::Ellipsize::None };
                engine.moved(m, &m.on(1.0), &spec, crate::ui::Color::rgb(255, 255, 255), 0.0);
                let n = 400;
                let t = Instant::now();
                for i in 0..n {
                    engine.moved(m, &m.on(5.0 + i as f32 * m.lasts(false).max(m.lasts(true)) as f32 / n as f32), &spec, crate::ui::Color::rgb(255, 255, 255), 0.0);
                }
                *us = t.elapsed().as_secs_f32() * 1e6 / n as f32;
            }
            println!("{file:<20} read {read:6.0} us   16 px {:5.1} us   24 px {:5.1} us a frame (4/3)", us[0], us[1]);
            all.push((file, m, us));
        }
        for (i, px) in [16, 24].iter().enumerate() {
            let mut v: Vec<f32> = all.iter().map(|a| a.2[i]).collect();
            v.sort_by(f32::total_cmp);
            println!("{px} px at 4/3: median {:.1} us, most {:.1} us", v[v.len() / 2], v[v.len() - 1]);
        }
    }
}
