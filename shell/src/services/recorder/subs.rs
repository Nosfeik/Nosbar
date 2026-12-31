//! The captions as a file of their own, SubRip (`.srt`) and WebVTT (`.vtt`),
//! out and in. A file is in the time of the finished video, with its cuts and
//! its speeds; a project keeps its captions in the time of each clip.

use std::path::{Path, PathBuf};

use super::project::{Captions, ExportOpts, Line, Project};
use crate::settings::tr;
use crate::studio::cut;

/// A caption in the video, ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub from: u64,
    pub to: u64,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Srt,
    Vtt,
}

impl Kind {
    /// By the name of the file.
    pub fn of(file: &Path) -> Option<Kind> {
        let ext = file.extension()?.to_str()?;
        [Kind::Srt, Kind::Vtt].into_iter().find(|k| ext.eq_ignore_ascii_case(k.ext()))
    }
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Srt => "srt",
            Kind::Vtt => "vtt",
        }
    }
}

// ------------------------------------------------------------------ out

/// The captions as the video shows them, in order and never two at once.
pub fn cues(p: &Project) -> Vec<Cue> {
    let lines = &p.captions.lines;
    let mut out: Vec<(usize, f64, f64)> = Vec::new();
    for s in cut::shown_held(p, lines).iter().filter(|s| !lines[s.item].text.trim().is_empty()) {
        match out.last_mut() {
            // It goes on in the next piece: it is seen as one.
            Some((item, _, to)) if *item == s.item && s.from - *to < 1.0 => *to = to.max(s.to),
            _ => out.push((s.item, s.from, s.to)),
        }
    }
    let ends: Vec<f64> = out.iter().skip(1).map(|o| o.1).chain([f64::INFINITY]).collect();
    out.iter()
        .zip(ends)
        .map(|((item, from, to), next)| Cue { from: from.round() as u64, to: to.min(next).round() as u64, text: rows(&lines[*item].text).join("\n") })
        .filter(|c| c.to > c.from)
        .collect()
}

