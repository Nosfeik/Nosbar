//! The preview of the entry selected in the clipboard page, made ready off
//! the UI thread and let go when the page closes. The topic
//! `clipboard_view` only says that there is a new one: `shown` has it.

use super::content::{self, Kind, Tone};
use super::{find, view_of, write_private, Item, THUMB, VIEW};
use serde_json::json;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tiny_skia::Pixmap;

/// Columns of a line of code: what fits in the page's preview.
pub const COLUMNS: usize = 74;
const CODE_LINES: usize = 200;
const FILES: usize = 60;
/// Larger images among the files copied get an icon.
const MAX_FILE: u64 = 40 << 20;

/// The closing transition is over by then.
const CLOSED: Duration = Duration::from_millis(1500);

pub type Line = Vec<(Tone, String)>;

pub struct File {
    pub name: String,
    pub folder: String,
    /// None: it is not there any more.
    pub bytes: Option<u64>,
    pub dir: bool,
    pub picture: Option<Arc<Picture>>,
}

/// How the page shows a picture: the size of its place and the radius of its
/// corners in device pixels, and the two colors seen through it.
#[derive(Clone, Copy, PartialEq)]
pub struct Place {
    pub w: u32,
    pub h: u32,
    pub radius: f32,
    pub checkers: [tiny_skia::ColorU8; 2],
}

/// A picture, and how it looked in the last place one was painted: scaling
/// it takes longer than a frame, so the worker does it before showing it.
pub struct Picture {
    whole: Pixmap,
    ready: Option<(Place, Pixmap)>,
}

static LAST: Mutex<Option<Place>> = Mutex::new(None);

impl Picture {
    fn small(whole: Pixmap) -> Arc<Self> {
        Arc::new(Self { whole, ready: None })
    }
    fn large(whole: Pixmap) -> Arc<Self> {
        let place = *LAST.lock().unwrap_or_else(|e| e.into_inner());
        let ready = place.and_then(|p| Some((p, fill(&whole, p)?)));
        Arc::new(Self { whole, ready })
    }
    /// A thumbnail among others.
    pub fn paint_small(&self, place: Place) -> Option<Pixmap> {
        fill(&self.whole, place)
    }
    /// The one that takes the whole preview.
    pub fn paint(&self, place: Place) -> Option<Pixmap> {
        match &self.ready {
            Some((p, pm)) if *p == place => Some(pm.clone()),
            _ => {
                *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(place);
                fill(&self.whole, place)
            }
        }
    }
}

/// The picture whole and centered in its place, never blown up past its size.
fn fill(pic: &Pixmap, place: Place) -> Option<Pixmap> {
    let (pw, ph) = (pic.width() as f32, pic.height() as f32);
    let scale = (place.w as f32 / pw).min(place.h as f32 / ph).min(1.0);
    let (sw, sh) = ((pw * scale).round().max(1.0), (ph * scale).round().max(1.0));
    let mut small = Pixmap::new(sw as u32, sh as u32)?;
    if pic.pixels().iter().any(|p| p.alpha() < 255) {
        checkers(&mut small, place.checkers);
    }
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    small.draw_pixmap(0, 0, pic.as_ref(), &paint, tiny_skia::Transform::from_scale(sw / pw, sh / ph), None);
    round(&mut small, place.radius);
    let mut out = Pixmap::new(place.w, place.h)?;
    let at = |all: u32, own: u32| ((all - own.min(all)) / 2) as i32;
    let (x, y) = (at(place.w, small.width()), at(place.h, small.height()));
    out.draw_pixmap(x, y, small.as_ref(), &Default::default(), tiny_skia::Transform::identity(), None);
    Some(out)
}

/// Cut the corners.
pub fn round(pm: &mut Pixmap, radius: f32) {
    let path = crate::ui::rrect(pm.width() as f32, pm.height() as f32, radius);
    if let (Some(path), Some(mut mask)) = (path, tiny_skia::Mask::new(pm.width(), pm.height())) {
        mask.fill_path(&path, tiny_skia::FillRule::Winding, true, tiny_skia::Transform::identity());
        pm.apply_mask(&mask);
    }
}

/// What shows through something transparent.
pub fn checkers(pm: &mut Pixmap, colors: [tiny_skia::ColorU8; 2]) {
    const SIDE: usize = 10;
    let w = pm.width() as usize;
    for (i, p) in pm.pixels_mut().iter_mut().enumerate() {
        *p = colors[(i % w / SIDE + i / w / SIDE) % 2].premultiply();
    }
}

