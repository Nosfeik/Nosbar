//! Themes from what is at hand: a list of colors, the pixels of a wallpaper, or a
//! file of somebody else's: base16 and the colors of a terminal (kitty, Ghostty),
//! which have their hues too. All of them only say a few colors of a `Skin`.

use super::derive::{far_from, is_light};
use super::oklch::Lch;
use super::palette::Palette;
use super::skin::{Broken, Role, Side, Skin, Why};
use crate::settings::parse_hex;

/// The colors in a text, in their order: `#rrggbb`, or `rrggbb` on its own.
pub fn hexes(text: &str) -> Vec<u32> {
    let is_word = |c: char| c.is_alphanumeric() || c == '#';
    let mut all = Vec::new();
    for word in text.split(|c| !is_word(c)) {
        let bare = word.strip_prefix('#');
        // «facade» is a word and a color: without its # it has a figure in it.
        let sure = bare.is_some() || word.bytes().any(|b| b.is_ascii_digit());
        // The short ones only with their #: "123" is a number.
        let long = match bare {
            Some(b) if b.len() == 3 && b.bytes().all(|b| b.is_ascii_hexdigit()) => b.chars().flat_map(|c| [c, c]).collect(),
            // With how opaque it is after it.
            Some(b) if b.len() == 8 && b.is_ascii() => b[..6].to_owned(),
            _ => word.trim_start_matches('#').to_owned(),
        };
        if let Some(c) = parse_hex(&long).filter(|_| sure && long.len() == 6) {
            if !all.contains(&c) {
                all.push(c);
            }
        }
    }
    all
}

/// Which one is the window's, and the accents: the background is the nearest to
/// black or white with the least color in it, and if there is one like that of the
/// other end too, each half has its own. The accent is the strongest of the rest,
/// and the second the farthest hue from it.
pub fn of_colors(all: &[u32]) -> Option<Skin> {
    let first = |a: &f32, b: &f32| a.total_cmp(b).then(std::cmp::Ordering::Greater);
    let flat = |c: u32| {
        let c = Lch::of(c);
        (c.l - 0.62).abs() - c.c
    };
    let background = all.iter().copied().max_by(|a, b| first(&flat(*a), &flat(*b)))?;
    let ends = all.iter().copied().filter(|c| is_light(*c) != is_light(background) && flat(*c) > 0.24);
    // Of two, one is the accent.
    let other = ends.max_by(|a, b| first(&flat(*a), &flat(*b))).filter(|_| all.len() > 2);
    let rest: Vec<u32> = all.iter().copied().filter(|c| *c != background && Some(*c) != other).collect();
    // As strong as it is, in the middle of the light.
    let strong = |c: u32| {
        let c = Lch::of(c);
        c.c * (1.0 - (c.l - 0.68).abs())
    };
    let accent = rest.iter().copied().max_by(|a, b| first(&strong(*a), &strong(*b)));
    let mut accents: Vec<u32> = accent.into_iter().collect();
    accents.extend(accent.and_then(|a| far_from(a, &rest)));
    let mut skin = of_side(background, Side { accents, ..Side::default() });
    skin.side_mut(!is_light(background)).background = other;
    Some(skin)
}

fn of_side(background: u32, side: Side) -> Skin {
    let mut skin = Skin::default();
    *skin.side_mut(is_light(background)) = Side { background: Some(background), ..side };
    skin
}

