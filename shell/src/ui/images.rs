//! Decoded and scaled images, SVGs and freedesktop icons, cached by
//! (path, size).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tiny_skia::{IntSize, Pixmap, Transform};

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct ImgKey {
    path: PathBuf,
    w: u32,
    h: u32,
    cover: bool,
    clip: Option<[u32; 10]>,
    /// image position in 1/1000
    pos: (u16, u16),
}

struct Entry {
    mtime: Option<SystemTime>,
    pixmap: Option<Pixmap>,
    used: u64,
}

/// Pixels of the biggest icon: more than that is a picture.
pub(super) const ICON: u32 = 128 * 128;

/// (mtime when read, intrinsic size)
type Dims = (Option<SystemTime>, Option<(u32, u32)>);

#[derive(Default)]
pub struct ImageCache {
    scaled: HashMap<ImgKey, Entry>,
    dims: HashMap<PathBuf, Dims>,
    icon_paths: HashMap<(String, u16), Option<PathBuf>>,
    theme: Option<Option<String>>,
    clock: u64,
    mtimes: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    epoch: u64,
    lookup: ImgKey,
    /// Decode big pictures on the side (`lazy`): what shows is still covered.
    pub lazy: bool,
    loader: std::sync::Arc<std::sync::Mutex<Loader>>,
}

/// Pictures on their way. Its threads last as long as there is work.
#[derive(Default)]
struct Loader {
    wanted: Vec<ImgKey>,
    /// Asked for and not taken yet.
    asked: Vec<ImgKey>,
    done: Vec<(ImgKey, Option<SystemTime>, Option<Pixmap>)>,
    threads: usize,
}

const LOADERS: usize = 3;

