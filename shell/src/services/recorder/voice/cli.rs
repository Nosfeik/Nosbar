//! `nosbar rec captions`: the captions of a recording, without its editor:
//! from what is said in it, from a file or to one.

use super::super::project::{Line, Project, FILE};
use super::super::{spoken, subs};
use crate::settings::tr;
use serde_json::Value;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

fn usage() -> &'static str {
    tr(
        "uso: nosbar rec captions CARPETA [--model tiny|base|small|medium|turbo] [--language es|en|…|auto] [--translate] [--clip ID]\n\
       nosbar rec captions CARPETA --in ARCHIVO [--add]\n\
       nosbar rec captions CARPETA --out ARCHIVO\n\
ARCHIVO es .srt o .vtt, en el tiempo del video. --in reemplaza los subtítulos\n\
que hay, o los agrega (--add). --translate escribe en inglés lo que se dice en\n\
otro idioma (no con turbo).",
        "usage: nosbar rec captions DIR [--model tiny|base|small|medium|turbo] [--language es|en|…|auto] [--translate] [--clip ID]\n\
       nosbar rec captions DIR --in FILE [--add]\n\
       nosbar rec captions DIR --out FILE\n\
FILE is .srt or .vtt, in the time of the video. --in takes the place of the\n\
captions there are, or goes with them (--add). --translate writes in English\n\
what is said in another language (not with turbo).",
    )
}

#[derive(Debug, PartialEq, Default)]
struct Asked {
    dir: PathBuf,
    model: Option<String>,
    language: Option<String>,
    translate: bool,
    clip: Option<u32>,
    file: Option<PathBuf>,
    add: bool,
    out: Vec<PathBuf>,
}

impl Asked {
    /// They are made from the sound: unless it is only about a file.
    fn listens(&self) -> bool {
        self.model.is_some() || self.language.is_some() || self.translate || self.clip.is_some() || self.file.is_none() && self.out.is_empty()
    }
}

fn parse(args: &[String]) -> Option<Asked> {
    let mut a = Asked::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (name, mut value) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = || value.take().or_else(|| it.next().cloned());
        match name {
            "--model" => a.model = Some(value()?),
            "--language" => a.language = Some(value().filter(|l| super::tongues::CODES.contains(&l.as_str()))?),
            "--translate" => a.translate = true,
            "--clip" => a.clip = Some(value()?.parse().ok()?),
            "--in" => a.file = Some(value()?.into()),
            "--add" => a.add = true,
            "--out" => a.out.push(PathBuf::from(value()?)),
            _ if name.starts_with('-') || !a.dir.as_os_str().is_empty() => return None,
            _ => a.dir = arg.into(),
        }
    }
    let files = a.out.iter().all(|f| subs::Kind::of(f).is_some()) && (a.file.is_some() || !a.add) && !(a.file.is_some() && a.listens());
    (files && !a.dir.as_os_str().is_empty()).then_some(a)
}

