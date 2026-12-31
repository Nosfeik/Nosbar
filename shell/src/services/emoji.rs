//! Emoji: the list and its names (`emoji/data.tsv`, made from Unicode's own
//! files by `tools/emoji_data.py`, notice in `emoji/LICENSE.unicode`), the
//! search in English and Spanish, the ones used last and their pictures.

use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tiny_skia::Pixmap;

use super::apps::fold;
use super::usage::Usage;
use super::{gnome, util};

#[derive(Debug)]
pub struct Emoji {
    pub text: &'static str,
    /// Its place in Unicode's groups: faces, people, animals, food, travel,
    /// activities, objects, symbols and flags.
    pub group: u8,
    pub english: &'static str,
    pub spanish: &'static str,
    /// Folded names and keywords, `|` between them.
    words: &'static str,
    /// The characters a skin tone goes after ("0,3").
    tones: &'static str,
}

pub const GROUPS: u8 = 9;
/// Skin tones; 0 = the yellow one.
pub const TONES: u8 = 6;
/// How many of the used ones are kept in sight.
pub const RECENT: usize = 20;
/// The ones people use the most, first among equals.
const COMMON: &str = "😂🤣😭😅😊😍🥰😘🥺😎🤔🙄😴😡🥳😱🤯👍👎👌👏🙏💪👀❤🔥✨🎉💯✅❌⚠🚀💀🤷🤦👋🐶🐱🎂🍕🍺☕🌮⚽🎮🎵💻📱📷💰📌🔒🔑⭐🌙☀🌧🌈";
/// Device-independent size they are drawn at, wherever they are: with another
/// one in sight all of them are drawn again (`picture`).
pub const PICTURE: f32 = 31.0;
/// The one that stands for the skin tone.
pub const HAND: &str = "\u{270b}";
const VS16: char = '\u{fe0f}';

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn parse(data: &'static str) -> impl Iterator<Item = (Emoji, f32)> {
    data.lines().filter_map(|l| {
        let mut f = l.split('\t');
        let text = f.next()?;
        let group = f.next()?.parse().ok()?;
        let version = f.next()?.parse().ok()?;
        let e = Emoji { text, group, english: f.next()?, spanish: f.next()?, words: f.next()?, tones: f.next()? };
        Some((e, version))
    })
}

static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();

/// `all`, if it was read already: fine on the UI thread.
pub fn ready() -> Option<&'static [Emoji]> {
    ALL.get().map(Vec::as_slice)
}

/// Every emoji the font can draw, in Unicode's order. The first call reads
/// the list and the font.
pub fn all() -> &'static [Emoji] {
    ALL.get_or_init(|| {
        // Only the latest ones can be missing from an older font.
        parse(include_str!("emoji/data.tsv")).filter(|(e, v)| *v < 15.0 || drawable(e.text)).map(|(e, _)| e).collect()
    })
}

/// The size the picker shows them at, once it did.
static SHOWN: AtomicU32 = AtomicU32::new(0);

/// What the picker shows as it opens: the ones used, the hand of the tones
/// and the first page.
fn first_seen() -> Vec<String> {
    let mut out = recent();
    out.extend(find(HAND).map(|e| e.toned(tone())));
    out.extend(all().iter().take(60).map(|e| e.text.to_owned()));
    out
}

/// Read the list and draw what is seen first, off the UI thread; at `px`
/// unless the picker was seen to use another size.
pub fn prepare(px: u32) {
    for text in first_seen() {
        let shown = SHOWN.load(Ordering::Relaxed);
        kept(&text, if shown == 0 { px } else { shown });
    }
}

impl Emoji {
    pub fn has_tones(&self) -> bool {
        self.tones != "-"
    }

    /// With the skin tone `tone` (0..`TONES`), where it takes one.
    pub fn toned(&self, tone: u8) -> String {
        let Some(mark) = char::from_u32(0x1f3fa + u32::from(tone)).filter(|_| tone > 0 && self.has_tones()) else {
            return self.text.into();
        };
        let after = |i: usize| self.tones.split(',').any(|n| n.parse() == Ok(i));
        let mut out = String::with_capacity(self.text.len() + 8);
        for (i, c) in self.text.chars().enumerate() {
            // The tone takes the place of the "as a picture" mark.
            if c == VS16 && i > 0 && after(i - 1) {
                continue;
            }
            out.push(c);
            if after(i) {
                out.push(mark);
            }
        }
        out
    }

