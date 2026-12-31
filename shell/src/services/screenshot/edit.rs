//! The edited screenshot, drawn exactly like the old ImageMagick pipeline of
//! `i3/scripts/take_edit_copy.sh` (removed): the capture with rounded corners
//! and a soft black shadow on a #292929 frame, and the watermark (Nerd Font
//! icon + name in blue on a #171717 pill) in the frame's bottom margin. Every
//! size scales with the capture (`k`), so the frame and the watermark read the same
//! on a small region and on a full 2560x1600 screen.
//!
//! The ImageMagick quirks that decide the geometry are kept on purpose:
//! `label:` drops leading spaces and is `ceil(advance) + 1` wide and
//! `ceil(ascent) - floor(descent) + 1` tall; `-shadow 55xS` pads the shadow
//! by 2S on every side; its `roundrectangle 0,0 w-1,h-1 r,r` fills like a
//! rounded rect of radius r+1 over the whole pixel grid.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent};

pub const FRAME_BG: [u8; 3] = [0x29, 0x29, 0x29];
pub const PILL_BG: [u8; 3] = [0x17, 0x17, 0x17];
pub const PILL_FG: [u8; 3] = [0x51, 0xa4, 0xe7];
/// U+F446 (nf-oct-...): the icon before the name.
pub const WATERMARK_ICON: char = '\u{f446}';
/// The name of whoever uses it: their full one, or the one they log in with.
pub fn default_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        // SAFETY: a plain query; what it gives is copied before anyone asks again.
        let (login, full) = unsafe {
            let p = libc::getpwuid(libc::getuid());
            let text = |s: *const libc::c_char| if s.is_null() { String::new() } else { std::ffi::CStr::from_ptr(s).to_string_lossy().into_owned() };
            if p.is_null() { Default::default() } else { (text((*p).pw_name), text((*p).pw_gecos)) }
        };
        person(&login, &full)
    })
}
/// `full` is the GECOS field: the name, and after a comma the rest.
fn person(login: &str, full: &str) -> String {
    let full = full.split(',').next().unwrap_or("").trim();
    if !full.is_empty() {
        return full.to_owned();
    }
    let mut c = login.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
/// The width the frame is drawn for: it is still read in a page of ~700 px.
const REF_W: f64 = 800.0;
const SHADOW_OPACITY: f32 = 0.55;

/// Tightly packed 8-bit RGB.
#[derive(Clone, Debug, PartialEq)]
pub struct Rgb {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Rgb {
    pub fn new(w: u32, h: u32, fill: [u8; 3]) -> Self {
        let mut data = Vec::with_capacity(w as usize * h as usize * 3);
        for _ in 0..w as usize * h as usize {
            data.extend_from_slice(&fill);
        }
        Self { w, h, data }
    }
}

/// `k` of the script: max(w, 1.28 h, 800) / 800, printed with `%.4f`.
pub fn scale_k(w: u32, h: u32) -> f64 {
    let m = (w as f64).max(h as f64 * 1.28).max(REF_W);
    (m / REF_W * 10000.0).round() / 10000.0
}

/// `px n` of the script: n at the reference width, scaled and rounded.
pub fn px(n: f64, k: f64) -> u32 {
    (n * k + 0.5).floor() as u32
}

/// Every size of the edit for one capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub pad: u32,
    pub gap: u32,
    pub radius: u32,
    pub blur: u32,
    pub drop: u32,
    pub point: u32,
    pub border_x: u32,
    pub border_y: u32,
    pub pill_radius: u32,
}

impl Sizes {
    pub fn for_capture(w: u32, h: u32) -> Self {
        let k = scale_k(w, h);
        Self {
            pad: px(40.0, k),
            gap: px(20.0, k),
            radius: px(12.0, k),
            blur: px(12.0, k),
            drop: px(8.0, k),
            point: px(22.0, k),
            border_x: px(12.0, k),
            border_y: px(6.0, k),
            pill_radius: px(12.0, k),
        }
    }
}

/// Where everything goes on the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: u32,
    pub h: u32,
    pub shot: (i64, i64),
    pub shadow: (i64, i64),
    pub shadow_size: (u32, u32),
    pub pill: (i64, i64),
    pub pill_size: (u32, u32),
}

