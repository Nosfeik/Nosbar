//! Text shaping (cosmic-text) and rasterisation into small cached pixmaps.

use cosmic_text::{
    Attrs, Buffer, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping, SwashCache,
    SwashContent, Weight, Wrap,
};
use tiny_skia::Pixmap;

use super::element::{Color, Ellipsize, Font, FontWeight};
use super::hash::FastMap;

/// Transparent guard outside the measured ink bounds (plus blur support).
pub const PAD: i32 = 3;

pub fn family_name(f: Font) -> &'static str {
    family_for(f, crate::theme::pildora())
}

/// The pildora style writes in Lexend and draws Phosphor's regular (line)
/// icons; the other styles keep Ubuntu and Phosphor Bold.
fn family_for(f: Font, pildora: bool) -> &'static str {
    match f {
        Font::Sans if pildora => "Lexend",
        Font::Sans => "Ubuntu Nerd Font",
        Font::Mono => "Mononoki Nerd Font",
        Font::Icons if pildora => "Phosphor",
        Font::Icons | Font::Phosphor => "Phosphor-Bold",
        Font::Nerd => "Ubuntu Nerd Font",
        Font::Condensed => "Roboto Condensed",
        Font::Numerals => "Nosbar Numerals",
    }
}

/// 一 to 十 and nothing else, in the binary: most desktops have no font with
/// them. From Noto Sans CJK, under the Open Font License.
const NUMERALS: &[u8] = include_bytes!("fonts/numerals.otf");

/// The Nerd Font glyphs are installed (`Font::Nerd`).
pub fn has_nerd() -> bool {
    NERD.load(std::sync::atomic::Ordering::Relaxed)
}
static NERD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Its own face has all of `text`: nothing is borrowed from another font.
#[cfg(test)]
pub fn has_glyph(font: Font, text: &str) -> bool {
    thread_local!(static FONTS: std::cell::RefCell<FontSystem> = primary_fonts().into());
    FONTS.with_borrow_mut(|fonts| {
        let id = fonts.db().faces().find(|f| f.families.iter().any(|(name, _)| name == family_name(font))).map(|f| f.id);
        let face = id.and_then(|id| fonts.get_font(id, Weight::NORMAL));
        face.is_some_and(|f| text.chars().all(|c| f.as_swash().charmap().map(c) != 0))
    })
}

/// Every family the engine loads up front (both styles).
const FAMILIES: [(Font, bool); 6] = [
    (Font::Sans, false),
    (Font::Mono, false),
    (Font::Icons, false),
    (Font::Sans, true),
    (Font::Icons, true),
    (Font::Condensed, false),
];

/// Cache id of a font: the same `Font` is another face under pildora.
fn font_id(f: Font) -> u8 {
    f as u8 | if crate::theme::pildora() { 0x80 } else { 0 }
}

/// Everything that determines the shape of a piece of text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpec<'a> {
    pub text: &'a str,
    pub font: Font,
    pub size: f32,
    pub weight: FontWeight,
    pub wrap: bool,
    pub ellipsize: Ellipsize,
}

/// A text this short of room is whole all the same (px). Its width is rounded
/// up and the box it is in may be a pixel narrower than its parts add up to.
const SLACK: f32 = 1.0;

/// The longest text of an element, in bytes: whatever a program calls its
/// window or its menu, laying it out can't freeze the bar.
const LONGEST: usize = 12_000;

impl TextSpec<'_> {
    fn capped(&self) -> Self {
        Self { text: &self.text[..self.text.floor_char_boundary(LONGEST)], ..*self }
    }
}