    /// How well it answers `words` (folded), 0 = it doesn't.
    fn score(&self, words: &[String]) -> u32 {
        let whole = |w: &str| self.words.split('|').take(2).any(|n| n == w);
        let one = |w: &String| {
            let mut best = 0;
            for (i, name) in self.words.split('|').enumerate() {
                for (at, word) in name.split([' ', ':', ',', '-']).enumerate() {
                    if !word.starts_with(w.as_str()) {
                        continue;
                    }
                    let exact = word.len() == w.len();
                    best = best.max(match (i < 2, exact) {
                        // In its name, the sooner the better.
                        (true, true) => 80 - at.min(8) as u32,
                        (true, false) => 50 - at.min(8) as u32,
                        (false, true) => 60 - at.min(8) as u32,
                        (false, false) => 30 - at.min(8) as u32,
                    });
                }
                if best == 0 && w.len() > 2 && name.contains(w.as_str()) {
                    best = 5;
                }
            }
            best
        };
        let each: Vec<u32> = words.iter().map(one).collect();
        if each.contains(&0) {
            return 0;
        }
        let all = words.join(" ");
        each.iter().sum::<u32>() / each.len() as u32 + if whole(&all) { 100 } else { 0 }
    }
}

/// Places in `all()` of what answers `text`, best first.
pub fn search(text: &str) -> Vec<usize> {
    let folded: String = fold(text).into_iter().collect();
    let words: Vec<String> = folded.split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return (0..all().len()).collect();
    }
    let used: Vec<&str> = recent().iter().filter_map(|t| find(t)).map(|e| e.text).collect();
    let score = |e: &Emoji| match e.score(&words) {
        0 => 0,
        s => s + if used.contains(&e.text) { 25 } else if COMMON.contains(e.text.trim_end_matches(VS16)) { 15 } else { 0 },
    };
    let mut hits: Vec<(u32, usize)> = all().iter().enumerate().map(|(i, e)| (score(e), i)).filter(|h| h.0 > 0).collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.into_iter().map(|h| h.1).collect()
}

/// The emoji a text is, whatever its tone.
pub fn find(text: &str) -> Option<&'static Emoji> {
    let bare = |s: &str| -> String { s.chars().filter(|&c| c != VS16 && !('\u{1f3fb}'..='\u{1f3ff}').contains(&c)).collect() };
    let want = bare(text);
    all().iter().find(|e| bare(e.text) == want)
}

// ---------------------------------------------------------------- used

static USED: Mutex<Option<Usage>> = Mutex::new(None);
static TONE: AtomicU8 = AtomicU8::new(0);
/// The tone lives with the counts, as the uses of these.
const TONE_KEYS: [&str; TONES as usize] = ["tone0", "tone1", "tone2", "tone3", "tone4", "tone5"];

fn used<R>(f: impl FnOnce(&mut Usage) -> R) -> R {
    let mut guard = lock(&USED);
    let u = guard.get_or_insert_with(|| {
        let u = Usage::load("emoji").0;
        let last = u.latest().into_iter().find_map(|k| TONE_KEYS.iter().position(|t| *t == k));
        TONE.store(last.unwrap_or(0) as u8, Ordering::Relaxed);
        u
    });
    f(u)
}

/// The last ones used, tone and all, the latest first.
pub fn recent() -> Vec<String> {
    used(|u| u.latest().into_iter().filter(|t| !t.starts_with("tone")).take(RECENT).map(str::to_owned).collect())
}

/// Out of the used ones.
pub fn unuse(text: &str) {
    used(|u| u.remove(text));
    std::thread::spawn(|| used(|u| u.save()));
}

/// The skin tone emoji are shown with.
pub fn tone() -> u8 {
    TONE.load(Ordering::Relaxed)
}

pub fn set_tone(tone: u8) {
    if tone == self::tone() || tone >= TONES {
        return;
    }
    TONE.store(tone, Ordering::Relaxed);
    used(|u| u.used(TONE_KEYS[tone as usize]));
    std::thread::spawn(|| used(|u| u.save()));
}

/// Paste it in the window that was in use, or leave it in the clipboard
/// when that can't be done. Off the UI thread, with the notch closed.
pub fn put(text: &str) -> Result<(), String> {
    used(|u| {
        u.used(text);
        u.save();
    });
    if gnome::serves("pegar") && gnome::call("pegar", serde_json::json!({"texto": text})).is_ok() {
        return Ok(());
    }
    super::apps::copy(text)
}

// ---------------------------------------------------------------- pictures

/// The emoji font and nothing else: the text engine would load every font
/// of the system to get to it.
struct Pen {
    fonts: FontSystem,
    swash: SwashCache,
    family: String,
}

/// Pictures kept: the rows in sight a few times over.
const KEPT: usize = 400;

#[derive(Default)]
struct Pictures {
    px: u32,
    /// With when it was last asked for.
    drawn: HashMap<String, (Option<Arc<Pixmap>>, u64)>,
    clock: u64,
}