/// `label` is the size of the text image (before the pill's border).
pub fn layout(w: u32, h: u32, label: (u32, u32), s: &Sizes) -> Layout {
    let (lw, lh) = (label.0 + 2 * s.border_x, label.1 + 2 * s.border_y);
    let (sw, sh) = (w + 4 * s.blur, h + 4 * s.blur);
    // The frame grows to fit the watermark under a narrow selection.
    let inner = w.max(lw);
    let cw = inner + 2 * s.pad;
    let ch = s.pad + h + s.gap + lh + s.pad;
    let x = ((cw - w) / 2) as i64;
    let pad = s.pad as i64;
    Layout {
        w: cw,
        h: ch,
        shot: (x, pad),
        shadow: (
            x - ((sw - w) / 2) as i64,
            pad - ((sh - h) / 2) as i64 + s.drop as i64,
        ),
        shadow_size: (sw, sh),
        pill: (((cw - lw) / 2) as i64, pad + h as i64 + s.gap as i64),
        pill_size: (lw, lh),
    }
}

/// Size of ImageMagick's `label:` for a line `advance` px wide.
pub fn label_size(advance: f32, ascent: f32, descent: f32) -> (u32, u32) {
    (
        advance.ceil() as u32 + 1,
        (ascent.ceil() - descent.floor()) as u32 + 1,
    )
}

/// The watermark text as the script builds it: `" <icon>  <name> "`.
pub fn watermark_text(name: &str) -> String {
    format!(" {WATERMARK_ICON}  {name} ")
}

// ------------------------------------------------------------ masks

/// Coverage table of one corner of a rounded rectangle of radius `r`
/// (`(r+1)` px square, row-major, top-left corner). Pixels outside the table
/// are fully covered.
fn corner_table(r: u32) -> Vec<f32> {
    // ImageMagick's roundrectangle 0,0 w-1,h-1 r,r fills a radius r+1 arc
    // over the pixel grid (fitted against its output, see the module doc).
    let rr = r as f32 + 1.0;
    let n = r as usize + 1;
    const S: usize = 8;
    let mut t = vec![1.0; n * n];
    for y in 0..n {
        for x in 0..n {
            let mut c = 0;
            for j in 0..S {
                for i in 0..S {
                    let sx = x as f32 + (i as f32 + 0.5) / S as f32;
                    let sy = y as f32 + (j as f32 + 0.5) / S as f32;
                    let (dx, dy) = ((rr - sx).max(0.0), (rr - sy).max(0.0));
                    if dx * dx + dy * dy <= rr * rr {
                        c += 1;
                    }
                }
            }
            t[y * n + x] = c as f32 / (S * S) as f32;
        }
    }
    t
}

/// Coverage of pixel (x, y) in a `w`x`h` rounded rectangle of radius `r`.
pub struct RoundMask {
    w: u32,
    h: u32,
    n: u32,
    table: Vec<f32>,
}

impl RoundMask {
    pub fn new(w: u32, h: u32, r: u32) -> Self {
        // A radius larger than half the side would overlap the corners.
        let r = r.min(w.saturating_sub(1) / 2).min(h.saturating_sub(1) / 2);
        Self {
            w,
            h,
            n: r + 1,
            table: corner_table(r),
        }
    }

    pub fn at(&self, x: u32, y: u32) -> f32 {
        let cx = if x < self.n {
            x
        } else if x >= self.w - self.n {
            self.w - 1 - x
        } else {
            return 1.0;
        };
        let cy = if y < self.n {
            y
        } else if y >= self.h - self.n {
            self.h - 1 - y
        } else {
            return 1.0;
        };
        self.table[(cy * self.n + cx) as usize]
    }

    /// True if row `y` is fully covered between the corners' columns.
    fn row_is_plain(&self, y: u32) -> bool {
        y >= self.n && y < self.h - self.n
    }
}

// ------------------------------------------------------------ blur