fn cosmic_weight(f: Font, w: FontWeight) -> Weight {
    match w {
        // They have one face: asked for another weight (an icon in something
        // bold), all the fonts of the system were read to look for it.
        _ if matches!(f, Font::Numerals | Font::Phosphor | Font::Icons) => Weight::NORMAL,
        FontWeight::Normal => Weight::NORMAL,
        FontWeight::Medium => Weight::MEDIUM,
        // Lexend's boldest installed face is SemiBold (600), the 12a's bold.
        // The notch's fonts have none: another family would take its place.
        FontWeight::Bold if !matches!(f, Font::Condensed | Font::Phosphor) && crate::theme::pildora() => Weight::SEMIBOLD,
        FontWeight::Bold => Weight::BOLD,
    }
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct TextKey {
    text: String,
    font: u8,
    size: u32,
    weight: u8,
    wrap: bool,
    ellipsize: u8,
    /// Width limit in 1/4 px, None = unlimited.
    max_w: Option<u32>,
}

/// A text is kept in this many colors, with their shadows: the last ones.
const COLORS: usize = 32;

struct Shaped {
    w: f32,
    h: f32,
    buffer: Buffer,
    /// One of `icons`, in place of what is in the buffer.
    own: Option<cosmic_text::SwashImage>,
    ink: (i32, i32, i32, i32),
    /// Rendered pixmaps by (color, blur radius).
    pixmaps: Vec<((Color, u32), Raster)>,
    /// The shade under it, on glass.
    halo: Option<super::glass::Halo>,
    used: u64,
}

/// Raster origin relative to the logical advance box, independent of ink bounds.
pub struct Raster {
    pub pixmap: Pixmap,
    pub x: i32,
    pub y: i32,
}

pub struct TextEngine {
    fonts: FontSystem,
    fallback_loaded: bool,
    swash: SwashCache,
    cache: FastMap<TextKey, Shaped>,
    lookup: TextKey,
    frame: u64,
    metrics: FastMap<(u8, u32, u8), f32>,
    /// The last pictures of icons that move.
    moved: Vec<(Moved, Raster)>,
    /// Until then a text it does not have is shaped (`hurry`), and how many were.
    until: Option<(std::time::Instant, u32)>,
    /// The views measure with it (`ui::lend_words`): its frames are the ones that are painted.
    pub lent: bool,
    /// How many were shaped.
    #[cfg(test)]
    pub shaped: usize,
    /// What stands for the ones there was no time for, if there was any.
    short: Option<Box<Shaped>>,
}

/// The icon, its size and its box, where its parts are, its color and blur.
type Moved = (*const super::icon_motion::Moves, [u32; 3], Vec<u32>, (Color, u32));

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Find the two bundled Nerd Font families without a fontconfig subprocess.
/// Unusual filenames/install locations retain fontconfig discovery as fallback.
fn primary_fonts() -> FontSystem {
    use std::path::PathBuf;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let mut stack = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        home.join(".fonts"),
        data.join("fonts"),
    ];
    let mut paths: [Vec<PathBuf>; FAMILIES.len()] = Default::default();
    let mut visited = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        let Ok(real) = std::fs::canonicalize(&dir) else {
            continue;
        };
        if !visited.insert(real) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                stack.push(path);
            } else {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name == "phosphor-bold.ttf" {
                    paths[2].push(path);
                    continue;
                }
                if name.starts_with("lexend-") && name.ends_with(".ttf") {
                    paths[3].push(path);
                    continue;
                }
                if name == "phosphor.ttf" {
                    paths[4].push(path);
                    continue;
                }
                if name.starts_with("robotocondensed-") && name.ends_with(".ttf") && !name.contains("italic") {
                    paths[5].push(path);
                    continue;
                }
                let family = if name.starts_with("ubuntu") {
                    0
                } else if name.starts_with("mononoki") {
                    1
                } else {
                    continue;
                };
                let compact: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                if name.contains("nerd")
                    && ![
                        "ubuntumono",
                        "ubuntusans",
                        "ubuntunerdfontmono",
                        "ubuntunerdfontpropo",
                        "mononokinerdfontmono",
                        "mononokinerdfontpropo",
                    ]
                    .iter()
                    .any(|prefix| compact.starts_with(prefix))
                {
                    paths[family].push(path);
                }
            }
        }
    }
    let mut db = cosmic_text::fontdb::Database::new();
    for (family, mut paths) in FAMILIES.map(|(f, p)| family_for(f, p)).into_iter().zip(paths) {
        paths.sort();
        paths.dedup();
        for path in paths {
            let _ = db.load_font_file(path);
        }
        if db
            .query(&cosmic_text::fontdb::Query {
                families: &[Family::Name(family)],
                ..Default::default()
            })
            .is_none()
        {
            if let Ok(out) = crate::services::util::command("fc-list")
                .args([family, "-f", "%{file}\n"])
                .output()
            {
                let mut paths: Vec<_> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::to_owned)
                    .collect();
                paths.sort();
                paths.dedup();
                for path in paths {
                    let _ = db.load_font_file(path);
                }
            }
        }
    }
    // A font collection can contain unrelated faces alongside a requested family.
    let unrelated: Vec<_> =
        db.faces()
            .filter(|face| {
                !face.families.iter().any(|(name, _)| {
                    FAMILIES.iter().any(|&(f, p)| name == family_for(f, p))
                })
            })
            .map(|face| face.id)
            .collect();
    for id in unrelated {
        db.remove_face(id);
    }
    let nerd = db.faces().any(|f| f.families.iter().any(|(name, _)| name == family_name(Font::Nerd)));
    NERD.store(nerd, std::sync::atomic::Ordering::Relaxed);
    db.load_font_data(NUMERALS.to_vec());
    db.set_monospace_family("Noto Sans Mono");
    db.set_sans_serif_family("Open Sans");
    db.set_serif_family("DejaVu Serif");
    // Match cosmic-text's sys-locale Unix precedence and BCP47 normalization.
    let locale = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
        .map(|s| {
            s.split(':')
                .next()
                .unwrap_or("")
                .chars()
                .take_while(|c| *c != '.' && *c != '@')
                .map(|c| if c == '_' { '-' } else { c })
                .collect()
        })
        .unwrap_or_else(|| "en-US".into());
    FontSystem::new_with_locale_and_db(locale, db)
}

fn load_fallback(fonts: &mut FontSystem) {
    let placeholder =
        FontSystem::new_with_locale_and_db(String::new(), cosmic_text::fontdb::Database::new());
    let previous = std::mem::replace(fonts, placeholder);
    let (locale, mut db) = previous.into_locale_and_db();
    db.load_system_fonts();
    *fonts = FontSystem::new_with_locale_and_db(locale, db);
}