/// The same from the pixels of a wallpaper: its night and its paper have the hue
/// there is most of, and the accents are the two colors that are seen first.
pub fn of_pixels(pixels: impl Iterator<Item = [u8; 3]>) -> Option<Skin> {
    const BINS: usize = 24;
    let mut bins = [(0f32, [0f32; 3]); BINS];
    let (mut sum, mut n) = ([0f32; 3], 0f32);
    for [r, g, b] in pixels {
        let rgb = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        let c = Lch::of(rgb);
        let ab = [c.c * c.h.cos(), c.c * c.h.sin()];
        n += 1.0;
        (sum[0], sum[1], sum[2]) = (sum[0] + c.l, sum[1] + ab[0], sum[2] + ab[1]);
        // The dark and the pale ones have a hue nobody sees.
        if c.c > 0.035 && (0.25..0.95).contains(&c.l) {
            let bin = &mut bins[((c.h.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * BINS as f32) as usize).min(BINS - 1)];
            bin.0 += c.c;
            (bin.1[0], bin.1[1], bin.1[2]) = (bin.1[0] + c.l * c.c, bin.1[1] + ab[0] * c.c, bin.1[2] + ab[1] * c.c);
        }
    }
    if n < 1.0 {
        return None;
    }
    // With its two neighbors: a hue on the edge of two is still one.
    let seen = |i: usize| [BINS - 1, 0, 1].map(|d| bins[(i + d) % BINS]).iter().fold((0f32, [0f32; 3]), |a, b| (a.0 + b.0, [a.1[0] + b.1[0], a.1[1] + b.1[1], a.1[2] + b.1[2]]));
    let color = |(w, s): (f32, [f32; 3])| {
        let (l, a, b) = (s[0] / w, s[1] / w, s[2] / w);
        // An average is paler than what it is of.
        Lch { l: l.clamp(0.55, 0.8), c: (a.hypot(b) * 1.25).clamp(0.07, 0.2), h: b.atan2(a) }
    };
    let mut all: Vec<_> = (0..BINS).map(|i| (seen(i), i)).filter(|((w, _), _)| w / n > 0.004).collect();
    all.sort_by(|a, b| b.0 .0.total_cmp(&a.0 .0));
    let first = all.first().map(|(s, _)| (color(*s), s.0));
    let second = first.and_then(|(c, w)| all.iter().map(|(s, _)| (color(*s), s.0)).find(|(o, v)| o.turn(c) > 0.7 && *v > w * 0.12)).map(|(c, _)| c);
    let (a, b) = (sum[1] / n, sum[2] / n);
    let wall = Lch { l: sum[0] / n, c: a.hypot(b), h: b.atan2(a) };
    let hue = if wall.c < 0.006 { Lch { c: 0.0, ..wall } } else { wall };
    let mut skin = Skin::default();
    skin.dark.background = Some(Lch { l: 0.19, c: (hue.c * 0.6).min(0.03), ..hue }.rgb());
    skin.light.background = Some(Lch { l: 0.98, c: (hue.c * 0.2).min(0.012), ..hue }.rgb());
    // A wallpaper of greys has the accent of the shell.
    skin.dark.accents = first.map(|(c, _)| c).into_iter().chain(second).map(|c| c.at(c.l.max(0.72)).rgb()).collect();
    Some(skin)
}

pub fn of_image(path: &std::path::Path) -> Option<Skin> {
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    of_pixels(img.thumbnail(96, 96).to_rgb8().pixels().map(|p| p.0))
}

/// `key: "value"`, `key = value` or `key value`, without quotes or comments.
fn pairs(text: &str) -> impl Iterator<Item = (usize, &str, &str)> {
    text.lines().enumerate().filter_map(|(i, line)| {
        let line = line.trim().trim_start_matches('\u{feff}');
        let cut = line.find([':', '=', ' ', '\t'])?;
        let (key, v) = line.split_at(cut);
        let v = v.trim_start_matches([':', '=', ' ', '\t']).trim();
        let v = match v.strip_prefix(['"', '\'']) {
            Some(q) => q.split(['"', '\'']).next()?,
            None => v.split(" #").next()?.trim(),
        };
        Some((i + 1, key, v))
    })
}

/// The sixteen colors of a base16 scheme: 0 is the background, 5 the text, and 8 to
/// F red, orange, yellow, green, cyan, blue, purple and brown.
fn base16(text: &str) -> Option<Result<Skin, Broken>> {
    let mut all = [None; 16];
    let mut name = String::new();
    for (line, key, v) in pairs(text) {
        if let Some(i) = key.strip_prefix("base0").filter(|i| i.len() == 1).and_then(|i| usize::from_str_radix(i, 16).ok()) {
            match parse_hex(v) {
                Some(c) => all[i] = Some(c),
                None => return Some(Err(Broken { line, why: Why::Color(v.to_owned()) })),
            }
        } else if key == "scheme" || key == "name" {
            name = super::skin::clean_name(v);
        }
    }
    let background = all[0]?;
    let hues = [(Role::Text, 5), (Role::Red, 8), (Role::Orange, 9), (Role::Yellow, 10), (Role::Green, 11), (Role::Teal, 12), (Role::Blue, 13), (Role::Violet, 14)];
    let accents = [13, 14, 11, 9, 8].into_iter().filter_map(|i| all[i]);
    Some(Ok(named(background, name, accents, hues.into_iter().filter_map(|(r, i)| Some((r, all[i]?))))))
}