fn kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.5).ceil().max(1.0) as i32;
    let mut k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    k
}

/// Separable Gaussian blur of a `w`x`h` single-channel buffer, zeros
/// outside. Identical neighbouring rows are computed once, which makes the
/// big flat middle of a screenshot's shadow nearly free.
pub fn gaussian_blur(buf: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let k = kernel(sigma);
    let r = (k.len() / 2) as isize;
    // Horizontal pass.
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        let row = &buf[y * w..(y + 1) * w];
        if y > 0 && row == &buf[(y - 1) * w..y * w] {
            let (prev, cur) = tmp.split_at_mut(y * w);
            cur[..w].copy_from_slice(&prev[(y - 1) * w..]);
            continue;
        }
        let Some(first) = row.iter().position(|v| *v != 0.0) else {
            continue;
        };
        let last = row.iter().rposition(|v| *v != 0.0).unwrap_or(first);
        let out = &mut tmp[y * w..(y + 1) * w];
        let lo = (first as isize - r).max(0) as usize;
        let hi = ((last as isize + r) as usize).min(w - 1);
        for (x, o) in out.iter_mut().enumerate().take(hi + 1).skip(lo) {
            let mut acc = 0.0;
            for (i, kv) in k.iter().enumerate() {
                let sx = x as isize + i as isize - r;
                if sx >= 0 && (sx as usize) < w {
                    acc += kv * row[sx as usize];
                }
            }
            *o = acc;
        }
    }
    // Vertical pass, row by row (cache friendly). Row y equals row y-1
    // when every input row it reads equals its predecessor.
    let mut same = vec![false; h];
    for y in 1..h {
        same[y] = tmp[y * w..(y + 1) * w] == tmp[(y - 1) * w..y * w];
    }
    // run[y]: number of consecutive `same` rows ending at y.
    let mut run = vec![0usize; h];
    for y in 1..h {
        run[y] = if same[y] { run[y - 1] + 1 } else { 0 };
    }
    for y in 0..h {
        let top = y as isize - r;
        let bottom = y as isize + r;
        if y > 0 && top >= 1 && (bottom as usize) < h && run[bottom as usize] as isize >= bottom - (top - 1)
        {
            let (prev, cur) = buf.split_at_mut(y * w);
            cur[..w].copy_from_slice(&prev[(y - 1) * w..]);
            continue;
        }
        let out = &mut buf[y * w..(y + 1) * w];
        out.iter_mut().for_each(|v| *v = 0.0);
        for (i, kv) in k.iter().enumerate() {
            let sy = y as isize + i as isize - r;
            if sy < 0 || sy as usize >= h {
                continue;
            }
            let src = &tmp[sy as usize * w..(sy as usize + 1) * w];
            for (o, s) in out.iter_mut().zip(src) {
                *o += kv * s;
            }
        }
    }
}

// ------------------------------------------------------------ text

struct Font {
    system: FontSystem,
    swash: SwashCache,
    family: String,
    /// hhea ascent/descent (descent negative) per em.
    ascent: f32,
    descent: f32,
}

static FONT: Mutex<Option<Option<Font>>> = Mutex::new(None);

/// HackNerdFont-Regular.ttf in the usual font folders, else fontconfig.
fn find_font() -> Option<PathBuf> {
    let home = crate::services::util::home();
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let mut stack = vec![
        data.join("fonts"),
        home.join(".fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        PathBuf::from("/usr/share/fonts"),
    ];
    stack.reverse();
    let mut seen = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        let Ok(real) = std::fs::canonicalize(&dir) else {
            continue;
        };
        if !seen.insert(real) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("HackNerdFont-Regular.ttf")
            {
                return Some(path);
            }
        }
    }
    let out = crate::services::util::command("fc-match")
        .args(["-f", "%{file}", "Hack Nerd Font:style=Regular"])
        .output()
        .ok()?;
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    path.is_file().then_some(path)
}