/// A glyph image over premultiplied RGBA pixels, its top left at `(gx, gy)`.
fn blend(data: &mut [u8], (pw, ph): (i32, i32), img: &cosmic_text::SwashImage, gx: i32, gy: i32, color: Color) {
    let (gw, gh) = (img.placement.width as i32, img.placement.height as i32);
    for yy in 0..gh {
        let py = gy + yy;
        if py < 0 || py >= ph {
            continue;
        }
        for xx in 0..gw {
            let px = gx + xx;
            if px < 0 || px >= pw {
                continue;
            }
            let si = (yy * gw + xx) as usize;
            let (r, g, b, a) = match img.content {
                SwashContent::Mask => {
                    let a = img.data[si] as u32 * color.a as u32 / 255;
                    (color.r as u32, color.g as u32, color.b as u32, a)
                }
                SwashContent::SubpixelMask => {
                    let a = img.data[si * 4 + 1] as u32 * color.a as u32 / 255;
                    (color.r as u32, color.g as u32, color.b as u32, a)
                }
                SwashContent::Color => {
                    let d = &img.data[si * 4..si * 4 + 4];
                    (
                        d[0] as u32,
                        d[1] as u32,
                        d[2] as u32,
                        d[3] as u32 * color.a as u32 / 255,
                    )
                }
            };
            if a == 0 {
                continue;
            }
            let di = (py as usize * pw as usize + px as usize) * 4;
            let inv = 255 - a;
            let px_ = &mut data[di..di + 4];
            px_[0] = ((r * a + px_[0] as u32 * inv) / 255) as u8;
            px_[1] = ((g * a + px_[1] as u32 * inv) / 255) as u8;
            px_[2] = ((b * a + px_[2] as u32 * inv) / 255) as u8;
            px_[3] = (a + px_[3] as u32 * inv / 255).min(255) as u8;
        }
    }
}

/// A run of a `paragraph` in one face.
pub struct Run {
    pub range: std::ops::Range<usize>,
    pub font: Font,
    pub size: f32,
    pub weight: FontWeight,
    pub italic: bool,
    /// Takes no room and is not drawn (its bytes keep their places).
    pub hidden: bool,
}

/// A glyph of a `paragraph`: the bytes it stands for and where it goes.
#[derive(Clone, Copy)]
pub struct Placed {
    pub start: u32,
    pub end: u32,
    pub x: f32,
    pub w: f32,
    pub rtl: bool,
    /// None: nothing to draw (a space, a hidden run).
    pub ink: Option<Ink>,
}

/// What `TextEngine::draw_glyph` needs, relative to the row's baseline.
#[derive(Clone, Copy)]
pub struct Ink {
    key: cosmic_text::CacheKey,
    x: i32,
    y: i32,
}

impl TextEngine {
    /// `text` (one line) wrapped at `max_w`: the glyphs of each row. `runs`
    /// cover it all. `x0` is added to every x before it is rounded.
    pub fn paragraph(&mut self, text: &str, runs: &[Run], max_w: f32, x0: f32) -> Vec<Vec<Placed>> {
        let size = runs.first().map_or(14.0, |r| r.size);
        let mut buffer = Buffer::new_empty(Metrics::new(size, size));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_tab_width(4);
        buffer.set_size(Some(max_w.max(size)), None);
        let attrs = |r: &Run| {
            Attrs::new()
                .family(Family::Name(family_name(r.font)))
                .weight(cosmic_weight(r.font, r.weight))
                .style(if r.italic { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal })
                // Never 0: cosmic-text divides by it.
                .metrics(Metrics::new(if r.hidden { 0.01 } else { r.size }, size))
        };
        loop {
            buffer.set_rich_text(runs.iter().map(|r| (&text[r.range.clone()], attrs(r))), &Attrs::new(), Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut self.fonts, false);
            let missing = || buffer.layout_runs().any(|r| r.glyphs.iter().any(|g| g.glyph_id == 0));
            if self.fallback_loaded || !missing() {
                break;
            }
            load_fallback(&mut self.fonts);
            self.fallback_loaded = true;
        }
        let bytes = text.as_bytes();
        buffer
            .layout_runs()
            .map(|row| {
                let place = |g: &cosmic_text::LayoutGlyph| {
                    let hidden = g.font_size < 1.0;
                    let ink = (!hidden && !bytes[g.start].is_ascii_whitespace()).then(|| {
                        let p = g.physical((x0, 0.0), 1.0);
                        Ink { key: p.cache_key, x: p.x, y: p.y }
                    });
                    Placed { start: g.start as u32, end: g.end as u32, x: x0 + g.x, w: g.w, rtl: g.level.is_rtl(), ink }
                };
                row.glyphs.iter().map(place).collect()
            })
            .collect()
    }

    /// Ascent and descent of a face, in pixels.
    pub fn ascent(&mut self, spec: &TextSpec) -> (f32, f32) {
        self.line_height(spec);
        let weight = cosmic_weight(spec.font, spec.weight);
        let families = [Family::Name(family_name(spec.font)), Family::SansSerif];
        let id = self.fonts.db().query(&cosmic_text::fontdb::Query { families: &families, weight, ..Default::default() });
        id.and_then(|id| self.fonts.get_font(id, weight)).map_or((spec.size * 0.8, spec.size * 0.2), |font| {
            let m = font.metrics();
            let k = spec.size / m.units_per_em as f32;
            (m.ascent * k, -m.descent * k)
        })
    }