/// Its rows, without the empty ones: they would end the caption.
fn rows(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

fn clock(ms: u64, point: char) -> String {
    format!("{:02}:{:02}:{:02}{point}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn write(kind: Kind, cues: &[Cue]) -> String {
    let mut to = String::new();
    if kind == Kind::Vtt {
        to += "WEBVTT\n\n";
    }
    for (i, c) in cues.iter().enumerate() {
        // The arrow is only of the line of the times, in both.
        let (point, text) = match kind {
            Kind::Srt => (',', c.text.replace("-->", "→")),
            Kind::Vtt => ('.', c.text.replace("-->", "→").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")),
        };
        if i > 0 {
            to.push('\n');
        }
        to += &format!("{}\n{} --> {}\n{text}\n", i + 1, clock(c.from, point), clock(c.to, point));
    }
    to
}

impl ExportOpts {
    /// The files an export leaves beside the video. A GIF has none: nothing
    /// plays them together.
    pub fn beside(&self) -> Vec<Kind> {
        let asked = [(self.srt, Kind::Srt), (self.vtt, Kind::Vtt)];
        asked.into_iter().filter(|(on, _)| *on && self.format != "gif").map(|(_, k)| k).collect()
    }
}

/// The files that go with an export to `out`, and what is in them.
pub fn files(p: &Project, out: &Path) -> Vec<(PathBuf, String)> {
    let kinds = if p.captions.on { p.export.beside() } else { vec![] };
    let cues = if kinds.is_empty() { vec![] } else { part(cues(p), super::render::range(p, cut::length(p))) };
    kinds.into_iter().filter(|_| !cues.is_empty()).map(|k| (out.with_extension(k.ext()), write(k, &cues))).collect()
}

/// The ones of a part of the video, in the time of its own file.
fn part(cues: Vec<Cue>, (from, to): (f64, f64)) -> Vec<Cue> {
    let (from, to) = (from.round() as u64, to.round() as u64);
    let on = |c: Cue| Cue { from: c.from.max(from) - from, to: c.to.min(to).saturating_sub(from), ..c };
    cues.into_iter().filter(|c| c.to > from && c.from < to).map(on).collect()
}

/// They are in a file and not in the picture.
pub fn bare(p: &Project) -> bool {
    p.export.bare && p.captions.on && !p.export.beside().is_empty()
}

/// The captions of `p` to `to`, SubRip or WebVTT by its name.
pub fn save(p: &Project, to: &Path) -> Result<usize, String> {
    let kind = Kind::of(to).ok_or_else(|| format!("{}: .srt / .vtt", to.display()))?;
    let cues = cues(p);
    if cues.is_empty() {
        return Err(tr("la grabación no tiene subtítulos", "the recording has no captions").into());
    }
    if crate::services::guard::may_write(to) {
        crate::settings::write_atomic(to, write(kind, &cues))?;
    }
    Ok(cues.len())
}

// ------------------------------------------------------------------ in

pub fn open(file: &Path) -> Result<Vec<Cue>, String> {
    const MOST: u64 = 16 << 20;
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    if file.metadata().map_err(|e| bad(&e))?.len() > MOST {
        return Err(bad(&tr("es demasiado grande", "it's too big")));
    }
    let cues = read(&text(&std::fs::read(file).map_err(|e| bad(&e))?));
    if cues.is_empty() { Err(bad(&tr("no tiene subtítulos", "it has no captions"))) } else { Ok(cues) }
}

/// UTF-8 or, in a file of before, one of the two that Windows wrote.
fn text(bytes: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].as_chunks::<2>().0.iter().map(|b| f(*b)).collect::<Vec<_>>());
    match bytes {
        [0xff, 0xfe, ..] => return wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => return wide(u16::from_be_bytes),
        _ => {}
    }
    match std::str::from_utf8(bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').into(),
        // Its accents and its quotes are not where Latin-1 has nothing.
        Err(_) => {
            const ODD: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
            let odd: Vec<char> = ODD.chars().collect();
            bytes.iter().map(|b| if (0x80..0xa0).contains(b) { odd[usize::from(b - 0x80)] } else { char::from(*b) }).collect()
        }
    }
}

/// `1:02:03,450`, `02:03.45`: hours may not be there.
fn moment(s: &str) -> Option<u64> {
    let (whole, part) = s.split_once([',', '.']).unwrap_or((s, "0"));
    let digits = |s: &str| (!s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u64>().ok()).flatten();
    let all = whole.split(':').map(digits).collect::<Option<Vec<_>>>()?;
    if !(2..=3).contains(&all.len()) || all[1..].iter().any(|v| *v > 59) {
        return None;
    }
    digits(part)?;
    let ms: u64 = format!("{part:0<3}")[..3].parse().ok()?;
    Some(all.iter().fold(0, |t, v| t * 60 + v) * 1000 + ms)
}

fn times(line: &str) -> Option<(u64, u64)> {
    let (from, rest) = line.split_once("-->")?;
    // Where it goes on the screen comes after the end, in some.
    Some((moment(from.trim())?, moment(rest.split_whitespace().next()?)?))
}

/// The captions of a SubRip or a WebVTT, whichever it is, in order. What
/// cannot be understood is not there.
pub fn read(text: &str) -> Vec<Cue> {
    let web = text.trim_start().starts_with("WEBVTT");
    let mut out: Vec<Cue> = Vec::new();
    // In the text of the last one.
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some((from, to)) = times(line) {
            // The number of this one, where no empty line was left before it.
            if let Some(last) = out.last_mut().filter(|_| inside) {
                let (rest, n) = last.text.rsplit_once('\n').unwrap_or(("", &last.text));
                if n.bytes().all(|b| b.is_ascii_digit()) {
                    last.text = rest.into();
                }
            }
            out.push(Cue { from, to, text: String::new() });
            inside = true;
        } else if line.is_empty() {
            inside = false;
        } else if let Some(c) = out.last_mut().filter(|_| inside) {
            if !c.text.is_empty() {
                c.text.push('\n');
            }
            c.text += line;
        }
    }
    for c in &mut out {
        let plain = plain(&c.text, web);
        let rows = rows(&plain);
        // Two at most, as the editor has them.
        c.text = match rows.split_first() {
            Some((a, rest)) if !rest.is_empty() => format!("{a}\n{}", rest.join(" ")),
            _ => rows.concat(),
        };
    }
    out.retain(|c| c.to > c.from && !c.text.is_empty());
    out.sort_by_key(|c| c.from);
    out
}

/// What comes after a `<` is one of the formats' tags. A `<script>` is what
/// somebody said.
fn is_tag(s: &str) -> bool {
    let s = s.strip_prefix('/').unwrap_or(s);
    let name = &s[..s.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(s.len())];
    let known = ["i", "b", "u", "s", "font", "c", "v", "lang", "ruby", "rt"];
    let time = |t: &str| t.contains(':') && t.bytes().all(|b| b.is_ascii_digit() || b":.".contains(&b));
    s.starts_with('>') || s.split('>').next().is_some_and(time) || known.iter().any(|k| name.eq_ignore_ascii_case(k))
}