/// hhea ascender/descender over unitsPerEm (what FreeType reports).
fn vertical_metrics(data: &[u8]) -> Option<(f32, f32)> {
    let be16 = |o: usize| -> Option<u16> { Some(u16::from_be_bytes([*data.get(o)?, *data.get(o + 1)?])) };
    let be32 = |o: usize| -> Option<u32> {
        Some(u32::from_be_bytes([*data.get(o)?, *data.get(o + 1)?, *data.get(o + 2)?, *data.get(o + 3)?]))
    };
    let tables = be16(4)? as usize;
    let mut head = None;
    let mut hhea = None;
    for i in 0..tables {
        let rec = 12 + 16 * i;
        let tag = data.get(rec..rec + 4)?;
        let off = be32(rec + 8)? as usize;
        match tag {
            b"head" => head = Some(off),
            b"hhea" => hhea = Some(off),
            _ => {}
        }
    }
    let upem = be16(head? + 18)? as f32;
    let ascent = be16(hhea? + 4)? as i16 as f32;
    let descent = be16(hhea? + 6)? as i16 as f32;
    (upem > 0.0).then_some((ascent / upem, descent / upem))
}

fn load_font() -> Option<Font> {
    let path = find_font()?;
    let data = std::fs::read(&path).ok()?;
    let (ascent, descent) = vertical_metrics(&data)?;
    let mut db = cosmic_text::fontdb::Database::new();
    db.load_font_data(data);
    let family = db.faces().next()?.families.first()?.0.clone();
    Some(Font {
        system: FontSystem::new_with_locale_and_db("en-US".into(), db),
        swash: SwashCache::new(),
        family,
        ascent,
        descent,
    })
}

/// The label image of `text` at `size` px: its size and coverage (0..1).
/// None if the font is missing.
pub struct Label {
    pub w: u32,
    pub h: u32,
    pub alpha: Vec<f32>,
}

pub fn render_label(text: &str, size: f32) -> Option<Label> {
    let mut guard = FONT.lock().unwrap_or_else(|e| e.into_inner());
    let font = guard.get_or_insert_with(load_font).as_mut()?;
    // label: drops leading spaces.
    let text = text.trim_start();
    let mut buffer = Buffer::new_empty(Metrics::new(size, size * 2.0));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::Name(&font.family));
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut font.system, false);
    let advance = buffer
        .layout_runs()
        .map(|run| run.line_w)
        .fold(0.0f32, f32::max);
    let (w, h) = label_size(advance, font.ascent * size, font.descent * size);
    let mut alpha = vec![0.0f32; w as usize * h as usize];
    let baseline = (font.ascent * size).ceil();
    let runs: Vec<_> = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter().map(|g| g.physical((0.0, baseline), 1.0)).collect::<Vec<_>>())
        .collect();
    for phys in runs {
        let Some(img) = font.swash.get_image(&mut font.system, phys.cache_key).as_ref() else {
            continue;
        };
        let gx = phys.x + img.placement.left;
        let gy = phys.y - img.placement.top;
        let (gw, gh) = (img.placement.width as i32, img.placement.height as i32);
        for yy in 0..gh {
            let py = gy + yy;
            if py < 0 || py >= h as i32 {
                continue;
            }
            for xx in 0..gw {
                let px_ = gx + xx;
                if px_ < 0 || px_ >= w as i32 {
                    continue;
                }
                let si = (yy * gw + xx) as usize;
                let a = match img.content {
                    SwashContent::Mask => img.data[si],
                    SwashContent::SubpixelMask => img.data[si * 4 + 1],
                    SwashContent::Color => img.data[si * 4 + 3],
                } as f32
                    / 255.0;
                let d = &mut alpha[py as usize * w as usize + px_ as usize];
                *d = 1.0 - (1.0 - *d) * (1.0 - a);
            }
        }
    }
    Some(Label { w, h, alpha })
}

// ------------------------------------------------------------ compose

fn over(dst: &mut [u8], src: [f32; 3], a: f32) {
    for c in 0..3 {
        let v = src[c] * a + dst[c] as f32 * (1.0 - a);
        dst[c] = v.round().clamp(0.0, 255.0) as u8;
    }
}

