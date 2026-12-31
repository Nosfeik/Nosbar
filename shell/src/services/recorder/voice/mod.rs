//! Captions from the speech of a recording, made in this machine: Whisper in
//! plain Rust. Nothing of it is in memory, nor any thread, until
//! `transcribe` is called and after it returns.

mod audio;
pub mod cli;
mod decode;
pub(super) mod fetch;
mod lines;
pub(super) mod math;
mod mel;
mod model;
mod net;
pub mod shop;
mod text;
pub mod tongues;

use super::project::{Clip, Line, Project};
use super::render::clean;
use crate::settings::{tr, Settings};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Name, size in bytes and whether it is here already.
pub fn models() -> Vec<(String, u64, bool)> {
    fetch::MODELS.iter().map(|m| (m.name.to_owned(), m.bytes, m.here())).collect()
}

/// The captions of what is said in `clip`, in its own time and in order. It
/// downloads the `model` ("" for the one in the settings) if it isn't here.
/// `language`: one of `tongues`, or "auto". They come in English if the
/// project says so (`Captions::english`). `progress` gets 0..1, in this thread;
/// `stop` ends it at once and leaves nothing half done (a download goes on
/// from where it was the next time).
pub fn transcribe(p: &Project, clip: u32, model: &str, language: &str, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<Vec<Line>, String> {
    let clip = p.clips.iter().find(|c| c.id == clip).ok_or_else(|| format!("{} {clip}", tr("no hay clip", "no clip")))?;
    let track = clip.mic.or(clip.system).ok_or(tr("el clip no tiene sonido", "the clip has no audio"))?;
    let file = video(clip);
    if !file.is_file() {
        return Err(format!("{}: {}", file.display(), tr("no existe", "not found")));
    }
    // Without most of the noise, if it is taken away. What cannot be cleaned
    // is listened to as it is.
    let copy = clip.mic.and_then(|_| clean::for_words(clip).unwrap_or_default());
    let (file, track) = copy.map_or((file, track), |f| (f, 0));
    let set = settings();
    let asked = if model.is_empty() { set.s("recorder.captions.model") } else { model.to_owned() };
    let model = fetch::Model::named(&asked)?;
    let english = p.captions.english && model.translates();
    let threads = threads(set.get("recorder.captions.threads").as_int().unwrap_or(0));
    // Half of it for the download, when there is one.
    let first = if model.here() { 0.0 } else { 0.5 };
    let path = model.get(&|f| progress(f * first), stop)?;
    let len = clip.len as f32 / 1000.0;
    let (tell, told) = std::sync::mpsc::channel::<f32>();
    let words = std::thread::scope(|s| {
        // In threads of its own, after whatever the user is doing: this one
        // may be the editor's.
        let work = std::thread::Builder::new().name("captions".into()).spawn_scoped(s, || {
            let tell = tell;
            last();
            let said = hear(&path, &file, track, threads, (language, english), &|s| tell.send(s).unwrap_or(()), stop);
            // The model is a big part of what the process has.
            unsafe { libc::malloc_trim(0) };
            said
        });
        let work = work.map_err(|e| e.to_string())?;
        for s in told {
            progress(first + (1.0 - first) * if len > 0.0 { (s / len).min(1.0) } else { 0.0 });
        }
        work.join().map_err(|_| tr("fallaron los subtítulos", "the captions failed").to_owned())?
    })?;
    if stop.load(Relaxed) {
        return Err(fetch::stopped());
    }
    progress(1.0);
    Ok(lines::lines(&words, clip.id, clip.len))
}

fn hear(model: &Path, file: &Path, track: u32, threads: usize, (language, english): (&str, bool), done: &dyn Fn(f32), stop: &AtomicBool) -> Result<Vec<decode::Word>, String> {
    let bad = |e: String| format!("{}: {e}", model.display());
    let from = std::fs::File::open(model).map_err(|e| bad(e.to_string()))?;
    let mut sound = audio::Sound::open(file, track)?;
    let read = model::File::read(std::io::BufReader::new(from)).map_err(bad)?;
    let mut l = decode::Listener::new(read).map_err(bad)?;
    let pool = math::Pool::new(threads, last);
    l.listen(&pool, &mut sound, language, english, done, stop).map_err(|e| match e {
        decode::Failed::Stopped => fetch::stopped(),
        decode::Failed::Because(e) => e,
    })
}

/// As they are on disk: this can be any thread of any process, and `load`
/// would tell the bar that it has already seen what somebody wrote there.
pub(super) fn settings() -> Settings {
    let mut s = Settings::builtin();
    if let Ok(text) = std::fs::read_to_string(crate::settings::path()) {
        s.apply_user(&text, &mut Vec::new());
    }
    s
}

/// A program that ends if this thread does: nobody is left writing to a file
/// that the next one wants.
fn helper(program: &str) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    let mut c = crate::services::util::command(program);
    // SAFETY: a plain system call, in the child.
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    c
}

/// This thread, behind the rest.
fn last() {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
}