/// Without its tags: `<i>`, `<v Name>`, `<00:01.000>`, `{\an8}`.
fn plain(text: &str, web: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['<', '{']) {
        let (before, from) = rest.split_at(at);
        out += before;
        let (tag, end) = if from.starts_with('<') { (is_tag(&from[1..]), '>') } else { (from[1..].starts_with('\\'), '}') };
        rest = match from.find(end).filter(|_| tag) {
            Some(e) => &from[e + 1..],
            None => {
                out.push_str(&from[..1]);
                &from[1..]
            }
        };
    }
    out += rest;
    if web {
        for (name, is) in [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&lrm;", ""), ("&rlm;", ""), ("&amp;", "&")] {
            out = out.replace(name, is);
        }
    }
    out
}

/// Put `cues` in the clips that play then: with the ones there are (`add`) or
/// instead of the ones that are seen. What is past the end stays out. How
/// many lines they are now.
pub fn put(p: &mut Project, cues: &[Cue], add: bool) -> usize {
    let mut new: Vec<Line> = Vec::new();
    let spans = cut::spans(p);
    for c in cues {
        let first = new.len();
        for (i, (start, end)) in spans.iter().enumerate() {
            let (a, b) = (start.max(c.from as f64), end.min(c.to as f64));
            if b - a < 1.0 {
                continue;
            }
            let clip = p.timeline[i].clip;
            let (at, to) = (cut::in_clip(p, i, a).round() as u64, cut::in_clip(p, i, b).round() as u64);
            // The clip goes on where it was split, or plays again.
            match new[first..].iter_mut().find(|l| l.clip == clip && at <= l.at + l.len + 1 && to + 1 >= l.at) {
                Some(l) => (l.at, l.len) = (l.at.min(at), (l.at + l.len).max(to) - l.at.min(at)),
                None => new.push(Line { clip, at, len: to - at, text: c.text.clone(), own: true, ..Line::default() }),
            }
        }
    }
    // One that a repeated piece shows twice is twice in the file.
    let mut once: Vec<Line> = Vec::new();
    for l in new {
        let same = |o: &Line| o.clip == l.clip && o.text == l.text && o.at.abs_diff(l.at) < 20 && (o.at + o.len).abs_diff(l.at + l.len) < 20;
        if !once.iter().any(same) {
            once.push(l);
        }
    }
    let n = once.len();
    if n == 0 {
        return 0;
    }
    if !add {
        // One that is in what was cut out is not in the file: it stays.
        let seen: Vec<usize> = cut::shown(p, &p.captions.lines).iter().map(|s| s.item).collect();
        let mut i = 0;
        p.captions.lines.retain(|_| {
            i += 1;
            !seen.contains(&(i - 1))
        });
    }
    let c = &mut p.captions;
    c.lines.extend(once);
    c.lines.sort_by_key(|l| (l.clip, l.at));
    c.on = true;
    dress(c);
    n
}

/// How they look the first time.
fn dress(c: &mut Captions) {
    if c.size <= 0.0 {
        c.size = 0.05;
    }
    if c.color.is_empty() {
        c.color = "#ffffffff".into();
    }
    if c.entrance.is_empty() {
        c.entrance = "fade".into();
    }
}

#[cfg(test)]
mod tests {
    use super::super::project::{Clip, Piece};
    use super::*;

    fn cue(from: u64, to: u64, text: &str) -> Cue {
        Cue { from, to, text: text.into() }
    }
    fn line(clip: u32, at: u64, len: u64, text: &str) -> Line {
        Line { clip, at, len, text: text.into(), ..Line::default() }
    }
    fn project(pieces: &[(u32, u64, u64, f32)], lines: Vec<Line>) -> Project {
        let clip = |id| Clip { id, len: 60_000, width: 640, height: 400, ..Clip::default() };
        Project {
            clips: vec![clip(1), clip(2)],
            timeline: pieces.iter().map(|(clip, from, to, speed)| Piece { clip: *clip, from: *from, to: *to, speed: *speed, ..Piece::default() }).collect(),
            captions: Captions { on: true, lines, ..Captions::default() },
            ..Project::default()
        }
    }