    /// Draw a glyph of `paragraph` with its row's origin at `(x, baseline)`.
    pub fn draw_glyph(&mut self, pm: &mut Pixmap, ink: &Ink, x: i32, baseline: i32, color: Color) {
        let size = (pm.width() as i32, pm.height() as i32);
        if let Some(img) = self.swash.get_image(&mut self.fonts, ink.key) {
            let (gx, gy) = (x + ink.x + img.placement.left, baseline + ink.y - img.placement.top);
            blend(pm.data_mut(), size, img, gx, gy, color);
        }
    }

    pub fn new() -> Self {
        Self {
            fonts: primary_fonts(),
            fallback_loaded: false,
            swash: SwashCache::new(),
            cache: Default::default(),
            lookup: TextKey::default(),
            frame: 0,
            metrics: Default::default(),
            moved: Vec::new(),
            until: None,
            short: None,
            lent: false,
            #[cfg(test)]
            shaped: 0,
        }
    }

    /// What is measured from now to `kept_up` has until then: a text that is not shaped yet by
    /// then is left for the next time (but for the first ones, or it would not end).
    pub fn hurry(&mut self, until: std::time::Instant) {
        (self.until, self.short) = (Some((until, 0)), None);
    }

    /// There was time for all of them. If not, what was measured is good for nothing.
    pub fn kept_up(&mut self) -> bool {
        self.until = None;
        self.short.take().is_none()
    }

    pub fn line_height(&mut self, spec: &TextSpec) -> f32 {
        let key = (font_id(spec.font), spec.size.to_bits(), cosmic_weight(spec.font, spec.weight).0 as u8 / 4);
        if let Some(height) = self.metrics.get(&key) {
            return *height;
        }
        let weight = cosmic_weight(spec.font, spec.weight);
        let primary = self.fonts.db().query(&cosmic_text::fontdb::Query {
            families: &[Family::Name(family_name(spec.font))],
            weight,
            ..Default::default()
        });
        if !self.fallback_loaded
            && primary
                .and_then(|id| self.fonts.db().face(id))
                .is_none_or(|face| face.weight != weight)
        {
            load_fallback(&mut self.fonts);
            self.fallback_loaded = true;
        }
        let families = [Family::Name(family_name(spec.font)), Family::SansSerif];
        let id = self.fonts.db().query(&cosmic_text::fontdb::Query {
            families: &families,
            weight,
            ..Default::default()
        });
        let height = id.and_then(|id| self.fonts.get_font(id, weight)).map_or(
            spec.size.ceil().max(1.0),
            |font| {
                let m = font.metrics();
                // Pango pixel extents round ascent and descent separately. Rounding
                // their sum loses a pixel at sizes such as Ubuntu 18.2px.
                ((m.ascent * spec.size / m.units_per_em as f32).ceil()
                    + (-m.descent * spec.size / m.units_per_em as f32).ceil()
                    + (m.leading.max(0.0) * spec.size / m.units_per_em as f32).ceil())
                .max(1.0)
            },
        );
        self.metrics.insert(key, height);
        height
    }

    fn key(spec: &TextSpec, max_w: Option<f32>, mut text: String) -> TextKey {
        text.clear();
        text.push_str(spec.text);
        TextKey {
            text,
            font: font_id(spec.font),
            size: spec.size.to_bits(),
            weight: (cosmic_weight(spec.font, spec.weight).0 / 4) as u8,
            wrap: spec.wrap,
            ellipsize: spec.ellipsize as u8,
            max_w: max_w.map(|w| (w.max(0.0) * 4.0).floor() as u32),
        }
    }