static PICTURES: Mutex<Option<Pictures>> = Mutex::new(None);

static PEN: Mutex<Option<Pen>> = Mutex::new(None);

fn pen() -> MutexGuard<'static, Option<Pen>> {
    let mut pen = lock(&PEN);
    if pen.is_none() {
        *pen = Pen::new();
    }
    pen
}

fn font_file() -> Option<String> {
    let usual = "/usr/share/fonts/noto/NotoColorEmoji.ttf";
    if std::path::Path::new(usual).exists() {
        return Some(usual.into());
    }
    let out = util::command("fc-match").args(["emoji:color=true", "-f", "%{file}"]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned()).filter(|f| !f.is_empty())
}

impl Pen {
    fn new() -> Option<Self> {
        let mut db = fontdb::Database::new();
        db.load_font_file(font_file()?).ok()?;
        let family = db.faces().next()?.families.first()?.0.clone();
        Some(Self { fonts: FontSystem::new_with_locale_and_db("en-US".into(), db), swash: SwashCache::new(), family })
    }

    fn shape(&mut self, text: &str, size: f32) -> Buffer {
        let mut b = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.25));
        b.set_size(None, None);
        b.set_text(text, &Attrs::new().family(Family::Name(&self.family)), Shaping::Advanced, None);
        b.shape_until_scroll(&mut self.fonts, false);
        b
    }

    /// One glyph for the whole sequence: a font that doesn't know one draws
    /// its pieces side by side.
    fn knows(&mut self, text: &str) -> bool {
        let b = self.shape(text, 32.0);
        let n: Vec<u16> = b.layout_runs().flat_map(|r| r.glyphs.iter().map(|g| g.glyph_id)).collect();
        matches!(n[..], [id] if id != 0)
    }

    fn draw(&mut self, text: &str, px: u32) -> Option<Pixmap> {
        // Noto's pictures are 136 wide for a size of 109.
        let b = self.shape(text, px as f32 * 109.0 / 136.0);
        let key = b.layout_runs().next()?.glyphs.first()?.physical((0.0, 0.0), 1.0).cache_key;
        let img = self.swash.get_image_uncached(&mut self.fonts, key)?;
        if img.content != SwashContent::Color {
            return None;
        }
        let (w, h) = (img.placement.width, img.placement.height);
        let mut out = Pixmap::new(px, px)?;
        let (ox, oy) = ((px as i32 - w as i32) / 2, (px as i32 - h as i32) / 2);
        let data = out.data_mut();
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (tx, ty) = (x + ox, y + oy);
                if !(0..px as i32).contains(&tx) || !(0..px as i32).contains(&ty) {
                    continue;
                }
                let s = &img.data[(y as usize * w as usize + x as usize) * 4..][..4];
                let d = &mut data[(ty as usize * px as usize + tx as usize) * 4..][..4];
                let a = u32::from(s[3]);
                for i in 0..3 {
                    d[i] = ((u32::from(s[i]) * a + 127) / 255) as u8;
                }
                d[3] = s[3];
            }
        }
        Some(out)
    }
}

fn drawable(text: &str) -> bool {
    pen().as_mut().is_some_and(|p| p.knows(text))
}

/// The picture of an emoji in a `px`×`px` box. Drawn once (a fraction of a
/// ms) and kept while it is in use.
pub fn picture(text: &str, px: u32) -> Option<Arc<Pixmap>> {
    SHOWN.store(px, Ordering::Relaxed);
    kept(text, px)
}

fn kept(text: &str, px: u32) -> Option<Arc<Pixmap>> {
    {
        let mut guard = lock(&PICTURES);
        let p = guard.get_or_insert_with(Pictures::default);
        if p.px != px {
            *p = Pictures { px, ..Pictures::default() };
        }
        p.clock += 1;
        let now = p.clock;
        if let Some((pic, last)) = p.drawn.get_mut(text) {
            *last = now;
            return pic.clone();
        }
    }
    let pic = pen().as_mut().and_then(|p| p.draw(text, px)).map(Arc::new);
    let mut guard = lock(&PICTURES);
    if let Some(p) = guard.as_mut().filter(|p| p.px == px) {
        if p.drawn.len() >= KEPT {
            // The older half goes at once, not one per picture.
            let mut ages: Vec<u64> = p.drawn.values().map(|d| d.1).collect();
            ages.sort_unstable();
            let middle = ages[ages.len() / 2];
            p.drawn.retain(|_, d| d.1 > middle);
        }
        p.drawn.insert(text.into(), (pic.clone(), p.clock));
    }
    pic
}