    #[test]
    fn a_file_is_in_the_time_of_the_video() {
        // The first 10 s are cut out, then 10 s at double speed, then the other clip.
        let p = project(
            &[(1, 10_000, 20_000, 2.0), (2, 0, 5_000, 1.0)],
            vec![line(1, 2_000, 1_000, "gone"), line(1, 9_000, 2_000, "half"), line(1, 14_000, 2_000, "fast"), line(2, 1_000, 1_500, "other")],
        );
        assert_eq!(cues(&p), [cue(0, 500, "half"), cue(2_000, 3_000, "fast"), cue(6_000, 7_500, "other")]);
    }

    #[test]
    fn a_split_does_not_cut_a_caption_and_two_are_never_at_once() {
        let mut p = project(&[(1, 0, 3_000, 1.0), (1, 3_000, 9_000, 1.0)], vec![line(1, 2_000, 2_000, "one"), line(1, 3_500, 2_000, "two"), line(1, 8_000, 500, "  ")]);
        assert_eq!(cues(&p), [cue(2_000, 3_500, "one"), cue(3_500, 5_500, "two")]);
        p.timeline.clear();
        assert!(cues(&p).is_empty());
    }

    #[test]
    fn a_part_of_the_video_has_its_captions_from_its_start() {
        let mut p = project(&[(1, 0, 9_000, 1.0)], vec![line(1, 1_000, 500, "before"), line(1, 2_000, 2_000, "half"), line(1, 5_000, 1_000, "in"), line(1, 7_500, 1_000, "cut")]);
        p.export.srt = true;
        p.export.range = Some([3_000, 8_000]);
        let (file, text) = files(&p, Path::new("/v/a.mp4")).remove(0);
        assert_eq!((file, read(&text)), ("/v/a.srt".into(), vec![cue(0, 1_000, "half"), cue(2_000, 3_000, "in"), cue(4_500, 5_000, "cut")]));
    }

    #[test]
    fn a_picture_that_is_held_holds_its_caption() {
        let mut p = project(&[(1, 0, 9_000, 1.0)], vec![line(1, 2_000, 2_000, "one"), line(1, 5_000, 1_000, "two")]);
        cut::freeze(&mut p, 3_000.0, 1_500).unwrap();
        assert_eq!(cues(&p), [cue(2_000, 5_500, "one"), cue(6_500, 7_500, "two")]);
    }

    #[test]
    fn each_format_by_its_rules() {
        let all = [cue(1_234, 3_600_000, "¿Sí & <no>?\nDos"), cue(3_661_001, 3_662_000, "a --> b")];
        assert_eq!(
            write(Kind::Srt, &all),
            "1\n00:00:01,234 --> 01:00:00,000\n¿Sí & <no>?\nDos\n\n2\n01:01:01,001 --> 01:01:02,000\na → b\n"
        );
        assert_eq!(
            write(Kind::Vtt, &all),
            "WEBVTT\n\n1\n00:00:01.234 --> 01:00:00.000\n¿Sí &amp; &lt;no&gt;?\nDos\n\n2\n01:01:01.001 --> 01:01:02.000\na → b\n"
        );
        for k in [Kind::Srt, Kind::Vtt] {
            let back = read(&write(k, &all));
            assert_eq!((back.len(), &back[0], back[1].from), (2, &all[0], 3_661_001), "{k:?}");
        }
    }

