//! Which pointer is on screen. The compositor has its picture, not its name:
//! it is looked for in the cursor theme, by what it looks like.

use std::path::{Path, PathBuf};

/// The side of the grid both pictures are reduced to.
const SIDE: usize = 16;
/// How far off a picture can be and still be that pointer: an average per
/// cell, out of 15.
const NEAR: f32 = 1.2;
/// The name for a pointer that is none of the theme's.
pub const OTHER: &str = "default";
/// The pointer is hidden.
pub const NONE: &str = "none";

/// The names of the CSS cursor spec with the older one of the same pointer.
/// Themes give several the same picture: the first here wins.
const NAMES: &[(&str, &str)] = &[
    ("default", "left_ptr"),
    ("text", "xterm"),
    ("pointer", "hand2"),
    ("grab", "openhand"),
    ("grabbing", "closedhand"),
    ("crosshair", "cross"),
    ("move", "fleur"),
    ("wait", "watch"),
    ("progress", "left_ptr_watch"),
    ("not-allowed", "crossed_circle"),
    ("ew-resize", "sb_h_double_arrow"),
    ("ns-resize", "sb_v_double_arrow"),
    ("nwse-resize", "bd_double_arrow"),
    ("nesw-resize", "fd_double_arrow"),
    ("col-resize", "split_h"),
    ("row-resize", "split_v"),
    ("e-resize", "right_side"),
    ("w-resize", "left_side"),
    ("n-resize", "top_side"),
    ("s-resize", "bottom_side"),
    ("ne-resize", "top_right_corner"),
    ("nw-resize", "top_left_corner"),
    ("se-resize", "bottom_right_corner"),
    ("sw-resize", "bottom_left_corner"),
    ("help", "question_arrow"),
    ("context-menu", "left_ptr_menu"),
    ("copy", "dnd-copy"),
    ("alias", "dnd-link"),
    ("no-drop", "dnd-no-drop"),
    ("cell", "plus"),
    ("vertical-text", "vertical_text"),
    ("all-scroll", "size_all"),
    ("zoom-in", "zoom_in"),
    ("zoom-out", "zoom_out"),
];

/// A pointer reduced to a grid, with where it points (0..1 of its picture).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    hot: (f32, f32),
    /// Opacity and brightness (times the opacity) of each cell, 0..15.
    cells: Vec<f32>,
    /// Who saw it knew which one it is.
    name: Option<&'static str>,
}