pub enum Body {
    Text(String),
    Code(Vec<Line>),
    Link { title: Option<String>, domain: String, url: String },
    Color([u8; 4]),
    Files(Vec<File>),
    Image(Option<Arc<Picture>>),
}

pub struct Detail {
    pub id: u64,
    /// Different for each one ever made.
    pub gen: u64,
    pub body: Body,
}

static SHOWN: Mutex<Option<Arc<Detail>>> = Mutex::new(None);

fn set(d: Option<Detail>) {
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = d.map(Arc::new);
}

pub fn shown() -> Option<Arc<Detail>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Prepare the preview of `id`, or let go of the last one. Any thread.
pub fn show(id: Option<u64>) {
    static ASK: OnceLock<Sender<Option<u64>>> = OnceLock::new();
    let ask = ASK.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || work(rx));
        tx
    });
    let _ = ask.send(id);
}

fn work(rx: Receiver<Option<u64>>) {
    let mut gen = 0;
    let mut closed = false;
    loop {
        let wait = if closed { CLOSED } else { Duration::MAX };
        let first = match rx.recv_timeout(wait) {
            Ok(id) => id,
            Err(RecvTimeoutError::Timeout) => {
                release();
                closed = false;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Going down the list fast, only the last one counts.
        let id = rx.try_iter().last().unwrap_or(first);
        closed = id.is_none();
        gen += 1;
        set(id.and_then(find).map(|item| Detail { id: item.id, gen, body: body(&item) }));
        if !closed {
            crate::bus::publish("clipboard_view", &json!({"id": id, "gen": gen}));
        }
    }
}

fn body(item: &Item) -> Body {
    match item.kind {
        Kind::Image => Body::Image(image(Path::new(&item.data)).map(Picture::large)),
        Kind::Color => content::color(&item.data).map_or_else(|| Body::Text(item.data.clone()), Body::Color),
        Kind::Link => {
            let url = item.data.trim();
            Body::Link {
                title: item.title.clone(),
                domain: content::domain(url).unwrap_or_default().into(),
                url: content::cut(url, 1, 1200),
            }
        }
        Kind::Files => files(&item.files()),
        Kind::Text | Kind::Code if content::looks_like_code(&item.data) => Body::Code(code(&item.data)),
        Kind::Text | Kind::Code => Body::Text(content::cut(item.data.trim_end(), 200, 2000)),
    }
}

/// Lines of `COLUMNS` characters, painted by pieces.
pub fn code(text: &str) -> Vec<Line> {
    let token = !text.trim().contains(char::is_whitespace);
    let mut out: Vec<Line> = Vec::new();
    for line in text.trim_end().lines() {
        let line = line.replace('\t', "    ");
        // More than fits below is never shown: no need to go through it.
        let head = &line[..line.floor_char_boundary(COLUMNS * CODE_LINES)];
        let parts = if token { vec![(Tone::Plain, head.to_string())] } else { content::highlight(head) };
        let (mut row, mut free) = (Line::new(), COLUMNS);
        for (tone, mut part) in parts {
            while !part.is_empty() {
                if free == 0 {
                    out.push(std::mem::take(&mut row));
                    free = COLUMNS;
                }
                let at = part.char_indices().nth(free).map_or(part.len(), |(i, _)| i);
                let rest = part.split_off(at);
                free -= part.chars().count();
                row.push((tone, part));
                part = rest;
            }
        }
        out.push(row);
        if out.len() >= CODE_LINES {
            out.truncate(CODE_LINES);
            out.push(vec![(Tone::Comment, "…".into())]);
            break;
        }
    }
    out
}

fn files(paths: &[String]) -> Body {
    // One picture alone is worth seeing whole.
    if let [one] = paths {
        if let Some(pic) = picture(Path::new(one)).and_then(|img| pixmap(fit(img, VIEW.0, VIEW.1))) {
            return Body::Image(Some(Picture::large(pic)));
        }
    }
    let home = crate::services::util::home().to_string_lossy().into_owned();
    let mut pictures = 0;
    let file = |p: &String| {
        let path = p.trim_end_matches('/');
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = folder.strip_prefix(&home).map_or(folder.to_string(), |rest| format!("~{rest}"));
        let meta = std::fs::metadata(p).ok();
        let picture = if pictures < 12 { picture(Path::new(p)).and_then(|img| pixmap(square(&img))) } else { None };
        pictures += usize::from(picture.is_some());
        File {
            name: if name.is_empty() { "/".into() } else { name.into() },
            folder: if folder.is_empty() { "/".into() } else { folder },
            bytes: meta.as_ref().map(|m| m.len()),
            dir: meta.is_some_and(|m| m.is_dir()),
            picture: picture.map(Picture::small),
        }
    };
    Body::Files(paths.iter().take(FILES).map(file).collect())
}

// ------------------------------------------------------------ pictures

fn decode(path: &Path) -> Option<image::DynamicImage> {
    if !crate::services::util::is_picture(path) {
        return None;
    }
    let mut r = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    r.limits(limits);
    r.decode().ok()
}

/// A local image file; None for anything else.
fn picture(path: &Path) -> Option<image::DynamicImage> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let image = [".png", ".jpg", ".jpeg"].iter().any(|e| name.ends_with(e));
    if !image || std::fs::metadata(path).ok().filter(|m| m.is_file())?.len() > MAX_FILE {
        return None;
    }
    decode(path)
}

/// The middle of an image, for a thumbnail.
fn square(img: &image::DynamicImage) -> image::DynamicImage {
    let side = img.width().min(img.height());
    fit(img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side), THUMB, THUMB)
}

