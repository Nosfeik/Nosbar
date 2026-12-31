//! Less motion (`Motion::Reduced`): what is asked of the engine while each page
//! opens, is there and goes away.

use std::time::{Duration, Instant};

use serde_json::json;

use super::super::{settings, BarPos, Msg, ShellApp};
use super::{garbage, Act, Page, Pop, BAR, NOTCH, POP};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Palette, Theme};
use crate::ui::{self, scale::Scale, transition, transition::Motion, tween, App, Effect, Screen, WindowSpec};

const SCREEN: Screen = Screen { width: 1920, height: 1200 };
const STEP: Duration = Duration::from_millis(16);

/// Two fades at most, one after the other.
pub fn most() -> usize {
    (2 * transition::SHORT as usize).div_ceil(STEP.as_millis() as usize) + 2
}

pub struct Scene {
    pub app: ShellApp,
    stage: ui::Stage,
    pub now: Instant,
    /// Frames asked for since the last `count`, and the ones of them in which
    /// something was not where it stays.
    asked: usize,
    moved: usize,
    pub odd: Vec<String>,
    probe: ui::probe::Probe,
}

impl Scene {
    fn new(pos: BarPos, now: Instant) -> Self {
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("notch.bar_position", pos.as_str()), ("animations.reduced", "on")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        look(Theme::Dark);
        let mut app = ShellApp::new();
        app.bar_open = true;
        (app.st.pos, app.st.screen) = (pos, SCREEN);
        for (k, v) in &garbage::normal() {
            App::on_topic(&mut app, k, v);
        }
        Self::of(app, now)
    }

    pub fn of(app: ShellApp, now: Instant) -> Self {
        let mut it = Self { app, stage: ui::Stage::boxes(), now, asked: 0, moved: 0, odd: Vec::new(), probe: ui::probe::Probe::new() };
        it.run("start", Vec::new());
        it.count();
        it
    }

    /// Frames asked for, and the ones that moved something, since the last time.
    pub fn count(&mut self) -> (usize, usize) {
        (std::mem::take(&mut self.asked), std::mem::take(&mut self.moved))
    }

    /// The engine's part: the transitions of the windows, and a second of
    /// frames, each only if somebody asks for it.
    pub fn run(&mut self, what: &str, fx: Vec<Effect>) {
        transition::set_now(Some(self.now));
        let fades = fx.iter().filter_map(|e| match e {
            // A menu with a box of its own fades with it (`Morph`).
            Effect::Transition { window, transition } if window != NOTCH && window != POP => Some(transition.lasts()),
            _ => None,
        });
        // Without animations the engine leaves them.
        let fade = fades.max().filter(|_| transition::motion() != Motion::Off).unwrap_or_default();
        let specs = App::windows(&self.app);
        let names: Vec<String> = specs.iter().map(|w| w.name.clone()).collect();
        self.stage.keep(&names);
        let view = |app: &ShellApp, w: &WindowSpec| App::view(app, &w.name, SCREEN);
        for w in &specs {
            let el = view(&self.app, w);
            self.stage.view(&w.name, el, SCREEN, Scale::default(), self.now);
        }
        let from = self.now;
        // Where all of it is, frame by frame, while a window asks for them.
        let mut seen: std::collections::HashMap<String, Vec<String>> = Default::default();
        let ends: Vec<_> = names.iter().map(|n| (n, self.stage.goes(n))).collect();
        while self.now < from + Duration::from_secs(1) {
            transition::set_now(Some(self.now));
            let moves: Vec<_> = names.iter().filter(|n| App::animating(&self.app, n)).collect();
            for name in &moves {
                let el = App::view(&self.app, name, SCREEN);
                let is = format!("{:?}", self.probe.ink(&el, SCREEN.width as f32, SCREEN.height as f32));
                let was = seen.entry((*name).clone()).or_default();
                if !was.contains(&is) {
                    was.push(is);
                }
                // What it was and what it is, with nothing between them: what
                // waits for a fade to be over asks for frames too.
                if was.len() > 2 {
                    self.moved += 1;
                    self.odd.push(format!("{what}: {name} at {:?}", self.now - from));
                }
            }
            let boxes = self.stage.frame(SCREEN, Scale::default(), false, self.now);
            for (name, end) in &ends {
                // Whatever is seen of a box is where it ends.
                if let (Some((_, _, d)), Some(end)) = (self.stage.shown(name), end) {
                    if d.alpha > 0.0 && d.outline != *end {
                        self.moved += 1;
                        self.odd.push(format!("{what}: the box of {name} at {:?}: {:?}, not {end:?}", self.now - from, d.outline));
                    }
                }
            }
            self.asked += usize::from(!moves.is_empty() || boxes || self.now < from + fade);
            self.now += STEP;
        }
    }

    pub fn act(&mut self, what: &str, msg: Msg) {
        self.now += STEP;
        transition::set_now(Some(self.now));
        let mut fx = App::update(&mut self.app, msg);
        fx.extend(App::take_effects(&mut self.app));
        self.run(what, fx);
    }