/// A theme of a terminal: `background`, `foreground` and its sixteen.
fn terminal(text: &str) -> Option<Skin> {
    let (mut background, mut foreground, mut all) = (None, None, [None; 16]);
    for (_, key, v) in pairs(text) {
        match key {
            "background" => background = parse_hex(v),
            "foreground" => foreground = parse_hex(v),
            // Ghostty: `palette = 4=#89b4fa`.
            "palette" => {
                if let Some((i, c)) = v.split_once('=').and_then(|(i, c)| Some((i.trim().parse::<usize>().ok()?, parse_hex(c.trim())?))) {
                    if let Some(one) = all.get_mut(i) {
                        *one = Some(c);
                    }
                }
            }
            k => {
                if let Some(one) = k.strip_prefix("color").and_then(|i| i.parse::<usize>().ok()).and_then(|i| all.get_mut(i)) {
                    *one = parse_hex(v);
                }
            }
        }
    }
    let hues = [(Role::Red, 1), (Role::Green, 2), (Role::Yellow, 3), (Role::Blue, 4), (Role::Violet, 5), (Role::Teal, 6)];
    let accents: Vec<u32> = [4, 5, 2, 3, 1].into_iter().filter_map(|i| all[i]).collect();
    if accents.is_empty() {
        return None;
    }
    let roles = hues.into_iter().filter_map(|(r, i)| Some((r, all[i]?))).chain(foreground.map(|c| (Role::Text, c)));
    Some(named(background?, String::new(), accents.into_iter(), roles))
}

fn named(background: u32, name: String, accents: impl Iterator<Item = u32>, roles: impl Iterator<Item = (Role, u32)>) -> Skin {
    let mut accents: Vec<u32> = accents.collect();
    // Two of the same are one.
    let mut seen = Vec::new();
    accents.retain(|c| !seen.contains(c) && { seen.push(*c); true });
    Skin { name, ..of_side(background, Side { accents, roles: roles.collect(), ..Side::default() }) }
}

/// Whatever that text is: one of our files, a scheme, or only some colors.
pub fn read(text: &str) -> Result<Skin, Broken> {
    let ours = text.lines().any(|l| matches!(l.trim().split(']').next(), Some("[dark" | "[light")));
    if ours {
        return Skin::parse(text);
    }
    if let Some(done) = base16(text) {
        return done;
    }
    if let Some(skin) = terminal(text) {
        return Ok(skin);
    }
    let all = hexes(text);
    let skin = if all.len() > 1 { of_colors(&all) } else { None };
    skin.ok_or(Broken { line: 0, why: Why::Empty })
}