fn fit(img: image::DynamicImage, w: u32, h: u32) -> image::DynamicImage {
    if img.width() > w || img.height() > h { img.thumbnail(w, h) } else { img }
}

fn pixmap(img: image::DynamicImage) -> Option<Pixmap> {
    let img = img.into_rgba8();
    let size = tiny_skia::IntSize::from_wh(img.width(), img.height())?;
    let mut data = img.into_raw();
    for p in data.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] < 255) {
        let a = u16::from(p[3]);
        p[..3].iter_mut().for_each(|c| *c = ((u16::from(*c) * a + 127) / 255) as u8);
    }
    Pixmap::from_vec(data, size)
}

/// Write the thumbnail of an image for its row and, when it is larger than
/// the preview, a copy of that size: the page never decodes the whole one.
pub fn shrink(path: &Path, thumb: &Path, view: &Path) {
    if let Some(img) = decode(path) {
        save(&square(&img), thumb);
        if img.width() > VIEW.0 || img.height() > VIEW.1 {
            save(&fit(img, VIEW.0, VIEW.1), view);
        }
    }
    release();
}

/// The memory of the pictures just dropped, back to the system.
fn release() {
    // SAFETY: only returns free pages of the allocator.
    unsafe { libc::malloc_trim(0) };
}

fn save(img: &image::DynamicImage, path: &Path) {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    let png = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    if img.write_with_encoder(png).is_ok() {
        let _ = write_private(path, &out);
    }
}

/// The preview of an image of the history.
fn image(path: &Path) -> Option<Pixmap> {
    let view = view_of(path);
    // Without it, it is small enough or was copied just now.
    let from = if view.exists() { &view } else { path };
    pixmap(fit(decode(from)?, VIEW.0, VIEW.1))
}

#[cfg(test)]
mod tests {
    use super::super::thumb_of;
    use super::*;

    #[test]
    fn code_wraps_without_losing_a_character() {
        let long = "a".repeat(COLUMNS * 2 + 5);
        let lines = code(&long);
        assert_eq!(lines.len(), 3);
        let text: String = lines.iter().flatten().map(|(_, s)| s.as_str()).collect();
        assert_eq!(text, long);
        let lines = code("fn a() {\n\n\treturn \"ñandú\";\n}\n");
        assert_eq!(lines.len(), 4);
        assert!(lines[1].is_empty());
        assert_eq!(lines[2].iter().map(|(_, s)| s.as_str()).collect::<String>(), "    return \"ñandú\";");
        assert_eq!(code(&"x = 1;\n".repeat(5000)).len(), CODE_LINES + 1);
    }

    #[test]
    fn a_large_image_leaves_its_two_copies() {
        let dir = std::env::temp_dir().join(format!("nosbar-clip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        image::RgbaImage::from_fn(2000, 500, |x, _| image::Rgba([(x / 8) as u8, 0, 0, 128])).save(&path).unwrap();
        shrink(&path, &thumb_of(&path), &view_of(&path));
        assert_eq!(image::image_dimensions(thumb_of(&path)).unwrap(), (THUMB, THUMB));
        assert_eq!(image::image_dimensions(view_of(&path)).unwrap(), (1280, 320));
        let pic = super::image(&path).unwrap();
        assert_eq!((pic.width(), pic.height()), (1280, 320));
        // Premultiplied, as tiny-skia wants it.
        assert!(pic.pixels().iter().all(|p| p.red() <= p.alpha()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
