//! `nosbar rec export|frame|probe|zooms`: the renderer without a window.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::formats;
use super::super::project::{self, Project};

fn usage() -> &'static str {
    tr(
        "uso: nosbar rec export CARPETA [--out ARCHIVO] [--size WxH] [--fps N] [LOOK]\n\
           [--from MS] [--to MS] [--quality 1-100] [--codec h264|av1] [--colors N]\n\
           [--srt] [--vtt] [--no-burn]\n\
       nosbar rec frame CARPETA --at MS --out PNG [--size WxH] [LOOK]\n\
       nosbar rec probe ARCHIVO\n\
       nosbar rec zooms CARPETA [--clip ID]\n\
LOOK: [--format original|reels|square|feed|youtube|youtube4k]\n\
      [--layout fit|fill|stack]\n\
CARPETA es un proyecto (su carpeta o su project.json). ARCHIVO acaba en .mp4,\n\
.mov, .webm (AV1 y Opus) o .gif, y eso es lo que sale. --srt y --vtt dejan los\n\
subtítulos en un archivo junto al video, y --no-burn nada más ahí. probe\n\
escribe un video como clip y zooms los que pide el puntero, los dos en JSON.",
        "usage: nosbar rec export DIR [--out FILE] [--size WxH] [--fps N] [LOOK]\n\
           [--from MS] [--to MS] [--quality 1-100] [--codec h264|av1] [--colors N]\n\
           [--srt] [--vtt] [--no-burn]\n\
       nosbar rec frame DIR --at MS --out PNG [--size WxH] [LOOK]\n\
       nosbar rec probe FILE\n\
       nosbar rec zooms DIR [--clip ID]\n\
LOOK: [--format original|reels|square|feed|youtube|youtube4k]\n\
      [--layout fit|fill|stack]\n\
DIR is a project (its folder or its project.json). FILE ends in .mp4, .mov,\n\
.webm (AV1 and Opus) or .gif, and that is what it is. --srt and --vtt leave\n\
the captions in a file beside the video, and --no-burn only there. probe\n\
prints a video as a clip and zooms the ones the pointer asks for, both in\n\
JSON.",
    )
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// A project from its folder. One that was moved finds its own files.
fn load(at: &Path) -> Result<(Project, PathBuf), String> {
    let file = if at.is_dir() { at.join(project::FILE) } else { at.to_path_buf() };
    let file = std::path::absolute(&file).unwrap_or(file);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut p: Project = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let dir = file.parent().unwrap_or(Path::new("/")).to_path_buf();
    super::super::library::at_home(&mut p, &dir);
    Ok((p, dir))
}

#[derive(Default)]
struct Args {
    at: Option<PathBuf>,
    out: Option<PathBuf>,
    ms: Option<u64>,
    size: Option<(u32, u32)>,
    fps: Option<f32>,
    clip: Option<u32>,
    format: Option<String>,
    layout: Option<String>,
    srt: bool,
    vtt: bool,
    bare: bool,
    from: Option<u64>,
    to: Option<u64>,
    quality: Option<f32>,
    codec: Option<String>,
    colors: Option<u32>,
}

impl Args {
    /// `p` in the format and the layout that were asked for.
    fn look(&self, p: &mut Project) {
        if let Some(f) = &self.format {
            formats::choose(p, f);
        }
        if let Some(l) = &self.layout {
            p.frame.layout.clone_from(l);
        }
    }
}