pub fn main(args: &[String]) -> ExitCode {
    // The language of what it says.
    crate::settings::install(crate::settings::load());
    let Some(asked) = parse(args) else {
        eprintln!("{}", usage());
        return ExitCode::from(2);
    };
    match run(asked) {
        Ok(n) => {
            println!("{n} {}", tr("subtítulos", "captions"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("nosbar: {}", crate::i18n::errors::said(&e));
            ExitCode::FAILURE
        }
    }
}

fn run(asked: Asked) -> Result<usize, String> {
    let (listens, out) = (asked.listens(), asked.out.clone());
    let dir = if asked.dir.ends_with(FILE) { asked.dir.parent().map(Path::to_path_buf).unwrap_or_default() } else { asked.dir.clone() };
    let mut n = 0;
    if let Some(from) = &asked.file {
        n = bring(&dir.join(FILE), from, asked.add)?;
    }
    if listens {
        n = hear(asked)?;
    }
    if !out.is_empty() {
        let p: Project = serde_json::from_value(read(&dir.join(FILE))?).map_err(|e| format!("{FILE}: {e}"))?;
        for to in &out {
            n = subs::save(&p, to)?;
        }
    }
    Ok(n)
}

/// The captions of a file in the project.
fn bring(file: &Path, from: &Path, add: bool) -> Result<usize, String> {
    let cues = subs::open(from)?;
    let mut now = read(file)?;
    let mut p: Project = serde_json::from_value(now.clone()).map_err(|e| format!("{}: {e}", file.display()))?;
    let n = subs::put(&mut p, &cues, add);
    if n == 0 {
        return Err(tr("ninguno cae en el video", "none of them fall within the video").into());
    }
    // Only that changes, whatever else is there.
    let (Some(all), Ok(captions)) = (now.as_object_mut(), serde_json::to_value(&p.captions)) else { return Err(FILE.into()) };
    let had = all.entry("captions").or_insert_with(|| serde_json::json!({}));
    if let (Some(had), Value::Object(new)) = (had.as_object_mut(), captions) {
        had.extend(new);
    }
    store(file, &now)?;
    Ok(n)
}

fn store(file: &Path, p: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    if crate::services::guard::may_write(file) {
        crate::settings::write_atomic(file, text + "\n")?;
    }
    Ok(())
}

fn hear(asked: Asked) -> Result<usize, String> {
    // The project can be given too.
    let dir = if asked.dir.ends_with(FILE) { asked.dir.parent().map(Path::to_path_buf).unwrap_or_default() } else { asked.dir };
    let file = dir.join(FILE);
    let mut p: Project = serde_json::from_value(read(&file)?).map_err(|e| format!("{}: {e}", file.display()))?;
    // A folder that was moved.
    super::super::library::at_home(&mut p, &std::path::absolute(&dir).unwrap_or_else(|_| dir.clone()));
    let set = crate::settings::current();
    let or = |given: Option<String>, had: &str, key: &str| given.unwrap_or_else(|| if had.is_empty() { set.s(key) } else { had.to_owned() });
    let model = or(asked.model, &p.captions.model, "recorder.captions.model");
    let language = or(asked.language, &p.captions.language, "recorder.captions.language");
    if asked.translate && !super::fetch::Model::named(&model)?.translates() {
        return Err(format!("{model}: {}", tr("ese modelo no traduce", "that model does not translate")));
    }
    p.captions.english |= asked.translate;
    // Without a clip, all the ones that have sound.
    let clips: Vec<u32> = match asked.clip {
        Some(c) => vec![c],
        None => p.clips.iter().filter(|c| c.mic.or(c.system).is_some()).map(|c| c.id).collect(),
    };
    if clips.is_empty() {
        return Err(tr("la grabación no tiene sonido", "the recording has no audio").into());
    }
    let (stop, live) = (AtomicBool::new(false), std::io::stderr().is_terminal());
    let mut lines = Vec::new();
    for (i, clip) in clips.iter().enumerate() {
        let shown = std::cell::Cell::new(-1);
        let made = super::transcribe(&p, *clip, &model, &language, &|f| {
            let percent = ((i as f32 + f) / clips.len() as f32 * 100.0) as i32;
            // In a log, one in ten.
            if percent != shown.get() && (live || percent / 10 != shown.get() / 10 || shown.get() < 0) {
                shown.set(percent);
                let _ = if live { write!(std::io::stderr(), "\r{percent:3} %") } else { writeln!(std::io::stderr(), "{percent} %") };
            }
        }, &stop);
        if live {
            eprintln!();
        }
        lines.extend(made?);
    }
    // As the file is now: the editor may have written it meanwhile.
    let mut now = read(&file)?;
    put(&mut now, &clips, &lines, &model, &language)?;
    if asked.translate {
        now["captions"]["english"] = true.into();
    }
    store(&file, &now)?;
    Ok(lines.len())
}

fn read(file: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))
}