/// A place of the screen and what is painted there of the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Painted {
    /// This one, over what was there.
    Apart(&'static str),
    /// The picture without the pointer has it too.
    Baked(&'static str),
    /// None that can be seen.
    Nothing,
}

/// How bright each cell of a picture of the screen is, 0..15.
pub fn lights(rgba: &[u8], w: usize, h: usize) -> Vec<f32> {
    let i = Image { w, h, hot: (0.0, 0.0), bgra: rgba.to_vec() };
    Look::of(&i).cells.chunks_exact(2).map(|c| c[1]).collect()
}

impl Look {
    /// As the extension sends it: two hex digits per cell.
    pub fn parse(hot: (f32, f32), text: &str) -> Option<Self> {
        let cells: Vec<f32> = text.chars().map(|c| c.to_digit(16).map(|d| d as f32)).collect::<Option<_>>()?;
        (cells.len() == SIDE * SIDE * 2).then_some(Self { hot, cells, name: None })
    }

    /// One of the theme's, by its name.
    pub fn named(name: &str) -> Option<Self> {
        let (name, _) = NAMES.iter().find(|(n, _)| *n == name)?;
        Some(Self { hot: (0.0, 0.0), cells: Vec::new(), name: Some(name) })
    }

    fn of(i: &Image) -> Self {
        let mut cells = Vec::with_capacity(SIDE * SIDE * 2);
        let span = |n: usize, size: usize| {
            let from = n * size / SIDE;
            from..((n + 1) * size).div_ceil(SIDE).max(from + 1).min(size)
        };
        for j in 0..SIDE {
            for col in 0..SIDE {
                let (mut n, mut alpha, mut light) = (0.0, 0.0, 0.0);
                for y in span(j, i.h) {
                    for x in span(col, i.w) {
                        // Premultiplied already.
                        let p = &i.bgra[(y * i.w + x) * 4..][..4];
                        n += 1.0;
                        alpha += p[3] as f32;
                        light += (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0;
                    }
                }
                cells.extend([alpha / n / 17.0, light / n / 17.0]);
            }
        }
        Self { hot: (i.hot.0 / i.w as f32, i.hot.1 / i.h as f32), cells, name: None }
    }

    /// It has light and dark where it is solid: a plain one is like any wall.
    fn varies(&self) -> bool {
        let solid = || self.cells.chunks_exact(2).filter(|c| c[0] > 13.0).map(|c| c[1]);
        solid().fold(0.0, f32::max) - solid().fold(15.0, f32::min) > 4.0
    }

    fn far(&self, o: &Self) -> f32 {
        let cells: f32 = self.cells.iter().zip(&o.cells).map(|(a, b)| (a - b).abs()).sum::<f32>() / self.cells.len() as f32;
        // Two arrows drawn alike that point from different corners.
        cells + ((self.hot.0 - o.hot.0).abs() + (self.hot.1 - o.hot.1).abs()) * 4.0
    }
}

/// The grid of a picture (`[r, g, b, a]`, premultiplied) as the extension
/// sends it.
pub fn grid(rgba: &[u8], w: usize, h: usize) -> String {
    let i = Image { w, h, hot: (0.0, 0.0), bgra: rgba.to_vec() };
    Look::of(&i).cells.iter().filter_map(|c| char::from_digit((c.round() as u32).min(15), 16)).collect()
}

struct Image {
    w: usize,
    h: usize,
    hot: (f32, f32),
    bgra: Vec<u8>,
}

/// The picture closest to `size` of an Xcursor file.
fn read(data: &[u8], size: u32) -> Option<Image> {
    let int = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if data.get(..4)? != b"Xcur" {
        return None;
    }
    const PICTURE: u32 = 0xfffd_0002;
    let (header, entries) = (int(4)? as usize, int(12)?.min(1024) as usize);
    let at = (0..entries)
        .map(|n| header + n * 12)
        .filter(|e| int(*e) == Some(PICTURE))
        .min_by_key(|e| int(e + 4).unwrap_or(0).abs_diff(size))
        .and_then(|e| int(e + 8))? as usize;
    let (w, h) = (int(at + 16)? as usize, int(at + 20)? as usize);
    let hot = (int(at + 24)? as f32, int(at + 28)? as f32);
    let pixels = at + int(at)? as usize;
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    Some(Image { w, h, hot, bgra: data.get(pixels..pixels + w * h * 4)?.to_vec() })
}

/// The folders of `theme` and the ones it inherits from, in order.
fn folders(theme: &str, roots: &[PathBuf]) -> Vec<PathBuf> {
    let (mut found, mut seen, mut next) = (Vec::new(), Vec::new(), vec![theme.to_owned()]);
    while let Some(name) = next.pop() {
        if seen.contains(&name) || name.contains('/') || seen.len() > 16 {
            continue;
        }
        for root in roots {
            let dir = root.join(&name);
            found.extend(Some(dir.join("cursors")).filter(|d| d.is_dir()));
            let index = std::fs::read_to_string(dir.join("index.theme")).unwrap_or_default();
            let parents = index.lines().find_map(|l| l.trim().strip_prefix("Inherits")?.trim_start().strip_prefix('='));
            next.extend(parents.unwrap_or("").split([',', ';']).rev().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()));
        }
        seen.push(name);
    }
    found
}

/// Where themes are, as libXcursor looks for them.
fn roots() -> Vec<PathBuf> {
    let home = crate::services::util::home();
    vec![home.join(".local/share/icons"), home.join(".icons"), "/usr/share/icons".into(), "/usr/share/pixmaps".into()]
}

/// The pointers of a theme.
pub struct Theme(Vec<(&'static str, Look)>);

impl Theme {
    pub fn load(name: &str) -> Self {
        let mut dirs = folders(name, &roots());
        if dirs.is_empty() {
            dirs = folders("Adwaita", &roots());
        }
        Self::from(&dirs)
    }

    fn from(dirs: &[PathBuf]) -> Self {
        let look = |file: &Path| Some(Look::of(&read(&std::fs::read(file).ok()?, 48)?));
        Self(
            NAMES
                .iter()
                .filter_map(|(name, old)| {
                    let files = dirs.iter().flat_map(|d| [d.join(name), d.join(old)]);
                    Some((*name, files.into_iter().find_map(|f| look(&f))?))
                })
                .collect(),
        )
    }

    /// The pointer in two pictures of its box on the screen, without it and
    /// with it (`lights`), whose point is at `hot` (0..1): the theme's one
    /// that, painted over the first, gives the second.
    pub fn painted(&self, hot: (f32, f32), bare: &[f32], with: &[f32]) -> Painted {
        let point = |l: &Look| ((l.hot.0 - hot.0).abs() + (l.hot.1 - hot.1).abs()) * 4.0;
        let best = |far: &dyn Fn(&Look) -> Option<f32>| {
            let all = self.0.iter().filter_map(|(name, l)| Some((*name, far(l)? + point(l))));
            all.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|(_, far)| *far < NEAR).map(|(name, _)| name)
        };
        let changed = bare.iter().zip(with).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        if changed > 0.5 {
            let over = |l: &Look| {
                let far: f32 = l.cells.chunks_exact(2).zip(bare.iter().zip(with)).map(|(c, (bare, with))| (c[1] + (1.0 - c[0] / 15.0) * bare - with).abs()).sum();
                Some(far / with.len() as f32)
            };
            return Painted::Apart(best(&over).unwrap_or(OTHER));
        }
        // It is there already if where it is solid looks like it.
        let solid = |l: &Look| {
            let far: Vec<f32> = l.cells.chunks_exact(2).zip(with).filter(|(c, _)| c[0] > 13.0).map(|(c, with)| (c[1] - with).abs()).collect();
            // Less than this could be anything.
            (far.len() >= 8 && l.varies()).then(|| far.iter().sum::<f32>() / far.len() as f32)
        };
        best(&solid).map_or(Painted::Nothing, Painted::Baked)
    }

    pub fn name(&self, look: &Look) -> &'static str {
        if let Some(name) = look.name {
            return name;
        }
        let mut best = (OTHER, NEAR);
        for (name, l) in &self.0 {
            let far = l.far(look);
            if far < best.1 {
                best = (name, far);
            }
        }
        best.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Xcursor file with one picture per (size, pixels of a square).
    fn file(pictures: &[(u32, u32, Vec<[u8; 4]>)]) -> Vec<u8> {
        let mut out = b"Xcur".to_vec();
        let push = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
        [16, 0x10000, pictures.len() as u32].iter().for_each(|v| push(&mut out, *v));
        let mut at = 16 + pictures.len() as u32 * 12;
        for (size, side, _) in pictures {
            [0xfffd_0002, *size, at].iter().for_each(|v| push(&mut out, *v));
            at += 36 + side * side * 4;
        }
        for (size, side, px) in pictures {
            [36, 0xfffd_0002, *size, 1, *side, *side, side / 4, 0, 0].iter().for_each(|v| push(&mut out, *v));
            px.iter().for_each(|p| out.extend(p));
        }
        out
    }

    fn painted(side: usize, f: impl Fn(usize, usize) -> bool) -> Vec<[u8; 4]> {
        (0..side * side).map(|i| if f(i % side, i / side) { [255; 4] } else { [0; 4] }).collect()
    }

    #[test]
    fn finds_the_pointer_by_its_picture() {
        let root = std::env::temp_dir().join(format!("nosbar-shape-{}", std::process::id()));
        let put = |theme: &str, name: &str, data: &[u8]| {
            let dir = root.join(theme).join("cursors");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), data).unwrap();
        };
        let bar = |side: usize| painted(side, |x, _| x * 8 / side == 3);
        let block = |side: usize| painted(side, |x, y| x < side / 2 && y < side / 2);
        put("mine", "xterm", &file(&[(24, 32, bar(32)), (48, 64, bar(64))]));
        put("base", "left_ptr", &file(&[(48, 64, block(64))]));
        put("base", "text", &file(&[(48, 64, block(64))]));
        std::fs::write(root.join("mine/index.theme"), "[Icon Theme]\nInherits = base,mine\n").unwrap();
        let theme = Theme::from(&folders("mine", std::slice::from_ref(&root)));
        // Its own one before the inherited, by any of its names.
        let seen = |side: usize, px: Vec<[u8; 4]>| {
            let look = Look::of(&Image { w: side, h: side, hot: (side as f32 / 4.0, 0.0), bgra: px.concat() });
            let text: String = look.cells.iter().map(|c| char::from_digit(c.round() as u32, 16).unwrap()).collect();
            theme.name(&Look::parse(look.hot, &text).unwrap())
        };
        assert_eq!(seen(32, bar(32)), "text");
        // The same at another size.
        assert_eq!(seen(40, block(40)), "default");
        assert_eq!(seen(64, painted(64, |_, _| true)), OTHER);
        assert!(Look::parse((0.0, 0.0), "zz").is_none() && Look::parse((0.0, 0.0), "00").is_none());
        assert_eq!(theme.name(&Look::named("grab").unwrap()), "grab");
        assert_eq!(Look::named("nothing such"), None);
        // On a screen: what is there, and the same with it on top.
        let wall = |x: usize| 100 + (x * 3 % 60) as u8;
        let screen = |on: &dyn Fn(usize, usize) -> bool| {
            let px: Vec<u8> = (0..32 * 32).flat_map(|i| { let v = if on(i % 32, i / 32) { 255 } else { wall(i % 32) }; [v, v, v, 255] }).collect();
            lights(&px, 32, 32)
        };
        let bare = screen(&|_, _| false);
        assert_eq!(theme.painted((0.25, 0.0), &bare, &screen(&|x, _| x * 8 / 32 == 3)), Painted::Apart("text"));
        assert_eq!(theme.painted((0.25, 0.0), &bare, &screen(&|x, y| x < 16 && y < 16)), Painted::Apart("default"));
        assert_eq!(theme.painted((0.25, 0.0), &bare, &bare), Painted::Nothing);
        // A broken file is not a pointer.
        assert!(read(b"Xcur", 48).is_none() && read(&file(&[(48, 64, bar(8))]), 48).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