    fn shape(&mut self, spec: &TextSpec, max_w: Option<f32>) -> &mut Shaped {
        self.lookup = Self::key(spec, max_w, std::mem::take(&mut self.lookup.text));
        /// Shaped at the least each time.
        const LEAST: u32 = 6;
        let frame = self.frame;
        let height = self.line_height(spec);
        if let Some((until, made)) = self.until.as_mut().filter(|_| !self.cache.contains_key(&self.lookup)) {
            if *made >= LEAST && std::time::Instant::now() > *until {
                let nothing = || Shaped { w: 0.0, h: height, buffer: Buffer::new_empty(Metrics::new(spec.size, height)), own: None, ink: (0, 0, 0, 0), pixmaps: Vec::new(), halo: None, used: frame };
                return self.short.get_or_insert_with(|| Box::new(nothing()));
            }
            *made += 1;
        }
        #[cfg(test)]
        {
            self.shaped += usize::from(!self.cache.contains_key(&self.lookup));
        }
        let fonts = &mut self.fonts;
        let swash = &mut self.swash;
        let fallback_loaded = &mut self.fallback_loaded;
        let entry = if self.cache.contains_key(&self.lookup) {
            self.cache.get_mut(&self.lookup).expect("cached shape")
        } else {
            self.cache
                .entry(self.lookup.clone())
                .or_insert_with_key(|key| {
                    let metrics = Metrics::new(spec.size, height);
                    let mut buffer = Buffer::new_empty(metrics);
                    // As wide as a glyph of the font: they all have the same box.
                    let w = spec.size.ceil();
                    if let own @ Some(_) = super::icons::raster(spec.text, spec.size, (w, height)) {
                        return Shaped { w, h: height, buffer, own, ink: (0, 0, w as i32, height.ceil() as i32), pixmaps: Vec::new(), halo: None, used: frame };
                    }
                    buffer.set_wrap(if spec.wrap {
                        Wrap::WordOrGlyph
                    } else {
                        Wrap::None
                    });
                    buffer.set_ellipsize(match spec.ellipsize {
                        Ellipsize::None => cosmic_text::Ellipsize::None,
                        Ellipsize::End => {
                            cosmic_text::Ellipsize::End(EllipsizeHeightLimit::Lines(1))
                        }
                        Ellipsize::Middle => {
                            cosmic_text::Ellipsize::Middle(EllipsizeHeightLimit::Lines(1))
                        }
                        // `cut_lines`: this limit counts per paragraph.
                        Ellipsize::EndSecondLine | Ellipsize::EndThirdLine => cosmic_text::Ellipsize::None,
                    });
                    buffer.set_size(key.max_w.map(|w| w as f32 / 4.0), None);
                    let attrs = Attrs::new()
                        .family(Family::Name(family_name(spec.font)))
                        .weight(cosmic_weight(spec.font, spec.weight));
                    buffer.set_text(spec.text, &attrs, Shaping::Advanced, None);
                    buffer.shape_until_scroll(fonts, false);
                    if !*fallback_loaded
                        && buffer
                            .layout_runs()
                            .any(|run| run.glyphs.iter().any(|g| g.glyph_id == 0))
                    {
                        // Missing primary glyph: discover the system fallback once, then
                        // reshape with the same family/attributes and normal fallback order.
                        load_fallback(fonts);
                        *fallback_loaded = true;
                        buffer.set_text(spec.text, &attrs, Shaping::Advanced, None);
                        buffer.shape_until_scroll(fonts, false);
                    }
                    match spec.ellipsize {
                        Ellipsize::EndSecondLine => cut_lines(&mut buffer, spec.text, &attrs, fonts, 2),
                        Ellipsize::EndThirdLine => cut_lines(&mut buffer, spec.text, &attrs, fonts, 3),
                        _ => {}
                    }
                    let mut w: f32 = 0.0;
                    let mut lines = 0;
                    for run in buffer.layout_runs() {
                        w = w.max(run.line_w);
                        lines += 1;
                    }
                    let h = lines.max(1) as f32 * metrics.line_height;
                    let mut ink = (0, 0, w.ceil() as i32, h.ceil() as i32);
                    for run in buffer.layout_runs() {
                        for glyph in run.glyphs {
                            let phys = glyph.physical((0.0, run.line_y.ceil()), 1.0);
                            if let Some(img) = swash.get_image(fonts, phys.cache_key) {
                                let x = phys.x + img.placement.left;
                                let y = phys.y - img.placement.top;
                                ink.0 = ink.0.min(x);
                                ink.1 = ink.1.min(y);
                                ink.2 = ink.2.max(x + img.placement.width as i32);
                                ink.3 = ink.3.max(y + img.placement.height as i32);
                            }
                        }
                    }
                    Shaped {
                        w: w.ceil(),
                        h,
                        buffer,
                        own: None,
                        ink,
                        pixmaps: Vec::new(),
                        halo: None,
                        used: frame,
                    }
                })
        };
        entry.used = frame;
        entry
    }

    /// Key width actually used for `max_w`: text that fits unconstrained
    /// shares the unconstrained entry.
    fn resolve_max(&mut self, spec: &TextSpec, max_w: Option<f32>) -> Option<f32> {
        let max_w = max_w.filter(|w| w.is_finite())?;
        if !spec.wrap && spec.ellipsize == Ellipsize::None {
            return None;
        }
        let natural = self.shape(spec, None).w;
        if natural <= max_w + SLACK {
            None
        } else {
            Some(max_w)
        }
    }

    /// Size of the text laid out within `max_w` (wrap/ellipsize only).
    pub fn measure(&mut self, spec: &TextSpec, max_w: Option<f32>) -> (f32, f32) {
        let spec = &spec.capped();
        if spec.text.is_empty() {
            return (0.0, self.line_height(spec));
        }
        let m = self.resolve_max(spec, max_w);
        let s = self.shape(spec, m);
        (s.w, s.h)
    }

    /// Largest ink overhang beyond the logical box, for damage/opacity layers.
    pub fn overhang(&mut self, spec: &TextSpec, max_w: Option<f32>) -> f32 {
        let spec = &spec.capped();
        let m = self.resolve_max(spec, max_w);
        let s = self.shape(spec, m);
        let w = max_w.filter(|w| s.w - w <= SLACK).map_or(s.w, |w| s.w.min(w));
        (-(s.ink.0 as f32))
            .max(-(s.ink.1 as f32))
            .max(s.ink.2 as f32 - w)
            .max(s.ink.3 as f32 - s.h)
            .max(0.0)
    }