/// 0: half of the machine's.
fn threads(set: i64) -> usize {
    let all = std::thread::available_parallelism().map_or(2, |n| n.get());
    usize::try_from(set).ok().filter(|n| *n > 0).unwrap_or(all / 2).clamp(1, all)
}

fn video(c: &Clip) -> PathBuf {
    // An absolute `file` stands alone.
    Path::new(&c.dir).join(&c.file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_heard_says_why() {
        let clip = Clip { id: 3, dir: "/nowhere".into(), file: "screen.mkv".into(), mic: Some(0), ..Clip::default() };
        let mute = Clip { id: 4, mic: None, ..clip.clone() };
        let p = Project { clips: vec![clip, mute], ..Project::default() };
        let no = AtomicBool::new(false);
        let why = |c| transcribe(&p, c, "tiny", "auto", &|_| panic!("nothing was done"), &no).unwrap_err();
        assert!(why(1).contains('1'));
        assert!(why(3).starts_with("/nowhere/screen.mkv"));
        assert_eq!(why(4), tr("el clip no tiene sonido", "the clip has no audio"));
    }

    #[test]
    fn half_of_the_cores_unless_told() {
        let all = std::thread::available_parallelism().unwrap().get();
        assert_eq!((threads(0), threads(1), threads(9999)), ((all / 2).max(1), 1, all));
        assert_eq!(models().iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["tiny", "base", "small", "medium", "turbo"]);
    }

    /// `NOSBAR_SPEECH`: whisper.cpp's sample, `jfk.wav`. The model is taken
    /// from its place in `XDG_DATA_HOME`.
    #[test]
    #[ignore = "needs a model of 78 MB and a recording"]
    fn a_known_speech() {
        let file = std::env::var("NOSBAR_SPEECH").expect("NOSBAR_SPEECH");
        let clip = Clip { file, system: Some(0), len: 11_000, ..Clip::default() };
        let p = Project { clips: vec![clip], ..Project::default() };
        let done = std::cell::RefCell::new(vec![]);
        let l = transcribe(&p, 0, "tiny", "auto", &|f| done.borrow_mut().push(f), &AtomicBool::new(false)).unwrap();
        let text = l.iter().map(|l| l.text.replace('\n', " ")).collect::<Vec<_>>().join(" ").to_lowercase().replace([',', '.'], "");
        assert_eq!(text, "and so my fellow americans ask not what your country can do for you ask what you can do for your country");
        assert!(l.windows(2).all(|w| w[0].at + w[0].len <= w[1].at) && l.iter().all(|l| l.at + l.len <= 11_000), "{l:?}");
        // "ask not" comes after a second of silence, at 3.3 s.
        assert!(l.iter().any(|l| l.text.starts_with("ask not") && l.at.abs_diff(3300) < 150), "{l:?}");
        let done = done.into_inner();
        assert!(done.is_sorted() && done.last() == Some(&1.0));
        assert_eq!(transcribe(&p, 0, "tiny", "auto", &|_| {}, &AtomicBool::new(true)), Err(fetch::stopped()));
    }

    /// As the editor does it: the threads, the memory and the wait are what
    /// is left when it is told to stop.
    #[test]
    #[ignore = "needs a model of 148 MB and a recording"]
    fn it_stops_at_once_and_leaves_nothing() {
        let of = |file: &str, key: &str| -> u64 {
            let all = std::fs::read_to_string(file).unwrap();
            all.lines().find(|l| l.starts_with(key)).unwrap().split_whitespace().nth(1).unwrap().parse().unwrap()
        };
        let now = || (of("/proc/self/status", "Threads:"), of("/proc/self/status", "VmRSS:") / 1024);
        let file = std::env::var("NOSBAR_SPEECH").expect("NOSBAR_SPEECH");
        let p = Project { clips: vec![Clip { file, system: Some(0), len: 11_000, ..Clip::default() }], ..Project::default() };
        let before = now();
        for wait in [0, 20, 60, 150, 250, 400] {
            let stop = AtomicBool::new(false);
            let (said, late) = std::thread::scope(|s| {
                let work = s.spawn(|| (transcribe(&p, 0, "base", "auto", &|_| {}, &stop), std::time::Instant::now()));
                std::thread::sleep(std::time::Duration::from_millis(wait));
                stop.store(true, Relaxed);
                let at = std::time::Instant::now();
                let (said, end) = work.join().unwrap();
                (said, end.saturating_duration_since(at))
            });
            println!("stopped after {wait} ms: {} ms later, {:?}", late.as_millis(), said.as_ref().map(Vec::len));
            assert_eq!(said, Err(fetch::stopped()));
            assert!(late.as_millis() < 700, "{late:?}");
        }
        assert!(!transcribe(&p, 0, "base", "auto", &|_| {}, &AtomicBool::new(false)).unwrap().is_empty());
        let after = now();
        println!("threads and MB before {before:?}, after {after:?}");
        assert!(after.0 <= before.0 && after.1 < before.1 + 40);
    }
}