fn parse(words: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = words.iter();
    while let Some(w) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{w}: missing value"));
        let bad = |what: &str| format!("{w}: expected {what}");
        match w.as_str() {
            "--out" | "-o" => a.out = Some(val()?.into()),
            "--at" => a.ms = Some(val()?.parse().map_err(|_| bad("milliseconds"))?),
            "--fps" => a.fps = Some(val()?.parse().ok().filter(|f| (1.0..=240.0).contains(f)).ok_or_else(|| bad("1 to 240"))?),
            "--from" => a.from = Some(val()?.parse().map_err(|_| bad("milliseconds"))?),
            "--to" => a.to = Some(val()?.parse().map_err(|_| bad("milliseconds"))?),
            "--quality" => a.quality = Some(val()?.parse().ok().filter(|q| (1.0..=100.0).contains(q)).ok_or_else(|| bad("1 to 100"))?),
            "--colors" => a.colors = Some(val()?.parse().ok().filter(|n| (4..=256).contains(n)).ok_or_else(|| bad("4 to 256"))?),
            "--codec" => {
                a.codec = Some(match val()?.as_str() {
                    "h264" => String::new(),
                    "av1" => "av1".into(),
                    _ => return Err(bad("h264 or av1")),
                })
            }
            "--clip" => a.clip = Some(val()?.parse().map_err(|_| bad("a number"))?),
            "--format" => a.format = Some(val()?.clone()).filter(|f| formats::PRESETS.iter().any(|p| p.name == f)).ok_or_else(|| bad("a format")).map(Some)?,
            "--layout" => a.layout = Some(val()?.clone()).filter(|l| ["fit", "fill", "stack"].contains(&l.as_str())).ok_or_else(|| bad("fit, fill or stack")).map(Some)?,
            "--size" => {
                let (w, h) = val()?.split_once('x').ok_or_else(|| bad("WxH"))?;
                let side = |s: &str| s.parse().ok().filter(|n| *n <= 8192).ok_or_else(|| bad("WxH"));
                a.size = Some((side(w)?, side(h)?));
            }
            "--srt" => a.srt = true,
            "--vtt" => a.vtt = true,
            "--no-burn" => a.bare = true,
            o if o.starts_with('-') => return Err(format!("unknown argument {o}\n{}", usage())),
            _ if a.at.is_none() => a.at = Some(w.into()),
            _ => return Err(format!("one at a time ({w})")),
        }
    }
    Ok(a)
}

/// What a file of this name has to be; None: it does not say.
fn kind(out: &Path) -> Result<Option<&'static str>, String> {
    let Some(ext) = out.extension().map(|e| e.to_string_lossy().to_lowercase()) else { return Ok(None) };
    match ext.as_str() {
        "m4v" => Ok(Some("mp4")),
        e => ["mp4", "mov", "webm", "gif"].into_iter().find(|k| *k == e).map(Some).ok_or_else(|| format!(".{ext}: expected .mp4, .mov, .webm or .gif")),
    }
}

