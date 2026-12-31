//! Capture, record, color picker, text reader, recorder: one line of
//! icons (`strip`). Each one closes the notch before it starts, so it is not in the
//! picture.

use serde_json::Value;

use super::super::{Msg, State};
use super::kit::{self as k, ic};
use super::{pieces, strip, Page, NOTCH};
use crate::services::machine::{self, Thing};
use crate::services::screenshot::record;
use crate::settings::tr;
use crate::ui::{tween, Element, KeyPress, Screen};

const TOPIC: &str = "tools";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Capture,
    Record,
    Editor,
    Color,
    Text,
    Photos,
    Videos,
}

impl Tool {
    const ALL: [Tool; 7] = [Tool::Capture, Tool::Record, Tool::Editor, Tool::Color, Tool::Text, Tool::Photos, Tool::Videos];

    fn icon(self, recording: bool) -> &'static str {
        match self {
            // What is lit in the bar they open.
            Tool::Capture => ic::PHOTO,
            Tool::Record if recording => ic::STOP,
            Tool::Record => ic::VIDEO,
            // Its library: the feature, as the settings call it.
            Tool::Editor => ic::RECORDER,
            Tool::Color => ic::COLOR_PICKER,
            Tool::Text => ic::READ_TEXT,
            Tool::Photos => ic::FOLDER_PICTURES,
            Tool::Videos => ic::FOLDER_VIDEOS,
        }
    }

    fn name(self, recording: bool) -> &'static str {
        match self {
            Tool::Capture => tr("Capturar", "Capture"),
            Tool::Record if recording => tr("Detener", "Stop"),
            Tool::Record => tr("Grabar", "Record"),
            Tool::Editor => tr("Grabadora", "Recorder"),
            Tool::Color => tr("Color", "Color"),
            Tool::Text => tr("Copiar texto", "Copy text"),
            Tool::Photos => tr("Capturas", "Screenshots"),
            Tool::Videos => tr("Grabaciones", "Recordings"),
        }
    }

    fn letter(self) -> char {
        match self {
            Tool::Capture => 's',
            Tool::Record => 'r',
            Tool::Editor => 'e',
            Tool::Color => 'c',
            Tool::Text => 't',
            Tool::Photos => 'f',
            Tool::Videos => 'v',
        }
    }

    /// What it needs and is not here, if anything.
    fn missing(self, have: &Value) -> Option<&'static str> {
        match self {
            Tool::Text if have["text"] == false => Some(tr("Falta tesseract", "tesseract is missing")),
            Tool::Record if machine::lacks(Thing::Recorder) => Some(tr("Falta gpu-screen-recorder", "gpu-screen-recorder is missing")),
            Tool::Record if machine::lacks(Thing::Ffmpeg) => Some(tr("Falta ffmpeg", "ffmpeg is missing")),
            _ => None,
        }
    }

    fn words(self, recording: bool) -> &'static [&'static str] {
        match self {
            Tool::Capture => &["screenshot", "bar", "clean"],
            Tool::Record if recording => &["screenshot", "record", "stop"],
            Tool::Record => &["screenshot", "bar", "video"],
            Tool::Editor => &["rec", "library"],
            Tool::Color => &["screenshot", "color"],
            Tool::Text => &["screenshot", "text"],
            Tool::Photos => &["screenshot", "folder", "photos"],
            Tool::Videos => &["screenshot", "folder", "videos"],
        }
    }
}

#[derive(Default)]
pub struct Model {
    selected: usize,
}

#[derive(Clone, Debug)]
pub enum Act {
    Run(Tool),
    Hover(Tool, bool),
}

fn recording(st: &State) -> bool {
    st.topic(record::TOPIC)["active"] == true
}