/// A half that is one of the shell's, color by color (`Skin::of`), keeps only what is
/// not the shell's: its background or its accent are to change, and what was said
/// would stay as it was.
pub fn loose(skin: &mut Skin, light: bool) {
    for p in Palette::ALL {
        let shell = Skin::of(*p);
        let of = shell.side(light);
        let side = skin.side_mut(light);
        if side.roles.iter().filter(|(r, c)| of.roles.get(r) == Some(c)).count() * 3 > Role::ALL.len() * 2 {
            side.roles.retain(|r, c| of.roles.get(r) != Some(c));
            side.soft = side.soft.filter(|v| of.soft != Some(*v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::derive::make;
    use super::*;

    #[test]
    fn colors_are_found_in_any_list() {
        assert_eq!(hexes("#10141a, #7CC4A1 e0a35c"), [0x10141a, 0x7cc4a1, 0xe0a35c]);
        assert_eq!(hexes("https://coolors.co/264653-2a9d8f-e9c46a-f4a261-e76f51"), [0x264653, 0x2a9d8f, 0xe9c46a, 0xf4a261, 0xe76f51]);
        assert_eq!(hexes("[\"#fff\", '#112233ff', rgb(1,2,3), facade, 123 456, #12]"), [0xffffff, 0x112233]);
        assert!(hexes("").is_empty());
    }

    #[test]
    fn a_list_says_which_is_which() {
        let s = of_colors(&[0x10141a, 0x7cc4a1]).unwrap();
        assert_eq!((s.dark.background, &s.dark.accents[..]), (Some(0x10141a), &[0x7cc4a1][..]));
        // In any order, and on paper too.
        let s = of_colors(&[0xe76f51, 0x2a9d8f, 0xfdf6e3]).unwrap();
        assert_eq!((s.light.background, s.light.accents.len()), (Some(0xfdf6e3), 2));
        assert_eq!(of_colors(&[0x264653]).unwrap().dark.accents.len(), 0);
        // One that has a night and a paper has both.
        let s = of_colors(&[0x2b2d42, 0x8d99ae, 0xedf2f4, 0xef233c]).unwrap();
        assert_eq!((s.dark.background, s.light.background, &s.light.accents[..]), (Some(0x2b2d42), Some(0xedf2f4), &[0xef233c][..]));
        assert!(of_colors(&[]).is_none());
    }

    #[test]
    fn schemes_of_others_come_in() {
        let nord = "scheme: \"Nord\"\nauthor: \"x\"\nbase00: \"2e3440\"\nbase01: \"3b4252\"\nbase05: \"e5e9f0\"\nbase08: \"bf616a\"\nbase0B: \"a3be8c\"\nbase0D: \"81a1c1\"\nbase0E: \"b48ead\"\n";
        let s = read(nord).unwrap();
        assert_eq!((s.name.as_str(), s.dark.background, s.dark.accents[0], s.dark.roles[&Role::Text]), ("Nord", Some(0x2e3440), 0x81a1c1, 0xe5e9f0));
        // The newer files have them one step in, with a #.
        let new = "system: \"base16\"\nname: \"Paper\"\nvariant: \"light\"\npalette:\n  base00: \"#fdf6e3\" # paper\n  base05: \"#586e75\"\n  base0D: \"#268bd2\"\n";
        let s = read(new).unwrap();
        assert_eq!((s.name.as_str(), s.light.background, s.light.accents[0]), ("Paper", Some(0xfdf6e3), 0x268bd2));
        let e = read(&nord.replace("bf616a", "bf61")).unwrap_err();
        assert_eq!((e.line, e.why), (6, Why::Color("bf61".into())));
        let kitty = "# x\nforeground            #cdd6f4\nbackground            #1e1e2e\ncolor1  #f38ba8\ncolor2  #a6e3a1\ncolor4  #89b4fa\n";
        let ghostty = "palette = 1=#f38ba8\npalette = 2=#a6e3a1\npalette = 4=#89b4fa\nbackground = 1e1e2e\nforeground = cdd6f4\n";
        assert_eq!(read(kitty), read(ghostty));
        assert_eq!(read(kitty).unwrap().dark.accents, [0x89b4fa, 0xa6e3a1, 0xf38ba8]);
        assert_eq!(read(&s.to_toml()), Ok(s));
        assert_eq!(read("nothing here").unwrap_err().why, Why::Empty);
        for s in [nord, new, kitty] {
            make(&read(s).unwrap());
        }
    }

    #[test]
    fn a_copy_of_the_shells_lets_go_of_what_was_not_chosen() {
        let mut s = Skin::of(Palette::Nosbar);
        s.dark.roles.insert(Role::Text, 0xffeedd);
        loose(&mut s, false);
        assert_eq!(s.dark.roles, [(Role::Text, 0xffeedd)].into());
        assert_eq!((s.dark.soft, s.light.roles.len()), (None, Role::ALL.len()));
        let was = s.clone();
        loose(&mut s, false);
        assert_eq!(s, was);
    }

    #[test]
    fn a_wallpaper_gives_its_night_its_paper_and_its_colors() {
        let sea = (0..1000).map(|i| if i % 10 == 0 { [0xe8, 0x8a, 0x3c] } else { [0x1c, 0x4a, 0x78] });
        let s = of_pixels(sea).unwrap();
        let (blue, orange) = (Lch::of(0x1c4a78), Lch::of(0xe88a3c));
        assert_eq!(s.dark.accents.len(), 2);
        assert!(Lch::of(s.dark.accents[0]).turn(blue) < 0.3 && Lch::of(s.dark.accents[1]).turn(orange) < 0.3, "{s:06x?}");
        assert!(!is_light(s.dark.background.unwrap()) && is_light(s.light.background.unwrap()));
        assert!(make(&s).nudges.iter().all(|n| n.what != super::super::derive::What::Background));
        let grey = of_pixels((0..100).map(|i| [i as u8; 3])).unwrap();
        assert!(grey.dark.accents.is_empty() && Lch::of(grey.dark.background.unwrap()).c == 0.0);
        assert!(of_pixels(std::iter::empty()).is_none());
    }
}
