//! How loud the microphone that is being recorded, or is about to be, is
//! (`take::meter`): under its button in the capture bar, in the controls of
//! a recording and in Ajustes → Grabadora. It is only listened to while one
//! of them is on screen.

use super::notch::{self, kit as k, rec};
use super::snip::{self, Device};
use super::{settings, settings_rec, Msg, State};
use crate::services::recorder::take::{self, meter};
use crate::services::screenshot::snip::Kind;
use crate::settings as cfg;
use crate::ui::Element;

/// The bar where it is chosen, with a microphone on.
fn capture(st: &State) -> bool {
    st.open.contains(snip::WINDOW) && snip::kind(st) == Kind::Video && snip::saved_audio().mic
}

/// Its page of Ajustes, with the microphone on: who records without one
/// does not want it opened.
pub fn here(st: &State) -> bool {
    let row = "rec_mic_device";
    st.open.contains(settings::WINDOW)
        && match settings::page(st) {
            settings::Page::Section(page) => page == settings_rec::PAGE,
            // Typing in the search is not asking to be heard.
            settings::Page::Search(_) => false,
        }
        && snip::saved_audio().mic
        && cfg::with(|s| settings_rec::applies(row, s))
}

/// The windows that show it now.
pub fn windows(st: &State) -> Vec<String> {
    let all = [(notch::REC, rec::hears(st)), (snip::WINDOW, capture(st)), (settings::WINDOW, here(st))];
    all.into_iter().filter(|(_, on)| *on).map(|(w, _)| w.to_owned()).collect()
}

/// The microphone they show: the one of the take, or the one it will have.
fn shown(st: &State) -> Option<String> {
    if !notch::on() {
        return None;
    }
    if rec::hears(st) {
        return Some(take::mic().unwrap_or_default());
    }
    if !capture(st) && !here(st) {
        return None;
    }
    // A video that is saved as it comes always takes the system's.
    let project = cfg::with(|s| s.get("recorder.project").as_bool()) == Some(true);
    let all = if project { Device::Mic.all(st) } else { Vec::new() };
    Some(Device::Mic.current(st, &all).and_then(|i| all.get(i)).map_or_else(String::new, |(name, _)| name.clone()))
}

/// After anything changed: open it, let it go, or change it for another.
pub fn sync(st: &State) {
    if cfg::live() {
        meter::show(shown(st));
    }
}

#[cfg(test)]
pub use meter::TOPIC;

/// How loud it is, of 1, and if it is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level(f32, bool);

pub fn level(st: &State) -> Level {
    let v = st.topic(meter::TOPIC);
    Level(v["level"].as_u64().unwrap_or(0) as f32 / 100.0, v["cut"] == true)
}

/// As a line: red while it is cut.
pub fn line(Level(at, cut): Level) -> Element<Msg> {
    k::meter(at, if cut { k::red() } else { k::accent() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, Val};
    use serde_json::json;

    #[test]
    fn only_while_something_shows_it() {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s.clone());
        let mut st = super::super::ShellApp::new().st;
        let source = |name: &str| json!({"name": name, "description": name});
        st.topics.insert("audio_devices", json!({"default_source": "a", "sources": [source("a"), source("b")]}));
        let mut with = |key: &'static str, v: Val| {
            s.set(key, v).unwrap();
            cfg::install(s.clone());
        };
        assert_eq!((shown(&st), windows(&st).len()), (None, 0));
        // The capture bar: a video, and with the microphone.
        st.open.insert(snip::WINDOW);
        st.ui.insert("snip_kind", 1);
        assert_eq!(shown(&st), None);
        with("other.capture_mic", Val::Bool(true));
        assert_eq!((shown(&st).as_deref(), windows(&st)), (Some("a"), vec![snip::WINDOW.to_owned()]));
        with("recorder.mic_device", Val::Str("b".into()));
        assert_eq!(shown(&st).as_deref(), Some("b"));
        with("recorder.project", Val::Bool(false));
        assert_eq!(shown(&st).as_deref(), Some(""), "the quick video has no choice");
        with("recorder.project", Val::Bool(true));
        st.ui.insert("snip_kind", 0);
        assert_eq!(shown(&st), None, "a photo has no sound");
        st.open.clear();
        // Ajustes, only on its page.
        st.open.insert(settings::WINDOW);
        assert_eq!(shown(&st), None);
        st.ui.insert(settings::SECTION_KEY, settings_rec::PAGE as i64);
        assert_eq!((shown(&st).as_deref(), windows(&st)), (Some("b"), vec![settings::WINDOW.to_owned()]));
        settings::set_query("micrófono".into());
        assert!(settings::search("micrófono").iter().any(|e| e.id == "rec_mic_device"));
        assert_eq!((shown(&st), windows(&st)), (None, Vec::<String>::new()), "a search opens no microphone");
        settings::reset_ui();
        assert_eq!(shown(&st).as_deref(), Some("b"));
        with("other.capture_mic", Val::Bool(false));
        assert_eq!(shown(&st), None);
        cfg::install(Settings::builtin());
    }
}