    /// Rendered text with its origin relative to the advance box.
    pub fn pixmap(
        &mut self,
        spec: &TextSpec,
        max_w: Option<f32>,
        color: Color,
        blur: f32,
    ) -> Option<&Raster> {
        let spec = &spec.capped();
        if spec.text.is_empty() {
            return None;
        }
        let m = self.resolve_max(spec, max_w);
        let ck = (color, blur.max(0.0).round() as u32);
        self.shape(spec, m);
        let fonts = &mut self.fonts;
        let swash = &mut self.swash;
        let s = self.cache.get_mut(&self.lookup)?;
        if let Some(i) = s.pixmaps.iter().position(|(k, _)| *k == ck) {
            return Some(&s.pixmaps[i].1);
        }
        let extra = ck.1 as i32 * 2;
        let pad = PAD + extra;
        let (left, top, right, bottom) = s.ink;
        let (origin_x, origin_y) = (left - pad, top - pad);
        // (A thousand lines nobody sees are cut off.)
        let pw = (right - left + 2 * pad).clamp(1, 1 << 14) as u32;
        let ph = (bottom - top + 2 * pad).clamp(1, 1 << 12) as u32;
        let mut pm = Pixmap::new(pw, ph)?;
        let data = pm.data_mut();
        for run in s.buffer.layout_runs() {
            for glyph in run.glyphs {
                let phys = glyph.physical((0.0, run.line_y.ceil()), 1.0);
                let Some(img) = swash.get_image(fonts, phys.cache_key) else {
                    continue;
                };
                let gx = phys.x + img.placement.left - origin_x;
                let gy = phys.y - img.placement.top - origin_y;
                blend(data, (pw as i32, ph as i32), img, gx, gy, color);
            }
        }
        if let Some(img) = &s.own {
            blend(pm.data_mut(), (pw as i32, ph as i32), img, -origin_x, -origin_y, color);
        }
        if ck.1 > 0 {
            super::paint::blur(&mut pm, ck.1 as f32);
        }
        // A color that is being chosen goes through hundreds of them.
        if s.pixmaps.len() >= COLORS {
            s.pixmaps.remove(0);
        }
        s.pixmaps.push((
            ck,
            Raster {
                pixmap: pm,
                x: origin_x,
                y: origin_y,
            },
        ));
        s.pixmaps.last().map(|(_, p)| p)
    }

    /// The shade under a text on glass, that is of any color.
    pub fn halo(&mut self, spec: &TextSpec, max_w: Option<f32>, color: Color) -> Option<&super::glass::Halo> {
        let spec = &spec.capped();
        if spec.text.is_empty() {
            return None;
        }
        let m = self.resolve_max(spec, max_w);
        if self.shape(spec, m).halo.is_none() {
            let own = self.pixmap(spec, max_w, Color { a: 255, ..color }, 0.0)?;
            let halo = super::glass::Halo::of(&own.pixmap, (own.x, own.y), spec.size);
            self.cache.get_mut(&self.lookup)?.halo = Some(halo);
        }
        self.cache.get(&self.lookup)?.halo.as_ref()
    }

    /// `pixmap` of one of `icons` while it moves.
    pub fn moved(&mut self, moves: &super::icon_motion::Moves, at: &[f32], spec: &TextSpec, color: Color, blur: f32) -> Option<&Raster> {
        /// The held ones of a window, with their shadows.
        const MOST: usize = 16;
        let (w, h) = self.measure(spec, None);
        let ck = (color, blur.max(0.0).round() as u32);
        let key: Moved = (moves, [spec.size, w, h].map(f32::to_bits), at.iter().map(|v| v.to_bits()).collect(), ck);
        if let Some(i) = self.moved.iter().position(|(k, _)| *k == key) {
            return Some(&self.moved[i].1);
        }
        let img = moves.raster(at, spec.size, (w, h))?;
        let pad = PAD + ck.1 as i32 * 2;
        let size = (img.placement.width as i32 + 2 * pad, img.placement.height as i32 + 2 * pad);
        let mut pm = Pixmap::new(size.0 as u32, size.1 as u32)?;
        blend(pm.data_mut(), size, &img, pad, pad, color);
        if ck.1 > 0 {
            super::paint::blur(&mut pm, ck.1 as f32);
        }
        if self.moved.len() >= MOST {
            self.moved.remove(0);
        }
        self.moved.push((key, Raster { pixmap: pm, x: -pad, y: -pad }));
        self.moved.last().map(|(_, r)| r)
    }

    /// X offset of the char boundary `char_idx` (single line).
    pub fn cursor_x(&mut self, spec: &TextSpec, char_idx: usize) -> f32 {
        let spec = &spec.capped();
        let byte = spec
            .text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(spec.text.len());
        if spec.text.is_empty() {
            return 0.0;
        }
        let s = self.shape(spec, None);
        let mut last = 0.0;
        for run in s.buffer.layout_runs() {
            for g in run.glyphs {
                if g.start >= byte {
                    return g.x;
                }
                last = g.x + g.w;
            }
        }
        last
    }

    /// Retain text and Swash across window closes; evict cold layouts per frame.
    pub fn end_frame(&mut self) {
        /// Texts kept: the ones of a few pages of Ajustes, which come back
        /// while somebody types in its search, and what the views measured of them.
        const KEPT: usize = 2048;
        /// Past that, the ones that were not in the last frames go.
        const WARM: u64 = 240;
        self.frame += 1;
        self.evict(KEPT, WARM);
    }