    #[test]
    fn files_of_other_programs_are_read() {
        // Windows' ends of line, tags, a place, no empty line, three rows, no number.
        let srt = "\u{feff}1\r\n0:00:01,5 --> 0:00:02,75 X1:10 Y1:20\r\n{\\an8}<i>Hola</i> <font color=\"red\">tú</font>\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\na < b\r\nc\r\nd\r\n\r\n00:00:05,000 --> 00:00:04,000\r\nback\r\n\r\n4\r\n00:00:06,000 --> 00:00:07,000\r\n\r\n";
        assert_eq!(read(&text(srt.as_bytes())), [cue(1_500, 2_750, "Hola tú"), cue(3_000, 4_000, "a < b\nc d")]);
        let vtt = "WEBVTT - of something\nKind: captions\n\nSTYLE\n::cue { color: red }\n\nNOTE a note\nof two rows\n\nintro\n00:01.000 --> 00:02.000 line:0 align:start\n<v Ana>Hola &amp; <00:01.500>adiós\n\n01:00:00.000 --> 01:00:01.000\n1984\n";
        assert_eq!(read(vtt), [cue(1_000, 2_000, "Hola & adiós"), cue(3_600_000, 3_601_000, "1984")]);
        for bad in ["", "WEBVTT", "hola\nque tal", "1\n00:99:00,000 --> 00:99:01,000\nx", "1\nx --> y\nz", "a-->b"] {
            assert_eq!(read(bad), [], "{bad}");
        }
        // Spanish from an old Windows, and its UTF-16.
        assert_eq!(text(b"\xbfQu\xe9? \x93a\x94"), "¿Qué? “a”");
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("ñ1".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(text(&wide), "ñ1");
    }

    /// Code is said too: only the formats' own tags are taken out.
    #[test]
    fn a_script_is_not_a_tag() {
        for t in ["<script>alert(1)</script>", "Vec<u8> {a: 1}", "<b2> 3 > 2", "a <- b"] {
            let all = [cue(0, 1_000, t)];
            for k in [Kind::Srt, Kind::Vtt] {
                assert_eq!(read(&write(k, &all)), all, "{k:?}");
            }
        }
        assert_eq!(plain("</b><00:01.250>x<> <FONT size=\"2\">y</Font><c.red>z", true), "x yz");
    }

    #[test]
    fn what_goes_out_comes_back_where_it_was() {
        let lines = vec![line(1, 11_000, 2_000, "one\ntwo"), line(1, 14_000, 2_001, "fast"), line(2, 1_000, 1_500, "other")];
        let pieces = [(1, 10_000, 15_000, 2.0), (1, 15_000, 20_000, 2.0), (2, 0, 5_000, 1.0)];
        for kind in [Kind::Srt, Kind::Vtt] {
            let mut p = project(&pieces, lines.clone());
            let cues = read(&write(kind, &cues(&p)));
            assert_eq!(put(&mut p, &cues, false), 3);
            for (a, b) in p.captions.lines.iter().zip(&lines) {
                assert!(a.text == b.text && a.clip == b.clip && a.at.abs_diff(b.at) <= 2 && a.len.abs_diff(b.len) <= 3, "{a:?} {b:?}");
            }
            assert_eq!(p.captions.lines.len(), 3);
        }
    }

    #[test]
    fn they_replace_what_is_seen_or_go_with_it() {
        let own = vec![line(1, 1_000, 1_000, "cut out"), line(1, 12_000, 1_000, "seen")];
        // Listening to the video again does not write over them.
        let brought = |clip, at, len, text| Line { own: true, ..line(clip, at, len, text) };
        // The same piece twice.
        let mut p = project(&[(1, 10_000, 15_000, 1.0), (1, 10_000, 15_000, 1.0)], own);
        let mut q = p.clone();
        let new = [cue(500, 1_500, "new"), cue(5_500, 6_500, "new"), cue(99_000, 99_500, "past the end")];
        assert_eq!(put(&mut p, &new, false), 1);
        assert_eq!(p.captions.lines, [line(1, 1_000, 1_000, "cut out"), brought(1, 10_500, 1_000, "new")]);
        assert!(p.captions.size > 0.0 && !p.captions.entrance.is_empty());
        assert_eq!(put(&mut q, &new, true), 1);
        assert_eq!(q.captions.lines.len(), 3);
        // None that fits: nothing is lost.
        let before = q.clone();
        assert_eq!((put(&mut q, &new[2..], false), q == before), (0, true));
        // Over a cut it is one in each side.
        let mut r = project(&[(1, 0, 1_000, 1.0), (2, 4_000, 9_000, 1.0)], vec![]);
        put(&mut r, &[cue(500, 2_000, "both")], false);
        assert_eq!(r.captions.lines, [brought(1, 500, 500, "both"), brought(2, 4_000, 1_000, "both")]);
    }

    #[test]
    fn an_export_says_what_goes_beside_it() {
        let mut p = project(&[(1, 0, 9_000, 1.0)], vec![line(1, 0, 1_000, "a")]);
        let out = Path::new("/v/My video.v2.mp4");
        assert!(files(&p, out).is_empty() && !bare(&p));
        // Without a file they are always in the picture.
        p.export.bare = true;
        assert!(!bare(&p));
        (p.export.srt, p.export.vtt) = (true, true);
        let names: Vec<_> = files(&p, out).into_iter().map(|f| f.0).collect();
        assert_eq!(names, [Path::new("/v/My video.v2.srt"), Path::new("/v/My video.v2.vtt")]);
        assert!(bare(&p));
        p.export.format = "gif".into();
        assert!(files(&p, out).is_empty() && !bare(&p));
        p.export.format = "mp4".into();
        p.captions.on = false;
        assert!(files(&p, out).is_empty() && !bare(&p));
    }
}