/// The edited image for a capture, with `name` after the icon, or without
/// the watermark when Ajustes turns it off.
pub fn compose(shot: &Rgb, name: &str) -> Rgb {
    compose_opts(shot, name, super::super::prefs::get().watermark_on)
}

pub fn compose_opts(shot: &Rgb, name: &str, watermark: bool) -> Rgb {
    let s = Sizes::for_capture(shot.w, shot.h);
    if !watermark {
        return compose_with(shot, &s, None, None);
    }
    let label = render_label(&watermark_text(name), s.point as f32);
    let label_wh = label.as_ref().map(|l| (l.w, l.h)).unwrap_or((0, 0));
    compose_with(shot, &s, label.as_ref(), Some(label_wh))
}

/// The frame without the watermark: the capture with `pad` all around.
pub fn bare_layout(w: u32, h: u32, s: &Sizes) -> Layout {
    let pad = s.pad as i64;
    let blur = 2 * s.blur as i64;
    Layout {
        w: w + 2 * s.pad,
        h: h + 2 * s.pad,
        shot: (pad, pad),
        shadow: (pad - blur, pad - blur + s.drop as i64),
        shadow_size: (w + 4 * s.blur, h + 4 * s.blur),
        pill: (0, 0),
        pill_size: (0, 0),
    }
}

/// `label_wh` None: no pill.
fn compose_with(shot: &Rgb, s: &Sizes, label: Option<&Label>, label_wh: Option<(u32, u32)>) -> Rgb {
    let l = match label_wh {
        Some(wh) => layout(shot.w, shot.h, wh, s),
        None => bare_layout(shot.w, shot.h, s),
    };
    let mut out = Rgb::new(l.w, l.h, FRAME_BG);
    let (cw, ch) = (l.w as i64, l.h as i64);
    let shot_mask = RoundMask::new(shot.w, shot.h, s.radius);

    // Shadow: the rounded shot's alpha at 55%, blurred, in black.
    let (sw, sh) = (l.shadow_size.0 as usize, l.shadow_size.1 as usize);
    let mut shadow = vec![0.0f32; sw * sh];
    let off = 2 * s.blur as usize;
    for y in 0..shot.h {
        let row = &mut shadow[(off + y as usize) * sw + off..][..shot.w as usize];
        if shot_mask.row_is_plain(y) {
            row.iter_mut().for_each(|v| *v = SHADOW_OPACITY);
        } else {
            for (x, v) in row.iter_mut().enumerate() {
                *v = SHADOW_OPACITY * shot_mask.at(x as u32, y);
            }
        }
    }
    gaussian_blur(&mut shadow, sw, sh, s.blur as f32);
    for y in 0..sh as i64 {
        let cy = l.shadow.1 + y;
        if cy < 0 || cy >= ch {
            continue;
        }
        for x in 0..sw as i64 {
            let cx = l.shadow.0 + x;
            if cx < 0 || cx >= cw {
                continue;
            }
            let a = shadow[y as usize * sw + x as usize];
            if a > 0.0 {
                let i = (cy * cw + cx) as usize * 3;
                over(&mut out.data[i..i + 3], [0.0; 3], a);
            }
        }
    }

    // The capture with rounded corners.
    for y in 0..shot.h {
        let cy = l.shot.1 + y as i64;
        let dst_row = (cy * cw + l.shot.0) as usize * 3;
        let src_row = y as usize * shot.w as usize * 3;
        let n = shot.w as usize * 3;
        out.data[dst_row..dst_row + n].copy_from_slice(&shot.data[src_row..src_row + n]);
        let fix = |x: u32, out: &mut Rgb| {
            let a = shot_mask.at(x, y);
            if a < 1.0 {
                let i = dst_row + x as usize * 3;
                let si = src_row + x as usize * 3;
                // Under the corner: what was there before (frame + shadow).
                out.data[i..i + 3].copy_from_slice(&under_shot(&shadow, &l, sw, cy, l.shot.0 + x as i64));
                let src = [
                    shot.data[si] as f32,
                    shot.data[si + 1] as f32,
                    shot.data[si + 2] as f32,
                ];
                over(&mut out.data[i..i + 3], src, a);
            }
        };
        if !shot_mask.row_is_plain(y) {
            for x in 0..shot.w {
                fix(x, &mut out);
            }
        }
    }

    // The pill: label on its background, then rounded.
    let (pw, ph) = l.pill_size;
    let pill_mask = RoundMask::new(pw, ph, s.pill_radius);
    let fg = PILL_FG.map(|v| v as f32);
    let bg = PILL_BG.map(|v| v as f32);
    for y in 0..ph {
        for x in 0..pw {
            let mut c = bg;
            if let Some(label) = label {
                let (lx, ly) = (x as i64 - s.border_x as i64, y as i64 - s.border_y as i64);
                if lx >= 0 && ly >= 0 && (lx as u32) < label.w && (ly as u32) < label.h {
                    let a = label.alpha[ly as usize * label.w as usize + lx as usize];
                    for i in 0..3 {
                        c[i] = fg[i] * a + bg[i] * (1.0 - a);
                    }
                }
            }
            let (cx, cy) = (l.pill.0 + x as i64, l.pill.1 + y as i64);
            if cx < 0 || cy < 0 || cx >= cw || cy >= ch {
                continue;
            }
            let i = (cy * cw + cx) as usize * 3;
            over(&mut out.data[i..i + 3], c, pill_mask.at(x, y));
        }
    }
    out
}

