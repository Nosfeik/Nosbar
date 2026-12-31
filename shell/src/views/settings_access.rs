//! Ajustes → General → Accesibilidad: how big what is read is, how much contrast
//! there is, and what moves. Each one shows what there is now, and picking what the
//! system has goes back to following it (`services/access.rs`).

use super::notch::kit as k;
use super::settings::{self as page, Group};
use super::settings_look as look;
use super::{Msg, State};
use crate::services::access;
use crate::settings::{self as cfg, Settings, Val};
use crate::ui::{self, Align, Element};

/// The page it is on, and its rows.
pub const PAGE: usize = 12;
pub const GROUPS: &[Group] = &[(("", ""), &["language", "welcome"]), (("Accesibilidad", "Accessibility"), &["a11y_text", "a11y_contrast", "anim_reduced"])];
/// What they write, which is not of `general.*`.
pub const KEYS: [&str; 3] = [TEXT, "accessibility.contrast", "animations.reduced"];

const TEXT: &str = "accessibility.text";
type Step = (&'static str, (&'static str, &'static str), u32);
const STEPS: [Step; 4] = [("100", ("100 %", "100%"), 100), ("112", ("112 %", "112%"), 112), ("125", ("125 %", "125%"), 125), ("150", ("150 %", "150%"), 150)];
/// The sample at 100 %, and what the biggest one takes.
const SAMPLE: f32 = 20.0;
const TALL: f32 = 40.0;

/// What a switch of one of these writes: nothing of its own where the system
/// says the same.
fn flipped(on: bool, system: bool) -> Val {
    if on != system { Val::Str("auto".into()) } else { Val::Bool(!on) }
}

pub fn contrast(_: &State, s: &Settings) -> Element<Msg> {
    const KEY: &str = "accessibility.contrast";
    let on = s.contrast();
    page::switch_with(on, Msg::Setting(KEY, flipped(on, access::now().contrast)), format!("settings_sw_{KEY}"))
}

pub fn motion(_: &State, s: &Settings) -> Element<Msg> {
    const KEY: &str = "animations.reduced";
    let on = s.effects(false).reduced;
    page::switch_with(on, Msg::Setting(KEY, flipped(on, access::now().still)), format!("settings_sw_{KEY}"))
}

/// The nearest of the steps: the system's can be any other number.
fn step(percent: u32) -> usize {
    (0..STEPS.len()).min_by_key(|i| STEPS[*i].2.abs_diff(percent)).unwrap_or(0)
}

/// Each size as a text of that size, whatever the one of the page is.
pub fn text(st: &State, s: &Settings) -> Element<Msg> {
    let (now, system) = (step(s.text_size()), step(access::now().text));
    let value = |i: usize| if i == system { "auto" } else { STEPS[i].0 };
    if !look::on() {
        let options = [0, 1, 2, 3].map(|i| (value(i), STEPS[i].1.0, STEPS[i].1.1));
        return page::select(TEXT, value(now), &options);
    }
    let shown = ui::scale::text_size() as f32;
    let width = look::picture_width(STEPS.len(), page::row_width(st));
    let cells = STEPS.iter().enumerate().map(|(i, (_, name, percent))| {
        let sample = k::label("Aa", SAMPLE * *percent as f32 / shown, ui::FontWeight::Bold).halign(Align::Center).valign(Align::Center);
        let sample = ui::row(vec![sample.expand(true)]).halign(Align::Center).with(|s| (s.width, s.height) = (Some(width), Some(TALL)));
        (value(i), cfg::tr(name.0, name.1), i == now, Msg::Setting(TEXT, Val::Str(value(i).into())), sample)
    });
    look::pictures(TEXT, cells.collect())
}

/// The three are in effect: what the bar draws, and what the compositor moves.
/// True: something of the look changed.
pub fn apply(s: &Settings) -> bool {
    let size = ui::scale::set_text(s.text_size());
    crate::theme::set_contrast(s.contrast()) || size
}

/// At the start, before anything is drawn.
pub fn startup(s: &Settings) {
    if cfg::live() {
        access::look();
    }
    apply(s);
}

#[cfg(test)]
mod tests {
    use super::super::{App, BarPos, ShellApp};
    use super::*;
    use crate::services::access::{Wants, NOTHING};

    fn open() -> ShellApp {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s);
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.pos = BarPos::Top;
        app.st.screen = ui::Screen { width: 1920, height: 1200 };
        app.st.ui.insert(page::SECTION_KEY, PAGE as i64);
        app.st.open = [page::WINDOW].into();
        app
    }

    fn each(el: &Element<Msg>, see: &mut impl FnMut(&Element<Msg>)) {
        see(el);
        match &el.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().for_each(|c| each(c, see)),
            ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).for_each(|c| each(c, see)),
            ui::Kind::Scroll { child, .. } => each(child, see),
            _ => {}
        }
    }

    /// Presses the control `key`, and what the three are then.
    fn press(app: &mut ShellApp, key: &str) -> (u32, bool, bool) {
        let el = App::view(app, page::WINDOW, app.st.screen);
        let mut msg = None;
        each(&el, &mut |e| if e.key.as_deref() == Some(key) { msg = e.on_click.clone() });
        let msg = msg.unwrap_or_else(|| panic!("no {key}"));
        let _ = app.update(msg);
        cfg::with(|s| (s.text_size(), s.contrast(), s.effects(false).reduced))
    }

    #[test]
    fn the_page_has_the_three_and_they_are_found() {
        let app = open();
        assert_eq!(page::SECTIONS[PAGE].id, "general");
        assert_eq!(page::rows(&app.st, PAGE), ["language", "a11y_text", "a11y_contrast", "anim_reduced"]);
        for (q, id) in [("letra", "a11y_text"), ("text size", "a11y_text"), ("zoom", "a11y_text"), ("contraste", "a11y_contrast"), ("high contrast", "a11y_contrast"),
            ("reduced motion", "anim_reduced"), ("mareo", "anim_reduced"), ("menos movimiento", "anim_reduced")] {
            assert!(page::search(q).iter().any(|e| e.id == id), "{q}");
        }
        for q in ["accesibilidad", "accessibility"] {
            assert_eq!(page::search(q).iter().map(|e| e.id).collect::<Vec<_>>(), GROUPS[1].1, "{q}");
        }
        cfg::install(Settings::builtin());
    }

    /// A press is in effect at once, and one that says what the system says
    /// leaves nothing in the file.
    #[test]
    fn a_press_is_the_bars_own_until_it_says_what_the_system_does() {
        let mut app = open();
        assert_eq!(press(&mut app, "settings_seg_accessibility.text_125"), (125, false, false));
        assert_eq!(ui::scale::text_size(), 125);
        assert_eq!(press(&mut app, "settings_sw_accessibility.contrast"), (125, true, false));
        assert_eq!(press(&mut app, "settings_sw_animations.reduced"), (125, true, true));
        assert_eq!(ui::transition::motion(), ui::transition::Motion::Reduced);
        assert_eq!(press(&mut app, "settings_sw_animations.reduced"), (125, true, false));
        assert_eq!(press(&mut app, "settings_sw_accessibility.contrast"), (125, false, false));
        assert_eq!(press(&mut app, "settings_seg_accessibility.text_auto"), (100, false, false));
        assert!(cfg::with(|s| KEYS.iter().all(|k| !s.is_user_set(k))));

        // The system changes, and it follows; what is its own stays.
        press(&mut app, "settings_sw_animations.reduced");
        access::set(Wants { text: 125, contrast: true, still: false });
        let _ = App::on_topic(&mut app, access::TOPIC, &serde_json::Value::Null);
        assert_eq!((ui::scale::text_size(), crate::theme::contrasted(), ui::transition::motion()), (125, true, ui::transition::Motion::Reduced));
        assert_eq!(press(&mut app, "settings_seg_accessibility.text_100"), (100, true, true));
        assert_eq!(press(&mut app, "settings_sw_accessibility.contrast"), (100, false, true));
        access::set(NOTHING);
        let _ = App::on_topic(&mut app, access::TOPIC, &serde_json::Value::Null);
        ui::transition::set_motion(ui::transition::Motion::Full);
        cfg::install(Settings::builtin());
        apply(&Settings::builtin());
    }

    /// «Restablecer» gives back the three, and the one of the animations
    /// leaves its row to this page.
    #[test]
    fn its_reset_is_of_its_rows() {
        let _app = open();
        let mut s = cfg::current();
        for (key, v) in [(TEXT, "150"), ("accessibility.contrast", "on"), ("animations.reduced", "on"), ("animations.speed", "slow")] {
            s.set_cli(key, v).unwrap();
        }
        let mut other = s.clone();
        page::reset("animations", &mut other).unwrap();
        assert!(other.effects(false).reduced && !other.is_user_set("animations.speed"));
        page::reset("general", &mut s).unwrap();
        assert!(!s.is_user_set("animations.reduced") && !s.is_user_set(TEXT) && s.is_user_set("animations.speed"));
        cfg::install(Settings::builtin());
    }

    /// The camera's window is told to who records by its place: it stays in
    /// the compositor's pixels.
    #[test]
    fn the_camera_is_a_picture() {
        assert_eq!(ui::scale::PICTURES, [super::super::notch::CAM]);
    }

    /// Whatever the size of the page, each sample is of its own.
    #[test]
    fn each_sample_is_as_big_as_it_says() {
        let app = open();
        let sizes = |shown: u32| {
            ui::scale::set_text(shown);
            let el = cfg::with(|s| crate::theme::in_notch_look(true, || text(&app.st, s)));
            let mut all = Vec::new();
            each(&el, &mut |e| {
                if matches!(&e.kind, ui::Kind::Text { text, .. } if text == "Aa") {
                    all.push((e.style.font_size.unwrap() * shown as f32 / 100.0).round());
                }
            });
            all
        };
        let want = [20.0, 22.0, 25.0, 30.0];
        assert_eq!((sizes(100), sizes(125), sizes(150)), (want.to_vec(), want.to_vec(), want.to_vec()));
        ui::scale::set_text(100);
        cfg::install(Settings::builtin());
    }
}
