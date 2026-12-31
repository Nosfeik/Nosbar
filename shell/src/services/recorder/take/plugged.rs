//! The microphone and the camera of the settings when they are not plugged in:
//! it is recorded all the same, with what there is, and that is said once. The
//! setting stays, so they are back when they are plugged in.

use std::sync::Mutex;

use super::answers;
use super::camera::{devices, Device};
use super::engine::Options;
use super::look::Want;
use crate::services::sound;
use crate::settings::tr;

/// What is said: what it is recorded with, and what is not here.
#[derive(Clone, Debug, PartialEq)]
struct Note {
    title: String,
    body: String,
}

/// The place of each one in `SAID`.
const MIC: usize = 0;
const CAMERA: usize = 1;

/// How many seconds it waits when there is something to read: it must not be
/// in the video.
pub const READ: u8 = 3;

/// Puts in `o` what there is of what it asks for, and says what is missing.
/// True: there is something to read on the screen.
pub fn settle(o: &mut Options) -> bool {
    let mut news = false;
    // A sound server that says nothing takes nothing away.
    if let Some((wanted, (all, usual))) = o.mic.clone().zip(sound::microphones()) {
        let (now, note) = microphone(&wanted, &all, &usual);
        o.mic = now;
        news |= tell(MIC, "audio-input-microphone", note);
    }
    if let Some(wanted) = o.camera.take() {
        let (now, note) = camera(&wanted.device, &devices());
        o.camera = now.map(|device| Want { device, ..wanted });
        news |= tell(CAMERA, "camera", note);
    }
    news
}

/// The microphone that is recorded for `wanted`, without a word about it.
pub fn mic(wanted: &str) -> Option<String> {
    let Some((all, usual)) = sound::microphones() else { return Some(wanted.into()) };
    microphone(wanted, &all, &usual).0
}

/// It is there, but gives no picture: another program may have it.
pub fn no_camera() -> bool {
    tell(CAMERA, "camera", Some(Note { title: without_camera(), body: String::new() }))
}

/// The source to record for `wanted`; empty is the default one, `usual`.
/// `all`: their names for the sound server and for people.
fn microphone(wanted: &str, all: &[(String, String)], usual: &str) -> (Option<String>, Option<Note>) {
    let body = if wanted.is_empty() { String::new() } else { away(&sound::absent(wanted), tr("no está conectado", "is not connected")) };
    let Some(now) = all.iter().find(|m| m.0 == usual).or(all.first()) else {
        return (None, Some(Note { title: tr("Grabando sin micrófono", "Recording without a microphone").into(), body }));
    };
    if wanted.is_empty() || all.iter().any(|m| m.0 == wanted) {
        return (Some(wanted.into()), None);
    }
    // What the system calls its microphone may be the sound of its speakers.
    let name = if now.0 == usual { String::new() } else { now.0.clone() };
    (Some(name), Some(Note { title: format!("{} {}", tr("Grabando con", "Recording with"), now.1), body }))
}

/// The path of `wanted`, a name or a path; empty is the first one. Another one
/// is not turned on in place of one that was chosen.
fn camera(wanted: &str, all: &[Device]) -> (Option<String>, Option<Note>) {
    let found = if wanted.is_empty() { all.first() } else { all.iter().find(|d| d.name == wanted || d.path == wanted) };
    if let Some(d) = found {
        return (Some(d.path.clone()), None);
    }
    let body = if wanted.is_empty() { String::new() } else { away(wanted, tr("no está conectada", "is not connected")) };
    (None, Some(Note { title: without_camera(), body }))
}

fn without_camera() -> String {
    tr("Grabando sin cámara", "Recording without a camera").into()
}

fn away(name: &str, how: &str) -> String {
    format!("{name} {how}")
}

/// What was said last of each one.
static SAID: Mutex<[Option<Note>; 2]> = Mutex::new([None, None]);

fn tell(which: usize, symbol: &str, note: Option<Note>) -> bool {
    let news = news(&mut SAID.lock().unwrap_or_else(|e| e.into_inner())[which], note);
    news.is_some_and(|n| answers::say(symbol, &n.title, &n.body, None, &[]))
}

/// `now` if it was not said yet. Once it is back, it is news again.
fn news(said: &mut Option<Note>, now: Option<Note>) -> Option<Note> {
    if *said == now {
        return None;
    }
    said.clone_from(&now);
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARPODS: &str = "alsa_input.usb-Apple__Inc._EarPods_A1B2C3D4E5-00.mono-fallback";

    fn mics(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn said(n: Option<Note>) -> [String; 2] {
        n.map_or_else(Default::default, |n| [n.title, n.body])
    }

    #[test]
    fn a_microphone_that_is_not_there_is_the_one_of_the_system() {
        let all = mics(&[("in.a", "Internal"), ("usb.b", "Podcast")]);
        // What is there, or the default one, is what it was, without a word.
        assert_eq!(microphone("usb.b", &all, "in.a"), (Some("usb.b".into()), None));
        assert_eq!(microphone("", &all, "in.a"), (Some(String::new()), None));
        let (now, note) = microphone(EARPODS, &all, "in.a");
        assert_eq!(now.as_deref(), Some(""), "the default one, whichever it is by then");
        assert_eq!(said(note), ["Recording with Internal", "Apple Inc. EarPods is not connected"]);
        // The system's is what its speakers play: that is no microphone.
        let (now, note) = microphone(EARPODS, &all, "out.monitor");
        assert_eq!((now.as_deref(), said(note)[0].as_str()), (Some("in.a"), "Recording with Internal"));
        // None at all, and it still records.
        let (now, note) = microphone(EARPODS, &[], "out.monitor");
        assert_eq!((now, said(note)), (None, ["Recording without a microphone".into(), "Apple Inc. EarPods is not connected".into()]));
        let (now, note) = microphone("", &[], "");
        assert_eq!((now, said(note)), (None, ["Recording without a microphone".into(), String::new()]));
    }

    #[test]
    fn a_camera_that_is_not_there_is_none() {
        let all = ["Webcam", "Capture"].map(|n| Device { path: format!("/dev/{n}"), name: n.into() });
        assert_eq!(camera("Capture", &all), (Some("/dev/Capture".into()), None));
        assert_eq!(camera("/dev/Capture", &all), (Some("/dev/Capture".into()), None));
        assert_eq!(camera("", &all), (Some("/dev/Webcam".into()), None));
        let (now, note) = camera("Phone", &all);
        assert_eq!((now, said(note)), (None, ["Recording without a camera".into(), "Phone is not connected".into()]));
        let (now, note) = camera("", &[]);
        assert_eq!((now, said(note)), (None, ["Recording without a camera".into(), String::new()]));
    }

    #[test]
    fn it_is_said_once_until_it_is_back() {
        let note = |t: &str| Some(Note { title: t.into(), body: String::new() });
        let mut last = None;
        assert_eq!(news(&mut last, None), None);
        assert_eq!(news(&mut last, note("a")), note("a"));
        assert_eq!(news(&mut last, note("a")), None);
        // With another one, or gone again after being here.
        assert_eq!(news(&mut last, note("b")), note("b"));
        assert_eq!(news(&mut last, None), None);
        assert_eq!(news(&mut last, note("b")), note("b"));
    }
}