    pub fn timer(&mut self, what: &str, id: &'static str) {
        self.now += STEP;
        transition::set_now(Some(self.now));
        let mut fx = App::on_timer(&mut self.app, id);
        fx.extend(App::take_effects(&mut self.app));
        self.run(what, fx);
    }

    fn topic(&mut self, what: &str, topic: &str, v: serde_json::Value) {
        self.now += STEP;
        transition::set_now(Some(self.now));
        let _ = App::on_topic(&mut self.app, topic, &v);
        let fx = App::take_effects(&mut self.app);
        self.run(what, fx);
    }
}

/// This thread's own: the tests beside this one change the theme of the process,
/// and a menu that is open takes its colors.
pub fn look(theme: Theme) {
    theme::scoped(Some((theme, ColorStyle::Nosbar)));
    theme::scoped_palette(Some(Palette::Nosbar));
}

/// `clock` goes on: a value that began after now would never get there.
fn all(motion: Motion, pos: BarPos, clock: &mut Instant) -> (Scene, Vec<(String, usize, usize)>) {
    transition::set_motion(motion);
    let mut s = Scene::new(pos, *clock);
    transition::set_motion(motion);
    let mut out = Vec::new();
    let mut go = |s: &mut Scene, what: String, msg: Msg| {
        s.act(&what, msg);
        let (asked, moved) = s.count();
        out.push((what, asked, moved));
    };
    for page in Page::ALL {
        go(&mut s, format!("open {}", page.name()), Msg::Notch(Act::Open(*page)));
        go(&mut s, format!("close {}", page.name()), Msg::Notch(Act::Close));
    }
    for pop in Pop::ALL {
        go(&mut s, format!("open {}", pop.name()), Msg::Notch(Act::Pop(*pop)));
        go(&mut s, format!("close {}", pop.name()), Msg::Notch(Act::Pop(*pop)));
    }
    go(&mut s, "open settings".into(), Msg::Toggle(settings::WINDOW));
    for i in 0..settings::SECTIONS.len() {
        go(&mut s, format!("settings {}", settings::SECTIONS[i].id), Msg::SetUi(settings::SECTION_KEY, i as i64));
    }
    go(&mut s, "close settings".into(), Msg::Toggle(settings::WINDOW));
    // Under an open menu: the line around (views/notch/contour.rs), and another
    // theme.
    let line = |v: &str| Msg::Setting("notch.outline", Val::Str(v.into()));
    go(&mut s, "open wifi again".into(), Msg::Notch(Act::Pop(Pop::Wifi)));
    go(&mut s, "a line".into(), line("always"));
    go(&mut s, "no line".into(), line("off"));
    for (what, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
        look(theme);
        s.now += STEP;
        s.run(what, Vec::new());
        let (asked, moved) = s.count();
        out.push((what.into(), asked, moved));
    }
    let _ = s.app.update(Msg::Notch(Act::Pop(Pop::Wifi)));
    // What informs is there at once.
    let _ = s.app.update(Msg::Notch(Act::Open(Page::Widgets)));
    s.run("dashboard", Vec::new());
    s.count();
    for (what, topic, v) in [("volume", "volume", json!({"level": 81, "muted": false, "output": {"id": "a"}})), ("brightness", "brightness", json!({"level": 12})),
        ("osd", "osd", json!({"kind": "volume", "level": 10, "seq": 4}))] {
        s.topic(what, topic, v);
        let (asked, moved) = s.count();
        out.push((what.into(), asked, moved));
    }
    transition::set_now(None);
    *clock = s.now;
    (s, out)
}

/// Not a frame is asked for to move something: only the ones of the short fades
/// in place with which a page comes and goes, and then none.
#[test]
fn nothing_moves_with_less_motion() {
    let most = most();
    let clock = &mut Instant::now();
    for pos in [BarPos::Top, BarPos::Left] {
        let (s, out) = all(Motion::Reduced, pos, clock);
        assert!(s.odd.is_empty(), "{pos:?}: {} things:\n{}", s.odd.len(), s.odd.join("\n"));
        for (what, asked, moved) in &out {
            assert!(*moved == 0 && *asked <= most, "{pos:?} {what}: {asked} frames, {moved} of a movement, {most} at most");
        }
        // Without animations at all, not one.
        let (_, out) = all(Motion::Off, pos, clock);
        let some: Vec<_> = out.iter().filter(|(_, asked, _)| *asked > 0).collect();
        assert!(some.is_empty(), "{pos:?}: {some:?}");
    }
    // It does count: with them there are.
    let (_, full) = all(Motion::Full, BarPos::Top, clock);
    assert!(full.iter().filter(|(_, _, moved)| *moved > 0).count() > Page::ALL.len(), "{full:?}");
    assert!(full.iter().any(|(what, asked, _)| what == "light" && *asked > most), "{full:?}");
    theme::scoped(None);
    theme::scoped_palette(None);
    for w in [NOTCH, POP, BAR, settings::WINDOW] {
        tween::forget(w);
    }
    cfg::install(Settings::builtin());
    transition::set_motion(Motion::Full);
}