/// What comes next when the list moves, wanted soon: drawn by a thread, so that
/// a row that comes into view is there already.
pub fn ahead(texts: impl Iterator<Item = String>) {
    static NEXT: Mutex<(Vec<String>, bool)> = Mutex::new((Vec::new(), false));
    let px = SHOWN.load(Ordering::Relaxed);
    let missing: Vec<String> = {
        let guard = lock(&PICTURES);
        // Nothing shown yet: its first pictures say how big they are.
        let Some(p) = guard.as_ref().filter(|p| p.px == px && px > 0) else { return };
        texts.filter(|t| !p.drawn.contains_key(t)).collect()
    };
    let mut next = lock(&NEXT);
    // Only what is near where the list is now.
    next.0 = missing;
    if next.0.is_empty() || std::mem::replace(&mut next.1, true) {
        return;
    }
    drop(next);
    let draw = || loop {
        let mut next = lock(&NEXT);
        let Some(text) = next.0.pop() else {
            next.1 = false;
            return;
        };
        drop(next);
        kept(&text, SHOWN.load(Ordering::Relaxed));
    };
    if std::thread::Builder::new().name("emoji".into()).spawn(draw).is_err() {
        lock(&NEXT).1 = false;
    }
}

/// The picker closed a while ago: let go of its font and of all but what is
/// seen first.
pub fn forget() {
    *lock(&PEN) = None;
    let first = first_seen();
    if let Some(p) = lock(&PICTURES).as_mut() {
        p.drawn.retain(|t, _| first.contains(t));
        p.drawn.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Emoji> {
        parse(include_str!("emoji/data.tsv")).map(|(e, _)| e).collect()
    }
    fn first(text: &str) -> &'static str {
        search(text).first().map_or("", |&i| all()[i].text)
    }

    #[test]
    fn the_list_is_whole() {
        let l = list();
        assert!(l.len() > 1900, "{}", l.len());
        assert!((0..GROUPS).all(|g| l.iter().any(|e| e.group == g)));
        assert!(l.windows(2).all(|w| w[0].group <= w[1].group), "in groups");
        for e in &l {
            assert!(!e.text.is_empty() && !e.english.is_empty() && !e.spanish.is_empty());
            let w: String = fold(e.words).into_iter().collect();
            assert_eq!(w, e.words, "already folded");
        }
    }

    #[test]
    fn skin_tones_go_where_they_should() {
        let l = list();
        let of = |t: &str| l.iter().find(|e| e.text == t).unwrap();
        assert_eq!(of("👍").toned(3), "👍🏽");
        assert_eq!(of("👍").toned(0), "👍");
        assert_eq!(of("😂").toned(3), "😂");
        assert_eq!(of("✌️").toned(1), "✌🏻", "instead of U+FE0F");
        assert_eq!(of("🕵️‍♂️").toned(5), "🕵🏿‍♂️");
        assert!(!of("👨‍👩‍👧").has_tones());
    }

    #[test]
    fn searches_in_both_languages() {
        for (text, emoji) in [
            ("taco", "🌮"),
            ("fuego", "🔥"),
            ("fire", "🔥"),
            ("corazón rojo", "❤️"),
            ("red heart", "❤️"),
            ("CORAZON ROJO", "❤️"),
            ("pulgar arriba", "👍"),
            ("thumbs up", "👍"),
            ("mexico", "🇲🇽"),
            ("corazon", "❤️"),
            ("100", "💯"),
        ] {
            assert_eq!(first(text), emoji, "{text}");
        }
        assert!(search("zzzz").is_empty());
        assert_eq!(search("").len(), all().len());
        assert!(["🐕", "🐶"].contains(&first("perro")));
        assert!(search("rofl").iter().take(3).any(|&i| all()[i].text == "🤣"));
        assert!(search("risa").iter().any(|&i| all()[i].text == "😂"));
    }

    #[test]
    fn found_whatever_its_tone() {
        assert_eq!(find("👍🏽").unwrap().text, "👍");
        assert_eq!(find("❤").unwrap().text, "❤️");
        assert!(find("x").is_none());
    }

    #[test]
    fn pictures_are_in_color_and_kept_few() {
        if font_file().is_none() {
            return;
        }
        let p = picture("😂", 40).expect("drawn");
        let yellow = p.pixels().iter().filter(|c| c.red() > 200 && c.green() > 150 && c.blue() < 120).count();
        assert!(yellow > 300, "{yellow}");
        assert!(drawable("🇲🇽") && drawable("👩🏽‍🚀") && !drawable("😂😂"));
        for e in all().iter().take(KEPT + 50) {
            picture(e.text, 40);
        }
        assert!(lock(&PICTURES).as_ref().unwrap().drawn.len() <= KEPT);
    }
}