/// Frame color with the shadow at canvas (cx, cy).
fn under_shot(shadow: &[f32], l: &Layout, sw: usize, cy: i64, cx: i64) -> [u8; 3] {
    let mut px_ = FRAME_BG;
    let (x, y) = (cx - l.shadow.0, cy - l.shadow.1);
    if x >= 0 && y >= 0 && (x as u32) < l.shadow_size.0 && (y as u32) < l.shadow_size.1 {
        over(&mut px_, [0.0; 3], shadow[y as usize * sw + x as usize]);
    }
    px_
}

// ------------------------------------------------------------ png

/// 8-bit RGB PNG.
pub fn encode_png(img: &Rgb) -> Result<Vec<u8>, String> {
    encode(img.w, img.h, png::ColorType::Rgb, &img.data)
}

pub fn encode(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(data.len() / 3);
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Write `bytes` to `path` through a temporary file in the same folder, so
/// nothing ever sees half a PNG.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if !crate::services::guard::may_write(path) {
        return Ok(());
    }
    let name = path
        .file_name()
        .ok_or("bad path")?
        .to_string_lossy()
        .into_owned();
    let tmp = path.with_file_name(format!(".{name}.{}.part", std::process::id()));
    let written = std::fs::write(&tmp, bytes)
        .map_err(|e| format!("{}: {e}", tmp.display()))
        .and_then(|_| std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display())));
    if written.is_err() {
        // Disk full and the like: no half-written .part left behind.
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_whoever_uses_it() {
        assert_eq!(person("ana", "Ana María López,,,"), "Ana María López");
        assert_eq!(person("ana", ",,,"), "Ana");
        assert_eq!(person("", ""), "");
        assert!(!default_name().is_empty());
    }

    #[test]
    fn scaling_matches_the_script() {
        // max(w, 1.28 h, 800) / 800 with %.4f.
        assert_eq!(scale_k(640, 420), 1.0);
        assert_eq!(scale_k(2560, 1600), 3.2);
        assert_eq!(scale_k(1280, 800), 1.6);
        assert_eq!(scale_k(98, 1000), 1.6);
        assert_eq!(scale_k(1001, 3), 1.2513);
        assert_eq!(px(22.0, 3.2), 70);
        assert_eq!(px(12.0, 3.2), 38);
        assert_eq!(px(8.0, 1.2513), 10);
        let s = Sizes::for_capture(2560, 1600);
        assert_eq!(
            (s.pad, s.gap, s.radius, s.blur, s.drop, s.point, s.border_x, s.border_y, s.pill_radius),
            (128, 64, 38, 38, 26, 70, 38, 19, 38)
        );
    }

    #[test]
    fn label_size_matches_imagemagick() {
        // magick -font Hack-Nerd-Font-Regular -pointsize P label:'<icon>  Nosfeik '
        // (11 cells of 1233/2048 em): 147x28 at 22, 465x83 at 70.
        let adv = |p: f32| 11.0 * p * 1233.0 / 2048.0;
        let (a, d) = (1901.0 / 2048.0, -483.0 / 2048.0);
        assert_eq!(label_size(adv(22.0), a * 22.0, d * 22.0), (147, 28));
        assert_eq!(label_size(adv(70.0), a * 70.0, d * 70.0), (465, 83));
        assert_eq!(label_size(22.0 * 1233.0 / 2048.0, a * 22.0, d * 22.0), (15, 28));
    }

    #[test]
    fn layout_matches_the_script() {
        // 640x420 at k = 1: frame 720x560 (checked against the script).
        let s = Sizes::for_capture(640, 420);
        let l = layout(640, 420, (147, 28), &s);
        assert_eq!((l.w, l.h), (720, 560));
        assert_eq!(l.shot, (40, 40));
        assert_eq!(l.shadow, (40 - 24, 40 - 24 + 8));
        assert_eq!(l.shadow_size, (640 + 48, 420 + 48));
        assert_eq!(l.pill_size, (171, 40));
        assert_eq!(l.pill, ((720 - 171) / 2, 40 + 420 + 20));
        // Narrow capture: the frame widens to the pill.
        let s = Sizes::for_capture(120, 60);
        let l = layout(120, 60, (147, 28), &s);
        assert_eq!((l.w, l.h), (251, 200));
        assert_eq!(l.shot, ((251 - 120) / 2, 40));
        // Full 2560x1600 screen: 2816x2041.
        let s = Sizes::for_capture(2560, 1600);
        let l = layout(2560, 1600, (465, 83), &s);
        assert_eq!((l.w, l.h), (2816, 2041));
    }

    #[test]
    fn round_mask_is_symmetric_and_full_inside() {
        let m = RoundMask::new(40, 20, 8);
        assert_eq!(m.at(20, 10), 1.0);
        assert_eq!(m.at(0, 10), 1.0);
        assert_eq!(m.at(0, 0), 0.0);
        for (x, y) in [(2, 3), (4, 1), (0, 6)] {
            let v = m.at(x, y);
            assert!(v > 0.0 && v < 1.0, "{x},{y}: {v}");
            assert_eq!(v, m.at(39 - x, y));
            assert_eq!(v, m.at(x, 19 - y));
            assert_eq!(v, m.at(39 - x, 19 - y));
        }
        // Tiny captures never index outside the table.
        let m = RoundMask::new(4, 4, 12);
        for y in 0..4 {
            for x in 0..4 {
                let _ = m.at(x, y);
            }
        }
    }

    #[test]
    fn blur_keeps_mass_and_dedup_is_exact() {
        let (w, h) = (60, 50);
        let mut a = vec![0.0f32; w * h];
        for y in 10..40 {
            for x in 12..50 {
                a[y * w + x] = 0.55;
            }
        }
        let sum: f32 = a.iter().sum();
        let mut b = a.clone();
        gaussian_blur(&mut b, w, h, 3.0);
        let after: f32 = b.iter().sum();
        assert!((sum - after).abs() / sum < 1e-3);
        // Reference without the row shortcuts.
        let k = kernel(3.0);
        let r = (k.len() / 2) as isize;
        let get = |buf: &[f32], x: isize, y: isize| {
            if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
                0.0
            } else {
                buf[y as usize * w + x as usize]
            }
        };
        let mut tmp = vec![0.0; w * h];
        for y in 0..h as isize {
            for x in 0..w as isize {
                tmp[y as usize * w + x as usize] =
                    k.iter().enumerate().map(|(i, kv)| kv * get(&a, x + i as isize - r, y)).sum();
            }
        }
        for y in 0..h as isize {
            for x in 0..w as isize {
                let v: f32 = k.iter().enumerate().map(|(i, kv)| kv * get(&tmp, x, y + i as isize - r)).sum();
                assert!((v - b[y as usize * w + x as usize]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn compose_geometry_and_colors() {
        let shot = Rgb::new(640, 420, [200, 10, 10]);
        let s = Sizes::for_capture(640, 420);
        let label = Label {
            w: 147,
            h: 28,
            alpha: vec![0.0; 147 * 28],
        };
        let out = compose_with(&shot, &s, Some(&label), Some((147, 28)));
        assert_eq!((out.w, out.h), (720, 560));
        let at = |x: u32, y: u32| {
            let i = (y * out.w + x) as usize * 3;
            [out.data[i], out.data[i + 1], out.data[i + 2]]
        };
        assert_eq!(at(0, 0), FRAME_BG);
        assert_eq!(at(360, 250), [200, 10, 10]);
        // Shot corner: frame (darkened by the shadow) shows through.
        let c = at(40, 40);
        assert!(c[0] < 60 && c[1] < 60, "{c:?}");
        // The shadow darkens the frame right under the capture.
        let below = at(360, 40 + 420 + 6);
        assert!(below[0] < FRAME_BG[0], "{below:?}");
        // Pill background in the middle of the pill.
        assert_eq!(at(360, 40 + 420 + 20 + 3), PILL_BG);
    }

    #[test]
    fn compose_without_watermark_is_just_the_frame() {
        let shot = Rgb::new(640, 420, [200, 10, 10]);
        let out = compose_opts(&shot, "x", false);
        assert_eq!((out.w, out.h), (720, 500));
        let i = |x: u32, y: u32| (y * out.w + x) as usize * 3;
        assert_eq!(&out.data[i(0, 0)..i(0, 0) + 3], &FRAME_BG);
        assert_eq!(&out.data[i(360, 250)..i(360, 250) + 3], &[200, 10, 10]);
        // Under the capture: the shadow, then the plain frame.
        let below = &out.data[i(360, 40 + 420 + 6)..i(360, 40 + 420 + 6) + 3];
        assert!(below[0] < FRAME_BG[0], "{below:?}");
        assert_eq!(&out.data[i(360, 499)..i(360, 499) + 3], &FRAME_BG);
    }

    /// The old script's output (ImageMagick) for a 120x60 gradient:
    /// testdata/grad-120x60-imagemagick.png. Text rasterizers differ
    /// (FreeType vs swash), so glyph and arc edges may move a little; the rest
    /// must match. Skipped when Hack Nerd Font is not installed.
    #[test]
    fn compose_matches_the_imagemagick_golden() {
        if find_font().is_none() {
            eprintln!("Hack Nerd Font missing: skipped");
            return;
        }
        let mut data = Vec::new();
        for y in 0..60u32 {
            for x in 0..120u32 {
                data.extend_from_slice(&[(x * 2) as u8, (y * 4) as u8, 128]);
            }
        }
        let out = compose_opts(&Rgb { w: 120, h: 60, data }, "Nosfeik", true);
        let golden = include_bytes!("testdata/grad-120x60-imagemagick.png");
        let mut reader = png::Decoder::new(std::io::Cursor::new(&golden[..]))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!((out.w, out.h), (info.width, info.height));
        let diffs: Vec<u8> = out
            .data
            .iter()
            .zip(&buf[..info.buffer_size()])
            .map(|(a, b)| a.abs_diff(*b))
            .collect();
        let mean = diffs.iter().map(|d| *d as f64).sum::<f64>() / diffs.len() as f64;
        let off = diffs.iter().filter(|d| **d > 8).count();
        assert!(mean < 0.25, "mean difference {mean}");
        assert!(off * 100 < diffs.len(), "{off} channels differ by more than 8");
        // Away from text and corners it is exact: frame, shadow, capture.
        for (x, y) in [(0, 0), (125, 20), (125, 108), (125, 70), (70, 70), (180, 70)] {
            let i = (y * out.w as usize + x) * 3;
            for c in 0..3 {
                assert!(out.data[i + c].abs_diff(buf[i + c]) <= 1, "{x},{y}");
            }
        }
    }
}