fn export(a: Args, at: &Path) -> Result<(), String> {
    let (mut p, dir) = load(at)?;
    a.look(&mut p);
    let out = a.out.unwrap_or_else(|| dir.with_extension(p.export.ext()));
    let kind = kind(&out)?.unwrap_or(p.export.ext());
    // A format asked for here has its size for each.
    if a.format.is_some() {
        formats::encode(&mut p, kind);
    } else {
        p.export.format = kind.into();
    }
    if let Some((w, h)) = a.size {
        (p.export.width, p.export.height) = (w, h);
    }
    if let Some(f) = a.fps {
        p.export.fps = f;
    }
    (p.export.srt, p.export.vtt, p.export.bare) = (p.export.srt || a.srt, p.export.vtt || a.vtt, p.export.bare || a.bare);
    if a.bare && p.export.beside().is_empty() {
        return Err("--no-burn: --srt or --vtt".into());
    }
    if let Some(q) = a.quality {
        p.export.quality = q / 100.0;
    }
    if let Some(n) = a.colors {
        p.export.gif_colors = n;
    }
    if let Some(c) = a.codec {
        p.export.codec = c;
    }
    if a.from.is_some() || a.to.is_some() {
        // One of them: the other end is the project's, or the video's.
        let own = p.export.range.unwrap_or([0, u64::MAX]);
        let (from, to) = (a.from.unwrap_or(own[0]), a.to.unwrap_or(own[1]));
        if from >= to || from >= super::length(&p) {
            return Err(format!("nothing from {from} to {to} ms: the video lasts {} ms", super::length(&p)));
        }
        p.export.range = Some([from, to]);
    }
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only stores to an atomic.
        unsafe { libc::signal(sig, stop as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
    // SAFETY: ffmpeg going away is an error to be told, not a signal.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let last = std::cell::Cell::new(u32::MAX);
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let progress = |v: f32| {
        let now = (v * 100.0) as u32;
        if last.replace(now) != now && (tty || now.is_multiple_of(10)) {
            if tty { eprint!("\r{now} %") } else { eprintln!("{now} %") }
        }
    };
    let done = super::export(&p, &out, &progress, &STOP);
    if tty {
        eprintln!();
    }
    done?;
    super::super::library::went_out(&dir, &out);
    println!("{}", out.display());
    Ok(())
}

fn run(verb: &str, words: &[String]) -> Result<(), String> {
    let a = parse(words)?;
    let at = a.at.clone().ok_or_else(usage)?;
    match verb {
        "export" => export(a, &at),
        "frame" => {
            let (mut p, _) = load(&at)?;
            a.look(&mut p);
            let (ms, out) = (a.ms.ok_or("frame: --at MS")?, a.out.ok_or("frame: --out PNG")?);
            super::matte::prepare(&super::unmatted(&p), false, &|_| {}, &STOP)?;
            let mut r = super::Renderer::new(&p);
            r.exact(ms, a.size.unwrap_or((u32::MAX, u32::MAX))).save_png(&out).map_err(|e| format!("{}: {e}", out.display()))
        }
        "probe" => {
            println!("{}", serde_json::to_string_pretty(&super::probe(&at)?).map_err(|e| e.to_string())?);
            Ok(())
        }
        _ => {
            let (p, _) = load(&at)?;
            let ids: Vec<u32> = a.clip.map_or_else(|| p.clips.iter().map(|c| c.id).collect(), |c| vec![c]);
            let scale = crate::services::prefs::get().recorder.zoom;
            let all: Vec<_> = ids.iter().flat_map(|c| super::suggest(&p, *c, scale)).collect();
            println!("{}", serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?);
            Ok(())
        }
    }
}

/// None if the verb is not one of these.
pub fn main(args: &[String]) -> Option<ExitCode> {
    let verb = args.first()?.as_str();
    if !matches!(verb, "export" | "frame" | "probe" | "zooms") {
        return None;
    }
    let help = args[1..].iter().any(|a| matches!(a.as_str(), "-h" | "--help"));
    let done = if help {
        println!("{}", usage());
        Ok(())
    } else {
        run(verb, &args[1..])
    };
    Some(match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: rec {verb}: {}", crate::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_its_arguments() {
        let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let a = parse(&words("dir --at 1500 --out x.png --size 960x600")).unwrap();
        assert_eq!((a.at, a.ms, a.out, a.size), (Some("dir".into()), Some(1500), Some("x.png".into()), Some((960, 600))));
        let a = parse(&words("dir --format reels --layout fill")).unwrap();
        assert_eq!((a.format.as_deref(), a.layout.as_deref()), (Some("reels"), Some("fill")));
        let a = parse(&words("dir --srt --no-burn")).unwrap();
        assert_eq!((a.srt, a.vtt, a.bare), (true, false, true));
        let a = parse(&words("dir --from 1500 --to 4000 --quality 60 --codec h264 --colors 64")).unwrap();
        assert_eq!((a.from, a.to, a.quality, a.codec.as_deref(), a.colors), (Some(1500), Some(4000), Some(60.0), Some(""), Some(64)));
        for bad in ["dir --at", "dir --at soon", "dir --size 12", "dir --fps 0", "dir --format cinema", "dir --layout wide", "dir --from x", "dir --quality 0", "dir --codec hevc", "dir --colors 1", "a b", "dir --what"] {
            assert!(parse(&words(bad)).is_err(), "{bad}");
        }
        let of = |s: &str| kind(Path::new(s));
        assert_eq!((of("a.webm"), of("b/A.MP4"), of("a.m4v"), of("a")), (Ok(Some("webm")), Ok(Some("mp4")), Ok(Some("mp4")), Ok(None)));
        // Never one thing under the name of another.
        assert!(of("a.mkv").is_err() && of("a.b.avi").is_err());
        assert!(main(&words("start")).is_none() && main(&[]).is_none());
    }
}