/// The captions of `clips` are these now, and they are on. The rest of the
/// project stays as it is, even what this version doesn't know.
fn put(project: &mut Value, clips: &[u32], lines: &[Line], model: &str, language: &str) -> Result<(), String> {
    let odd = || format!("{FILE}: {}", tr("no es un proyecto", "not a project"));
    let captions = project.as_object_mut().ok_or_else(odd)?.entry("captions").or_insert_with(|| serde_json::json!({}));
    let captions = captions.as_object_mut().ok_or_else(odd)?;
    let mut all: Vec<Line> = captions.get("lines").and_then(|l| serde_json::from_value(l.clone()).ok()).unwrap_or_default();
    for clip in clips {
        spoken::again(&mut all, *clip, lines.iter().filter(|l| l.clip == *clip).cloned().collect());
    }
    all.sort_by_key(|l| (l.clip, l.at));
    captions.insert("lines".into(), serde_json::to_value(all).map_err(|e| e.to_string())?);
    captions.insert("on".into(), true.into());
    captions.insert("model".into(), model.into());
    captions.insert("language".into(), language.into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for() {
        let ask = |a: &str| parse(&a.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(ask("/r"), Some(Asked { dir: "/r".into(), ..Asked::default() }));
        let all = Some(Asked { dir: "/r".into(), model: Some("tiny".into()), language: Some("es".into()), clip: Some(2), ..Asked::default() });
        assert_eq!(ask("--model tiny /r --language=es --clip 2"), all);
        let a = ask("/r --language ja --translate").unwrap();
        assert!(a.translate && a.listens() && a.language.as_deref() == Some("ja"));
        for bad in ["", "--model", "/r --clip x", "/r /s", "/r --fast", "/r --language xx"] {
            assert_eq!(ask(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_file_is_only_a_file_unless_it_is_also_made() {
        let ask = |a: &str| parse(&a.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        let a = ask("/r --out a.srt --out b.VTT").unwrap();
        assert_eq!((a.listens(), a.out.len()), (false, 2));
        assert!(ask("/r --out a.srt --model tiny").unwrap().listens());
        let a = ask("/r --in a.srt --add --out b.srt").unwrap();
        assert!(!a.listens() && a.add && a.file == Some("a.srt".into()));
        for bad in ["/r --out a.txt", "/r --add", "/r --in a.srt --model tiny", "/r --in"] {
            assert_eq!(ask(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_file_comes_in_and_goes_out() {
        let dir = std::env::temp_dir().join(format!("nosbar-subs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = serde_json::json!({
            "later": 1, "clips": [{"id": 1, "len": 10_000}], "timeline": [{"clip": 1, "from": 2_000, "to": 10_000, "speed": 2.0}],
            "captions": {"odd": 2, "font": "Inter", "lines": [{"clip": 1, "at": 3_000, "len": 500, "text": "old"}]}
        });
        std::fs::write(dir.join(FILE), project.to_string()).unwrap();
        let (srt, vtt) = (dir.join("in.srt"), dir.join("out.vtt"));
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nnuevo\n").unwrap();
        let words = |a: &[&str]| parse(&a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()).unwrap();
        let (at, srt, vtt) = (dir.to_str().unwrap(), srt.to_str().unwrap(), vtt.to_str().unwrap());
        assert_eq!(run(words(&[at, "--in", srt, "--out", vtt])), Ok(1));
        assert_eq!(std::fs::read_to_string(vtt).unwrap(), "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.000\nnuevo\n");
        let now = read(&dir.join(FILE)).unwrap();
        assert_eq!((&now["later"], &now["captions"]["odd"], &now["captions"]["font"]), (&1.into(), &2.into(), &"Inter".into()));
        assert_eq!((&now["captions"]["lines"][0]["at"], &now["captions"]["lines"][0]["len"]), (&4_000.into(), &2_000.into()));
        assert_eq!(run(words(&[at, "--in", srt, "--add"])), Ok(1));
        assert_eq!(read(&dir.join(FILE)).unwrap()["captions"]["lines"].as_array().unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_captions_of_the_clip_change() {
        let line = |clip, at, text: &str| Line { clip, at, len: 10, text: text.into(), ..Line::default() };
        let mut p = serde_json::json!({
            "later": 1, "clips": [{"id": 1}],
            "captions": {"on": false, "font": "Inter", "lines": [line(1, 0, "old"), line(2, 5, "another")]}
        });
        put(&mut p, &[1], &[line(1, 3, "new")], "tiny", "es").unwrap();
        assert_eq!((&p["later"], &p["captions"]["font"], &p["captions"]["on"]), (&1.into(), &"Inter".into(), &true.into()));
        let now: Project = serde_json::from_value(p).unwrap();
        assert_eq!(now.captions.lines, [line(1, 3, "new"), line(2, 5, "another")]);
        assert_eq!((now.captions.model.as_str(), now.captions.language.as_str()), ("tiny", "es"));
        // What was written by hand stays with what is heard now.
        let own = Line { own: true, ..line(1, 50, "mine") };
        let mut p = serde_json::json!({"captions": {"lines": [line(1, 0, "old"), own]}});
        put(&mut p, &[1], &[line(1, 200, "new")], "tiny", "es").unwrap();
        let now: Project = serde_json::from_value(p).unwrap();
        assert_eq!(now.captions.lines, [own, line(1, 200, "new")]);
        // One without captions yet, and what is no project.
        let mut p = serde_json::json!({});
        put(&mut p, &[1], &[], "tiny", "es").unwrap();
        assert!(put(&mut serde_json::json!([]), &[1], &[], "", "").is_err());
        assert!(put(&mut serde_json::json!({"captions": 3}), &[1], &[], "", "").is_err());
    }
}