fn load_all(loader: &std::sync::Mutex<Loader>) {
    let lock = || loader.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let mut l = lock();
        let Some(k) = l.wanted.pop() else {
            l.threads -= 1;
            return;
        };
        drop(l);
        let at = mtime(&k.path);
        let part = |v: u16| f32::from(v) / 1000.0;
        let pixmap = render(&k.path, k.w, k.h, k.cover, (part(k.pos.0), part(k.pos.1)));
        lock().done.push((k, at, pixmap));
        crate::bus::wake_ui();
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn is_svg(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

fn load_svg(path: &Path) -> Option<resvg::usvg::Tree> {
    if !crate::services::util::is_picture(path) {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()
}

/// Straight RGBA8 → premultiplied pixmap.
fn pixmap_from_rgba(w: u32, h: u32, mut data: Vec<u8>) -> Option<Pixmap> {
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a < 255 {
            px[0] = (px[0] as u32 * a / 255) as u8;
            px[1] = (px[1] as u32 * a / 255) as u8;
            px[2] = (px[2] as u32 * a / 255) as u8;
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(w, h)?)
}

fn render(path: &Path, w: u32, h: u32, cover: bool, pos: (f32, f32)) -> Option<Pixmap> {
    if w == 0 || h == 0 || !crate::services::util::is_picture(path) {
        return None;
    }
    if is_svg(path) {
        let tree = load_svg(path)?;
        let size = tree.size();
        let (sw, sh) = (size.width(), size.height());
        let (sx, sy) = (w as f32 / sw, h as f32 / sh);
        let s = if cover { sx.max(sy) } else { sx.min(sy) };
        let tx = (w as f32 - sw * s) * pos.0;
        let ty = (h as f32 - sh * s) * pos.1;
        let mut pm = Pixmap::new(w, h)?;
        resvg::render(
            &tree,
            Transform::from_row(s, 0.0, 0.0, s, tx, ty),
            &mut pm.as_mut(),
        );
        return Some(pm);
    }
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let (iw, ih) = (img.width(), img.height());
    if iw == 0 || ih == 0 {
        return None;
    }
    let img = if cover {
        // Crop the source to the target aspect ratio at `pos`.
        let target = w as f64 / h as f64;
        let src = iw as f64 / ih as f64;
        let (cw, ch) = if src > target {
            (((ih as f64) * target).round() as u32, ih)
        } else {
            (iw, ((iw as f64) / target).round() as u32)
        };
        let (cw, ch) = (cw.clamp(1, iw), ch.clamp(1, ih));
        let x = ((iw - cw) as f32 * pos.0).round() as u32;
        let y = ((ih - ch) as f32 * pos.1).round() as u32;
        img.crop_imm(x.min(iw - cw), y.min(ih - ch), cw, ch)
    } else {
        img
    };
    let filter = if img.width() > w * 2 {
        image::imageops::FilterType::Triangle
    } else {
        image::imageops::FilterType::CatmullRom
    };
    let (tw, th) = if cover {
        (w, h)
    } else {
        // contain: keep aspect, fit inside w x h
        let s = (w as f64 / img.width() as f64).min(h as f64 / img.height() as f64);
        (
            ((img.width() as f64 * s).round() as u32).max(1),
            ((img.height() as f64 * s).round() as u32).max(1),
        )
    };
    let rgba = if (tw, th) == (img.width(), img.height()) {
        img.into_rgba8()
    } else {
        image::imageops::resize(&img.into_rgba8(), tw, th, filter)
    };
    pixmap_from_rgba(tw, th, rgba.into_raw())
}

/// Leaves of `img` what is in the round box `clip`: only its four corners are
/// looked at, not a mask as big as the picture. False: the box is not on whole
/// pixels.
fn round_off(img: &mut Pixmap, clip: super::layout::RectF, rad: super::element::Radius) -> bool {
    if [clip.x, clip.y, clip.w, clip.h].iter().any(|v| v.fract() != 0.0) || clip.w < 1.0 || clip.h < 1.0 {
        return false;
    }
    // The least box with the same corners: the rest of one is whole.
    let least = 2.0 * [rad.tl, rad.tr, rad.br, rad.bl].into_iter().fold(0.0, f32::max).ceil() + 3.0;
    let (w, h) = (clip.w.min(least), clip.h.min(least));
    let shape = super::paint::rrect(super::layout::RectF::new(0.0, 0.0, w, h), rad);
    let (Some(shape), Some(mut tile)) = (shape, tiny_skia::Mask::new(w as u32, h as u32)) else { return false };
    tile.fill_path(&shape, tiny_skia::FillRule::Winding, true, Transform::identity());
    let (tw, th) = (w as i32, h as i32);
    let (wider, taller) = (clip.w as i32 - tw, clip.h as i32 - th);
    let (x, y, wide) = (clip.x as i32, clip.y as i32, img.width() as i32);
    for (i, row) in img.data_mut().chunks_exact_mut(wide as usize * 4).enumerate() {
        let i = i as i32 - y;
        if i < 0 || i >= th + taller {
            row.fill(0);
            continue;
        }
        let px = row.as_chunks_mut::<4>().0;
        let at = |j: i32| (j + x).clamp(0, wide) as usize;
        px[..at(0)].fill([0; 4]);
        px[at(tw + wider)..].fill([0; 4]);
        let i = if i <= th / 2 { i } else { (i - taller).max(th / 2) };
        let line = &tile.data()[(i * tw) as usize..][..tw as usize];
        for (j, k) in line.iter().enumerate().filter(|(_, k)| **k < 255) {
            let j = j as i32 + if j as i32 > tw / 2 { wider } else { 0 } + x;
            if let Some(p) = usize::try_from(j).ok().and_then(|j| px.get_mut(j)) {
                // (As tiny-skia does.)
                *p = p.map(|v| ((u32::from(v) * u32::from(*k) + 255) >> 8) as u8);
            }
        }
    }
    true
}

impl ImageCache {
    fn mtime(&mut self, path: &Path) -> Option<SystemTime> {
        if let Some((value, epoch)) = self.mtimes.get_mut(path) {
            if *epoch != self.epoch {
                *value = mtime(path);
                *epoch = self.epoch;
            }
            return *value;
        }
        let value = mtime(path);
        self.mtimes.insert(path.to_owned(), (value, self.epoch));
        value
    }

    /// Intrinsic size of an image file (header only for rasters).
    pub fn dimensions(&mut self, path: &Path) -> Option<(u32, u32)> {
        let mt = self.mtime(path);
        if let Some((m, d)) = self.dims.get(path) {
            if *m == mt {
                return *d;
            }
        }
        let d = if is_svg(path) {
            load_svg(path).map(|t| {
                (
                    t.size().width().ceil() as u32,
                    t.size().height().ceil() as u32,
                )
            })
        } else {
            crate::services::util::is_picture(path).then(|| image::image_dimensions(path).ok()).flatten()
        };
        self.dims.insert(path.to_owned(), (mt, d));
        d
    }

    /// Some picture is still on its way.
    pub fn waiting(&self) -> bool {
        !self.loader.lock().unwrap_or_else(|e| e.into_inner()).asked.is_empty()
    }

    /// Ask for the picture of `lookup` and go on without it.
    fn ask(&self) {
        let mut l = self.loader.lock().unwrap_or_else(|e| e.into_inner());
        if l.asked.contains(&self.lookup) {
            return;
        }
        l.asked.push(self.lookup.clone());
        l.wanted.insert(0, self.lookup.clone());
        if l.threads < LOADERS {
            l.threads += 1;
            let loader = self.loader.clone();
            std::thread::spawn(move || load_all(&loader));
        }
    }

    /// It is going to be shown soon (`get`): decoded on the side.
    pub fn want(&mut self, path: &Path, w: u32, h: u32, cover: bool, pos: (f32, f32)) {
        self.look_up(path, w, h, cover, pos);
        let mt = self.mtime(path);
        if self.scaled.get(&self.lookup).is_none_or(|e| e.mtime != mt) {
            self.ask();
        }
    }

    fn look_up(&mut self, path: &Path, w: u32, h: u32, cover: bool, pos: (f32, f32)) {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 1000.0).round() as u16;
        self.lookup.path.clear();
        self.lookup.path.push(path);
        self.lookup.w = w;
        self.lookup.h = h;
        self.lookup.cover = cover;
        self.lookup.clip = None;
        self.lookup.pos = (q(pos.0), q(pos.1));
    }

    /// Take in what was decoded on the side. True: paint again.
    pub fn arrived(&mut self) -> bool {
        let mut l = self.loader.lock().unwrap_or_else(|e| e.into_inner());
        let done = std::mem::take(&mut l.done);
        l.asked.retain(|k| !done.iter().any(|d| d.0 == *k));
        drop(l);
        let any = !done.is_empty();
        for (key, mtime, pixmap) in done {
            self.scaled.insert(key, Entry { mtime, pixmap, used: self.clock });
        }
        any
    }

    /// Image scaled to `w`x`h` (cover) or fitted inside it (contain).
    pub fn get(
        &mut self,
        path: &Path,
        w: u32,
        h: u32,
        cover: bool,
        pos: (f32, f32),
    ) -> Option<&Pixmap> {
        self.look_up(path, w, h, cover, pos);
        let mt = self.mtime(path);
        self.clock += 1;
        let frame = self.clock;
        let stale = self.scaled.get(&self.lookup).is_none_or(|e| e.mtime != mt);
        if stale && self.lazy && w * h > ICON {
            self.ask();
            return self.scaled.get(&self.lookup)?.pixmap.as_ref();
        }
        if stale {
            let pixmap = render(path, w, h, cover, pos);
            self.scaled.insert(
                self.lookup.clone(),
                Entry {
                    mtime: mt,
                    pixmap,
                    used: frame,
                },
            );
        }
        let e = self.scaled.get_mut(&self.lookup)?;
        e.used = frame;
        e.pixmap.as_ref()
    }

    /// Cache the masked raster too; relative clip coordinates share entries
    /// across windows and keep subpixel antialiasing identical to blit_clipped.
    #[allow(clippy::too_many_arguments)] // Raster key includes content and rounded clipping geometry.
    pub fn clipped(
        &mut self,
        path: &Path,
        w: u32,
        h: u32,
        cover: bool,
        pos: (f32, f32),
        content: super::layout::RectF,
        clip: super::layout::RectF,
        rad: super::element::Radius,
    ) -> Option<(&Pixmap, f32, f32)> {
        let img = self.get(path, w, h, cover, pos)?;
        let x = content.x + ((content.w - img.width() as f32) * pos.0).round();
        let y = content.y + ((content.h - img.height() as f32) * pos.1).round();
        let relative =
            super::layout::RectF::new(clip.x - x.round(), clip.y - y.round(), clip.w, clip.h);
        if rad == super::element::Radius::default()
            && relative.x <= 0.0
            && relative.y <= 0.0
            && relative.right() >= img.width() as f32
            && relative.bottom() >= img.height() as f32
        {
            return self.get(path, w, h, cover, pos).map(|img| (img, x, y));
        }
        let clip_key = [
            relative.x.to_bits(),
            relative.y.to_bits(),
            clip.w.to_bits(),
            clip.h.to_bits(),
            rad.tl.to_bits(),
            rad.tr.to_bits(),
            rad.br.to_bits(),
            rad.bl.to_bits(),
            clip.x.to_bits(),
            clip.y.to_bits(),
        ];
        let mt = self.mtime(path);
        self.lookup.clip = Some(clip_key);
        if self.scaled.get(&self.lookup).is_none_or(|e| e.mtime != mt) {
            let key = self.lookup.clone();
            let mut img = self.get(path, w, h, cover, pos)?.clone();
            if !round_off(&mut img, relative, rad) {
                let mut mask = tiny_skia::Mask::new(img.width(), img.height())?;
                let shape = super::paint::rrect(clip, rad)?;
                mask.fill_path(
                    &shape,
                    tiny_skia::FillRule::Winding,
                    true,
                    Transform::from_translate(-x.round(), -y.round()),
                );
                img.apply_mask(&mask);
            }
            self.lookup = key;
            self.scaled.insert(
                self.lookup.clone(),
                Entry {
                    mtime: mt,
                    pixmap: Some(img),
                    used: self.clock,
                },
            );
        }
        self.clock += 1;
        let entry = self.scaled.get_mut(&self.lookup)?;
        entry.used = self.clock;
        entry.pixmap.as_ref().map(|img| (img, x, y))
    }

    fn theme(&mut self) -> Option<String> {
        self.theme
            .get_or_insert_with(|| {
                std::env::var("NOSBAR_ICON_THEME")
                    .ok()
                    .or_else(freedesktop_icons::default_theme_gtk)
            })
            .clone()
    }

    /// Resolve an icon name (or absolute path) to a file.
    pub fn icon_path(&mut self, name: &str, size: u16) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(PathBuf::from(name));
        }
        let k = (name.to_owned(), size);
        if let Some(p) = self.icon_paths.get(&k) {
            return p.clone();
        }
        let theme = self.theme();
        let mut found = None;
        if let Some(t) = theme.as_deref() {
            found = freedesktop_icons::lookup(name)
                .with_size(size)
                .with_theme(t)
                .find();
        }
        if found.is_none() {
            found = freedesktop_icons::lookup(name).with_size(size).find();
        }
        if found.is_none() {
            // /usr/share/pixmaps fallback (many .desktop files use it)
            for ext in ["png", "svg", "xpm"] {
                let p = PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}"));
                if ext != "xpm" && p.exists() {
                    found = Some(p);
                    break;
                }
            }
        }
        self.icon_paths.insert(k, found.clone());
        found
    }

    /// Byte-bounded LRU: closing a popup keeps useful decoded images warm.
    pub fn trim(&mut self) -> bool {
        const BUDGET: usize = 8 * 1024 * 1024;
        // Catalogues and missing icons also consume memory without a pixmap.
        // Bound these cheap-to-repopulate lookups, including negative entries.
        const METADATA_LIMIT: usize = 4096;
        let mut evicted = false;
        if self.dims.len() > METADATA_LIMIT {
            self.dims.clear();
            self.dims.shrink_to(METADATA_LIMIT);
            evicted = true;
        }
        if self.icon_paths.len() > METADATA_LIMIT {
            self.icon_paths.clear();
            self.icon_paths.shrink_to(METADATA_LIMIT);
            evicted = true;
        }
        let mut bytes: usize = self
            .scaled
            .values()
            .filter_map(|e| e.pixmap.as_ref())
            .map(|p| p.data().len())
            .sum();
        while bytes > BUDGET || self.scaled.len() > 1024 {
            let Some(key) = self
                .scaled
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(e) = self.scaled.remove(&key) {
                bytes -= e.pixmap.as_ref().map_or(0, |p| p.data().len());
                evicted = true;
            }
        }
        evicted
    }

    /// Drop what is not an icon.
    pub fn rest(&mut self) {
        self.scaled.retain(|k, _| k.w * k.h <= ICON);
        self.scaled.shrink_to_fit();
    }

    pub fn end_frame(&mut self) -> bool {
        self.epoch = self.epoch.wrapping_add(1);
        if self.mtimes.len() > 4096 {
            self.mtimes.clear();
        }
        self.trim()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    #[test]
    #[ignore = "VM metadata growth benchmark; run in release with --ignored --nocapture"]
    fn bench_vm_metadata() {
        let mut cache = ImageCache::default();
        for batch in 0..32 {
            for i in 0..1024 {
                let name = format!("missing-icon-{}", batch * 1024 + i);
                cache.dims.insert(PathBuf::from(&name), (None, None));
                cache.icon_paths.insert((name, 32), None);
            }
            cache.end_frame();
        }
        println!(
            "VM metadata retained: dims={}, icons={}",
            cache.dims.len(),
            cache.icon_paths.len()
        );
        println!(
            "{}",
            std::fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find(|l| l.starts_with("VmRSS:"))
                .unwrap()
        );
        black_box(cache);
    }

    #[test]
    fn a_picture_loses_its_corners_as_under_a_mask() {
        use crate::ui::{element::Radius, layout::RectF};
        let mut whole = Pixmap::new(180, 120).unwrap();
        for (i, p) in whole.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *p = [(i % 200) as u8, (i % 97) as u8, 31, 255 - (i % 3) as u8 * 20];
            p[0] = p[0].min(p[3]);
        }
        for (clip, rad) in [
            (RectF::new(0.0, 0.0, 180.0, 120.0), Radius::all(12.5)),
            (RectF::new(10.0, 4.0, 90.0, 60.0), Radius::all(30.0)),
            (RectF::new(-20.0, -8.0, 190.0, 200.0), Radius { tl: 40.0, tr: 9.0, br: 0.0, bl: 3.5 }),
            (RectF::new(100.0, 90.0, 200.0, 90.0), Radius::all(16.0)),
            (RectF::new(5.0, 5.0, 24.0, 24.0), Radius::all(12.0)),
        ] {
            let (mut a, mut b) = (whole.clone(), whole.clone());
            assert!(round_off(&mut a, clip, rad));
            let mut mask = tiny_skia::Mask::new(180, 120).unwrap();
            mask.fill_path(&crate::ui::paint::rrect(clip, rad).unwrap(), tiny_skia::FillRule::Winding, true, Transform::identity());
            b.apply_mask(&mask);
            let off = a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert_eq!(off, 0, "{clip:?} {rad:?}");
        }
        assert!(!round_off(&mut whole, RectF::new(0.5, 0.0, 20.0, 20.0), Radius::all(4.0)));
    }

    #[test]
    fn covered_pictures_arrive_later() {
        let file = std::env::temp_dir().join(format!("nosbar-lazy-{}.png", std::process::id()));
        Pixmap::new(300, 300).unwrap().save_png(&file).unwrap();
        let mut cache = ImageCache { lazy: true, ..Default::default() };
        let get = |c: &mut ImageCache, side| c.get(&file, side, side, true, (0.5, 0.5)).is_some();
        assert!(get(&mut cache, 48), "icons don't wait");
        assert!(!get(&mut cache, 200));
        assert!(!get(&mut cache, 200), "asked for only once");
        assert!(cache.waiting());
        let t = Instant::now();
        while !cache.arrived() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!cache.waiting() && get(&mut cache, 200));
        cache.lazy = false;
        assert!(get(&mut cache, 250), "what shows is decoded on the spot");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn byte_budget_evicts_least_recently_used() {
        let mut cache = ImageCache::default();
        for i in 0..3 {
            let key = ImgKey {
                path: PathBuf::from(i.to_string()),
                w: 1024,
                h: 1024,
                cover: false,
                pos: (0, 0),
                clip: None,
            };
            cache.scaled.insert(
                key,
                Entry {
                    mtime: None,
                    pixmap: Pixmap::new(1024, 1024),
                    used: if i == 0 { 99 } else { i },
                },
            );
        }
        assert!(cache.trim());
        assert_eq!(cache.scaled.len(), 2);
        assert!(cache.scaled.keys().any(|k| k.path == Path::new("0")));
        assert!(!cache.scaled.keys().any(|k| k.path == Path::new("1")));
        assert!(!cache.trim());
    }

    #[test]
    fn negative_metadata_is_bounded_and_can_be_loaded_again() {
        let mut cache = ImageCache::default();
        let path =
            std::env::temp_dir().join(format!("nosbar-dimensions-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(cache.dimensions(&path), None);
        for i in 0..4097 {
            cache
                .dims
                .insert(PathBuf::from(format!("missing-{i}")), (None, None));
            cache.icon_paths.insert((format!("missing-{i}"), 32), None);
        }
        assert!(cache.end_frame());
        assert!(cache.dims.len() <= 4096);
        assert!(cache.icon_paths.len() <= 4096);
        Pixmap::new(3, 5).unwrap().save_png(&path).unwrap();
        assert_eq!(cache.dimensions(&path), Some((3, 5)));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stat_is_shared_within_frame_and_invalidated_next_frame() {
        let path = std::env::temp_dir().join(format!("nosbar-mtime-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut cache = ImageCache::default();
        assert_eq!(cache.mtime(&path), None);
        std::fs::write(&path, b"image").unwrap();
        assert_eq!(cache.mtime(&path), None);
        cache.end_frame();
        assert!(cache.mtime(&path).is_some());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_image_cache() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers/drawn-1.jpg");
        let mut cache = ImageCache::default();
        let t = Instant::now();
        for _ in 0..30 {
            cache.scaled.clear(); // old close-window trim
            black_box(cache.get(&path, 700, 500, true, (0.5, 0.5)).unwrap());
            cache.end_frame();
        }
        let old = t.elapsed();
        let t = Instant::now();
        for _ in 0..30 {
            cache.trim();
            black_box(cache.get(&path, 700, 500, true, (0.5, 0.5)).unwrap());
            cache.end_frame();
        }
        let new = t.elapsed();
        println!(
            "image reopen: clear={old:?}, LRU={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
        let t = Instant::now();
        for _ in 0..10000 {
            black_box(mtime(black_box(&path)));
        }
        let old = t.elapsed();
        let t = Instant::now();
        for _ in 0..10000 {
            black_box(cache.mtime(black_box(&path)));
        }
        let new = t.elapsed();
        println!(
            "image stat/frame: stat={old:?}, cached={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
    }

    /// Icons, covers and pasted pictures come from other programs. (The
    /// long version: `DAMAGED=20000`.)
    #[test]
    fn a_damaged_picture_is_no_picture() {
        let n = std::env::var("DAMAGED").ok().and_then(|n| n.parse().ok()).unwrap_or(60);
        let dir = std::env::temp_dir().join(format!("nosbar-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pic = image::RgbaImage::from_fn(40, 30, |x, y| image::Rgba([x as u8 * 6, y as u8 * 8, 90, 255 - x as u8]));
        let as_file = |f: image::ImageFormat| {
            let mut out = std::io::Cursor::new(Vec::new());
            let img = image::DynamicImage::ImageRgba8(pic.clone());
            let img = if f == image::ImageFormat::Jpeg { img.into_rgb8().into() } else { img };
            img.write_to(&mut out, f).unwrap();
            out.into_inner()
        };
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 48 48" width="48">
            <defs><linearGradient id="a" x1="0" x2="1"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="rgba(1,2,3,.5)"/></linearGradient>
            <clipPath id="c"><circle cx="24" cy="24" r="20"/></clipPath><mask id="m"><rect width="48" height="48" fill="#fff"/></mask>
            <filter id="f"><feGaussianBlur stdDeviation="2"/><feOffset dx="1"/></filter></defs><style>.k{fill:url(#a);stroke:#123}</style>
            <g clip-path="url(#c)" mask="url(#m)" transform="rotate(10 24 24) scale(.9)"><path class="k" d="M4 4h40v40H4zM10 10a8 8 0 1 0 9-9q3 4 5 6t1-2z" stroke-dasharray="3 1"/>
            <use xlink:href="#p" filter="url(#f)"/></g><path id="p" d="M1 1L5 5c3 3 4 4 5 1z" opacity=".5"/></svg>"##;
        let kinds = [
            ("png", as_file(image::ImageFormat::Png)),
            ("jpg", as_file(image::ImageFormat::Jpeg)),
            ("webp", as_file(image::ImageFormat::WebP)),
            ("svg", svg.to_vec()),
        ];
        let mut r = crate::garbage::Rng::new(11);
        for (kind, bytes) in kinds {
            let path = dir.join(format!("x.{kind}"));
            std::fs::write(&path, &bytes).unwrap();
            assert!(render(&path, 24, 24, true, (0.5, 0.5)).is_some(), "{kind}");
            for i in 0..n {
                std::fs::write(&path, crate::garbage::damaged(&bytes, &mut r)).unwrap();
                let at = std::time::Instant::now();
                let _ = render(&path, 24, 24, i % 2 == 0, (0.5, 0.5));
                let _ = ImageCache::default().dimensions(&path);
                assert!(at.elapsed().as_secs() < 3, "{kind} {:?}", at.elapsed());
            }
        }
        // A pipe nobody writes to does not hold the bar.
        let pipe = dir.join("pipe.png");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: a valid path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(render(&pipe, 24, 24, true, (0.5, 0.5)).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
