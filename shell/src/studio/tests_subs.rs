//! The captions in the window: the ones of a file, where they are and the
//! languages.

use super::app::{Msg, Reply, Studio, Tab};
use super::ask::Ask;
use super::cut::tests::project;
use super::keys::Action;
use super::tests::{clicked, show, with};
use crate::services::recorder::project::Line;
use crate::services::recorder::subs::Cue;
use crate::services::recorder::voice::tongues;
use crate::ui::{self, App, KeyPress, Screen};

const SCREEN: Screen = Screen { width: 1280, height: 820 };

fn cue(text: &str) -> Cue {
    Cue { from: 1_000, to: 2_000, text: text.into() }
}

fn texts(st: &Studio) -> Vec<&str> {
    st.p.captions.lines.iter().map(|l| l.text.as_str()).collect()
}

fn escape(st: &mut Studio) {
    let _ = st.on_key("editor", KeyPress::Escape);
}

fn press(st: &mut Studio, on: &str) {
    let el = ui::tween::at_rest(|| st.view("editor", SCREEN));
    let msg = clicked(&el, on).unwrap_or_else(|| panic!("no {on}"));
    let _ = st.update(msg);
}

#[test]
fn a_file_asks_only_when_there_are_captions() {
    let mut st = with(project());
    st.arrived(Reply::Brought(Ok(vec![cue("one")])));
    assert_eq!((texts(&st), st.asks, st.tab, st.p.captions.on), (vec!["one"], None, Tab::Captions, true));
    // One more file: with them, instead of them, or nothing.
    st.arrived(Reply::Brought(Ok(vec![cue("two")])));
    assert_eq!((texts(&st), st.asks), (vec!["one"], Some(Ask::Bring)));
    press(&mut st, "st_ask_add");
    assert_eq!((texts(&st).len(), st.asks), (2, None));
    st.arrived(Reply::Brought(Ok(vec![cue("three")])));
    escape(&mut st);
    assert_eq!((texts(&st).len(), st.asks, st.brought.len()), (2, None, 0));
    st.arrived(Reply::Brought(Ok(vec![cue("three")])));
    press(&mut st, "st_ask_yes");
    assert_eq!(texts(&st), ["three"]);
    st.act(Action::Undo);
    assert_eq!(texts(&st).len(), 2);
    // Nothing in it: it says so, and nothing is lost.
    st.arrived(Reply::Brought(Ok(vec![Cue { from: 90_000_000, to: 90_001_000, text: "far".into() }])));
    press(&mut st, "st_ask_yes");
    assert_eq!((texts(&st).len(), st.toast.is_some()), (2, true));
}

#[test]
fn a_language_is_found_by_its_name() {
    let mut p = project();
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 900, text: "a".into(), ..Line::default() }];
    p.captions.on = true;
    let mut st = with(p);
    st.tab = Tab::Captions;
    st.models = super::models();
    press(&mut st, "st_language");
    assert_eq!(st.tongues.as_deref(), Some(""));
    let there = |st: &Studio, code: &str| clicked(&ui::tween::at_rest(|| st.view("editor", SCREEN)), &format!("st_l_{code}")).is_some();
    assert!(tongues::TONGUES.iter().all(|t| there(&st, t.code)) && there(&st, "auto"));
    let _ = st.update(Msg::TonguesQuery("jap".into()));
    assert!(there(&st, "ja") && !there(&st, "es") && !there(&st, "auto"));
    let screen = Screen { width: 640, height: 480 };
    assert_eq!(ui::unsound(&ui::tween::at_rest(|| st.view("editor", screen)), 640.0, 480.0), None);
    press(&mut st, "st_l_ja");
    assert_eq!((st.p.captions.language.as_str(), st.tongues.is_none()), ("ja", true));
    show(&st);
    // Escape closes it, and so does going to another page.
    press(&mut st, "st_language");
    escape(&mut st);
    assert!(st.tongues.is_none());
    press(&mut st, "st_language");
    let _ = st.update(Msg::Tab(Tab::Background));
    assert!(st.tongues.is_none());
}

/// Only a model that can, and never from English.
#[test]
fn translating_is_offered_when_it_can_be_done() {
    let mut st = with(project());
    st.tab = Tab::Captions;
    let there = |st: &Studio| clicked(&ui::tween::at_rest(|| st.view("editor", SCREEN)), "st_cap_english").is_some();
    st.edit("m", |p| (p.captions.model, p.captions.language) = ("base".into(), "es".into()));
    assert!(there(&st));
    st.edit("m", |p| p.captions.model = "turbo".into());
    assert!(!there(&st));
    st.edit("m", |p| (p.captions.model, p.captions.language) = ("medium".into(), "en".into()));
    assert!(!there(&st));
}

#[test]
fn the_place_is_automatic_until_it_is_put() {
    let mut p = project();
    p.captions.lines = vec![Line { clip: 1, at: 0, len: 900, text: "a".into(), ..Line::default() }];
    p.captions.on = true;
    let mut st = with(p);
    st.tab = Tab::Captions;
    assert_eq!(st.p.captions.place, None);
    press(&mut st, "st_cap_place_1");
    assert_eq!(st.p.captions.place, Some([0.5, 0.0]));
    press(&mut st, "st_cap_place_0");
    assert_eq!(st.p.captions.place, None);
}