/// What the box has past a square, for the names: the same whether it records
/// or not.
fn room(upright: bool) -> f32 {
    strip::room(Tool::ALL.iter().flat_map(|t| [t.name(false), t.name(true)]), upright)
}

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    let upright = strip::upright(st, Page::Tools);
    strip::size(Tool::ALL.len(), upright, room(upright))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let (rec, have) = (recording(st), st.topic(TOPIC));
    let (upright, reach) = (strip::upright(st, Page::Tools), strip::reach(st, Page::Tools));
    let room = room(upright);
    let sel = tween::value("notch/tools/sel", strip::at(st.notch.tools.selected), k::MS);
    let msg = |a| Msg::Notch(super::Act::Tools(a));
    let items = Tool::ALL.into_iter().enumerate().map(|(i, t)| {
        let inks = match t {
            _ if t.missing(have).is_some() => (pieces::dim(), pieces::dim()),
            Tool::Record if rec => (k::red(), k::text()),
            _ => (k::text(), k::text()),
        };
        let place = strip::at(i);
        let cell = strip::Cell {
            icon: t.icon(rec),
            name: Some(t.name(rec)),
            inks,
            at: strip::spot(place, sel, room),
            open: strip::open(place, sel),
            room,
            boxed: 1.0,
            shown: 1.0,
            lights: false,
            able: t.missing(have).is_none(),
        };
        cell.item(upright, reach, |e| {
            let e = e
                .on_click(msg(Act::Run(t)))
                // The pointer goes to what it opens: a region, a color to pick.
                .on_release()
                .on_hover(move |over| msg(Act::Hover(t, over)))
                .key(format!("tool-{i}"));
            // The name is in the box of a row: only what is missing is left to say.
            match t.missing(have).or_else(|| upright.then(|| t.name(rec))) {
                Some(tip) => e.tooltip(tip),
                None => e,
            }
        })
    });
    let mark = strip::Mark { at: sel, long: strip::CELL + room, fill: k::common(), ghost: k::accent_ink() };
    strip::line(upright, mark, items.collect())
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.tools.selected = 0;
    // What is installed is looked up away from the UI thread.
    vec![Msg::Run(vec!["screenshot".into(), "tools".into()])]
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Hover(t, over) => {
            if over {
                st.notch.tools.selected = Tool::ALL.iter().position(|o| *o == t).unwrap_or(0);
            }
            Vec::new()
        }
        // (What already records can be stopped.)
        Act::Run(t) if t.missing(st.topic(TOPIC)).is_some() && !recording(st) => Vec::new(),
        Act::Run(t) => {
            let words = t.words(recording(st)).iter().map(|w| w.to_string()).collect();
            vec![Msg::Close(NOTCH), Msg::Run(words)]
        }
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let n = Tool::ALL.len();
    let sel = &mut st.notch.tools.selected;
    match key {
        KeyPress::Right | KeyPress::Down | KeyPress::Tab => *sel = (*sel + 1) % n,
        KeyPress::Left | KeyPress::Up | KeyPress::BackTab => *sel = (*sel + n - 1) % n,
        KeyPress::Enter => {
            let t = Tool::ALL[*sel];
            return Some(update(st, Act::Run(t)));
        }
        KeyPress::Char(c) => {
            let c = c.chars().next()?.to_ascii_lowercase();
            if c == ' ' {
                let t = Tool::ALL[*sel];
                return Some(update(st, Act::Run(t)));
            }
            let t = Tool::ALL.into_iter().find(|t| t.letter() == c)?;
            return Some(update(st, Act::Run(t)));
        }
        _ => return None,
    }
    Some(Vec::new())
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(_st: &mut State, _name: &str) -> Vec<Msg> {
    Vec::new()
}

pub fn timer(_st: &mut State, _id: &'static str) -> Vec<Msg> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::ShellApp;
    use serde_json::json;

    fn words(msgs: &[Msg]) -> Option<String> {
        msgs.iter().find_map(|m| match m {
            Msg::Run(w) => Some(w.join(" ")),
            _ => None,
        })
    }

    #[test]
    fn keys_walk_the_row_and_letters_start_a_tool() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert!(key(st, &KeyPress::Left).is_some_and(|m| m.is_empty()));
        assert_eq!(st.notch.tools.selected, Tool::ALL.len() - 1);
        key(st, &KeyPress::Right);
        let run = key(st, &KeyPress::Enter).unwrap();
        assert!(matches!(run[0], Msg::Close(NOTCH)));
        assert_eq!(words(&run).as_deref(), Some("screenshot bar clean"));
        assert_eq!(words(&key(st, &KeyPress::Char("C".into())).unwrap()).as_deref(), Some("screenshot color"));
        // Not ours: Escape closes the notch.
        assert!(key(st, &KeyPress::Escape).is_none());
        assert!(key(st, &KeyPress::Char("z".into())).is_none());
        let letters: std::collections::HashSet<char> = Tool::ALL.iter().map(|t| t.letter()).collect();
        assert_eq!(letters.len(), Tool::ALL.len());
    }

    #[test]
    fn what_is_not_installed_does_nothing() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        st.topics.insert(TOPIC, json!({"text": false}));
        assert!(update(st, Act::Run(Tool::Text)).is_empty());
        assert!(!update(st, Act::Run(Tool::Color)).is_empty());

        // The recorder says which program it wants, one at a time.
        assert_eq!(Tool::Record.missing(&json!({})), None);
        let have = |rec: bool, ff: bool| {
            machine::heard(machine::TOPIC, &json!({"programs": {"gpu-screen-recorder": rec, "ffmpeg": ff}}));
        };
        have(false, false);
        assert!(Tool::Record.missing(&json!({})).unwrap().contains("gpu-screen-recorder"));
        assert!(update(st, Act::Run(Tool::Record)).is_empty());
        st.topics.insert(record::TOPIC, json!({"active": true, "elapsed": 3}));
        assert_eq!(words(&update(st, Act::Run(Tool::Record))).as_deref(), Some("screenshot record stop"));
        st.topics.remove(record::TOPIC);
        have(true, false);
        assert!(Tool::Record.missing(&json!({})).unwrap().contains("ffmpeg"));
        have(true, true);
        assert!(!update(st, Act::Run(Tool::Record)).is_empty());
    }

    #[test]
    fn the_record_button_stops_a_recording() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert_eq!(words(&update(st, Act::Run(Tool::Record))).as_deref(), Some("screenshot bar video"));
        st.topics.insert(record::TOPIC, json!({"active": true, "elapsed": 3}));
        assert_eq!(words(&update(st, Act::Run(Tool::Record))).as_deref(), Some("screenshot record stop"));
    }
}