    /// The end of something measured on its own. A view measures many, one
    /// after the other: taken for frames, they threw out the texts of each
    /// other and all of them were shaped again.
    pub fn measured(&mut self) {
        const MANY: u64 = 1024;
        if self.lent {
            return;
        }
        self.frame += 1;
        if self.frame % MANY == 0 {
            self.evict(2 * MANY as usize, MANY);
        }
    }

    fn evict(&mut self, kept: usize, warm: u64) {
        let before = self.cache.len();
        if before > kept {
            let f = self.frame;
            self.cache.retain(|_, s| f - s.used < warm);
            if self.cache.len() != before {
                let keys: std::collections::HashSet<_> = self
                    .cache
                    .values()
                    .flat_map(|s| {
                        s.buffer.layout_runs().flat_map(|run| {
                            run.glyphs
                                .iter()
                                .map(move |g| g.physical((0.0, run.line_y.ceil()), 1.0).cache_key)
                        })
                    })
                    .collect();
                self.swash.image_cache.retain(|key, _| keys.contains(key));
                self.swash
                    .outline_command_cache
                    .retain(|key, _| keys.contains(key));
            }
        }
    }
}

/// Leave the first `max` lines of a shaped text, the last one ending in
/// "…" when there was more.
fn cut_lines(buffer: &mut Buffer, text: &str, attrs: &Attrs, fonts: &mut FontSystem, max: usize) {
    let end = {
        let mut runs = buffer.layout_runs();
        let Some(last) = runs.nth(max - 1) else { return };
        if runs.next().is_none() {
            return;
        }
        let before: usize = buffer.lines[..last.line_i].iter().map(|l| l.text().len() + l.ending().as_str().len()).sum();
        before + last.glyphs.iter().map(|g| g.end).max().unwrap_or(0)
    };
    let mut kept = text.get(..end).unwrap_or(text);
    loop {
        let cut = format!("{}…", kept.trim_end());
        buffer.set_text(&cut, attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        if kept.is_empty() || buffer.layout_runs().count() <= max {
            return;
        }
        // No room for the "…": one word less, or a letter of a long one.
        let word = kept.trim_end().rfind(char::is_whitespace);
        let letter = kept.char_indices().next_back().map_or(0, |(i, _)| i);
        kept = &kept[..word.filter(|i| kept.len() - i < 24).unwrap_or(letter)];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(text: &str) -> TextSpec<'_> {
        TextSpec {
            text,
            font: Font::Sans,
            size: 28.0,
            weight: FontWeight::Normal,
            wrap: false,
            ellipsize: Ellipsize::None,
        }
    }

    /// Reading them takes a dozen frames, and shaping is slower from then on.
    #[test]
    fn a_bold_icon_reads_no_other_fonts() {
        let mut text = TextEngine::new();
        let has = |t: &TextEngine, f: Font| t.fonts.db().faces().any(|face| face.families.iter().any(|(n, _)| n == family_name(f)));
        if !has(&text, Font::Phosphor) {
            return;
        }
        for font in [Font::Phosphor, Font::Icons, Font::Numerals] {
            for weight in [FontWeight::Normal, FontWeight::Medium, FontWeight::Bold] {
                text.line_height(&TextSpec { text: "", font, size: 16.0, weight, wrap: false, ellipsize: Ellipsize::None });
                assert!(!text.fallback_loaded, "{font:?} {weight:?}");
            }
        }
    }

    #[test]
    fn medium_picks_the_500_face() {
        let engine = TextEngine::new();
        let id = engine
            .fonts
            .db()
            .query(&cosmic_text::fontdb::Query {
                families: &[Family::Name(family_name(Font::Sans))],
                weight: cosmic_weight(Font::Sans, FontWeight::Medium),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(engine.fonts.db().face(id).unwrap().weight, Weight::MEDIUM);
    }

    #[test]
    fn a_long_text_keeps_its_lines_and_says_there_was_more() {
        let mut engine = TextEngine::new();
        let mut cut = |text: &str, ellipsize: Ellipsize| -> Vec<String> {
            let spec = TextSpec { wrap: true, ellipsize, ..spec(text) };
            let s = engine.shape(&spec, Some(300.0));
            s.buffer
                .layout_runs()
                .map(|r| r.text[r.glyphs.first().map_or(0, |g| g.start)..r.glyphs.last().map_or(0, |g| g.end)].to_owned())
                .collect()
        };
        assert_eq!(cut("uno\ndos\ntres", Ellipsize::EndSecondLine), ["uno", "dos…"]);
        let mut lines = |text: &str| cut(text, Ellipsize::EndThirdLine);
        let long = lines(&"palabra ".repeat(40));
        assert_eq!(long.len(), 3);
        assert!(long.iter().all(|l| l.starts_with("palabra")), "{long:?}");
        assert!(long[2].ends_with('…'), "{long:?}");
        // Its own lines count too.
        assert_eq!(lines("uno\ndos\ntres\ncuatro"), ["uno", "dos", "tres…"]);
        assert_eq!(lines("uno\ndos\ntres"), ["uno", "dos", "tres"]);
    }

    #[test]
    fn metrics_come_from_selected_face() {
        let mut engine = TextEngine::new();
        for font in [Font::Sans, Font::Mono] {
            for weight in [FontWeight::Normal, FontWeight::Bold] {
                let spec = TextSpec {
                    font,
                    weight,
                    ..spec("Clock")
                };
                let id = engine
                    .fonts
                    .db()
                    .query(&cosmic_text::fontdb::Query {
                        families: &[Family::Name(family_name(font)), Family::SansSerif],
                        weight: if weight == FontWeight::Bold {
                            Weight::BOLD
                        } else {
                            Weight::NORMAL
                        },
                        ..Default::default()
                    })
                    .unwrap();
                let face = engine
                    .fonts
                    .get_font(
                        id,
                        if weight == FontWeight::Bold {
                            Weight::BOLD
                        } else {
                            Weight::NORMAL
                        },
                    )
                    .unwrap();
                let m = face.metrics();
                let scale = spec.size / m.units_per_em as f32;
                let expected = (m.ascent * scale).ceil()
                    + (-m.descent * scale).ceil()
                    + (m.leading.max(0.0) * scale).ceil();
                assert_eq!(engine.measure(&spec, None).1, expected);
                assert_eq!(
                    engine.measure(&TextSpec { text: "", ..spec }, None).1,
                    expected
                );
                assert_eq!(
                    engine
                        .measure(
                            &TextSpec {
                                text: "one\ntwo",
                                ..spec
                            },
                            None
                        )
                        .1,
                    expected * 2.0
                );
            }
        }
    }

    #[test]
    fn kali_ink_is_complete_without_changing_advance_or_cursor() {
        let mut engine = TextEngine::new();
        let spec = TextSpec {
            size: 18.2,
            weight: FontWeight::Bold,
            ..spec("\u{f327}")
        };
        let advance = engine.measure(&spec, None);
        let end = engine.cursor_x(&spec, 1);
        engine.shape(&spec, None);
        let shaped = engine
            .cache
            .get(&TextEngine::key(&spec, None, String::new()))
            .unwrap();
        let mut expected_alpha = 0u64;
        let mut right = 0;
        for run in shaped.buffer.layout_runs() {
            for glyph in run.glyphs {
                let phys = glyph.physical((0.0, run.line_y.ceil()), 1.0);
                let img = engine
                    .swash
                    .get_image(&mut engine.fonts, phys.cache_key)
                    .as_ref()
                    .unwrap();
                assert_eq!(img.content, SwashContent::Mask);
                expected_alpha += img.data.iter().map(|v| *v as u64).sum::<u64>();
                right = right.max(phys.x + img.placement.left + img.placement.width as i32);
            }
        }
        let raster = engine
            .pixmap(&spec, None, Color::hex(0xffffff), 0.0)
            .unwrap();
        assert!(raster.x + raster.pixmap.width() as i32 >= right + PAD);
        assert_eq!(
            raster
                .pixmap
                .pixels()
                .iter()
                .map(|p| p.alpha() as u64)
                .sum::<u64>(),
            expected_alpha
        );
        assert_eq!(engine.measure(&spec, None), advance);
        assert_eq!(engine.cursor_x(&spec, 1), end);
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    use std::{hint::black_box, time::Instant};
    #[test]
    fn bootstrap_only_contains_requested_families() {
        let fonts = primary_fonts();
        assert!(fonts
            .db()
            .faces()
            .all(|face| face.families.iter().any(|(name, _)| {
                name == family_name(Font::Numerals) || FAMILIES.iter().any(|&(f, p)| name == family_for(f, p))
            })));
    }
    #[test]
    fn demand_fallback_matches_system_fonts() {
        let mut full = TextEngine {
            fonts: FontSystem::new(),
            fallback_loaded: true,
            ..TextEngine::new()
        };
        let mut lazy = TextEngine::new();
        for text in [
            "Ubuntu · áéíóú 󰖟",
            "漢字 العربية हिन्दी 🙂",
            "Mononoki 0123456789",
        ] {
            for font in [Font::Sans, Font::Mono] {
                let spec = TextSpec {
                    text,
                    font,
                    size: 18.0,
                    weight: FontWeight::Normal,
                    wrap: false,
                    ellipsize: Ellipsize::None,
                };
                let a = full
                    .pixmap(&spec, None, Color::rgb(255, 255, 255), 0.0)
                    .unwrap();
                let b = lazy
                    .pixmap(&spec, None, Color::rgb(255, 255, 255), 0.0)
                    .unwrap();
                assert_eq!(
                    (a.x, a.y, a.pixmap.width(), a.pixmap.height()),
                    (b.x, b.y, b.pixmap.width(), b.pixmap.height()),
                    "{text}"
                );
                assert_eq!(a.pixmap.data(), b.pixmap.data(), "{text}");
            }
        }
        assert!(lazy.fallback_loaded);
    }
    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_font_startup() {
        black_box(FontSystem::new());
        black_box(primary_fonts());
        let t = Instant::now();
        for _ in 0..10 {
            black_box(FontSystem::new());
        }
        let old = t.elapsed();
        let t = Instant::now();
        for _ in 0..10 {
            black_box(primary_fonts());
        }
        let new = t.elapsed();
        println!(
            "font startup: system={old:?}, selected={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
    }
}
