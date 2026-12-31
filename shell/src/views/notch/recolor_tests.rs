//! Another theme or accent with things open (`ui::recolor`): what the engine
//! does once for each window, and what is left for every frame.

use std::time::{Duration, Instant};

use super::super::{settings, BarPos, Msg, ShellApp};
use super::still_tests::look;
use super::{garbage, Act, Page};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::Theme;
use crate::ui::{self, scale::Scale, tween, App, Effect, Rect, Recolor, Screen, Way};

const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const FRAME: Duration = Duration::from_micros(4167);

fn desk() -> ShellApp {
    let mut s = Settings::builtin();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    cfg::install(s);
    look(Theme::Dark);
    let mut app = ShellApp::new();
    app.bar_open = true;
    (app.st.pos, app.st.screen) = (BarPos::Top, SCREEN);
    for (k, v) in &garbage::normal() {
        App::on_topic(&mut app, k, v);
    }
    App::take_effects(&mut app);
    app
}

fn open(app: &mut ShellApp, what: &str) {
    match what {
        "settings" => drop(app.set_open(settings::WINDOW, true)),
        "launcher" => drop(App::update(app, Msg::Notch(Act::Open(Page::Launcher)))),
        "dash" => drop(App::update(app, Msg::Notch(Act::Open(Page::Widgets)))),
        _ => {}
    }
}

/// The time this thread was at work: whatever else the machine does is not in it.
fn worked() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid timespec to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

struct Seen {
    name: String,
    px: Vec<u8>,
    at: Rect,
    took: Duration,
}

/// Every window as it is now, painted for the first time in its colors.
fn paint(app: &ShellApp, easel: &mut ui::Easel, parts: bool) -> Vec<Seen> {
    let scale = Scale::new(1.25);
    App::windows(app)
        .iter()
        .map(|w| {
            let began = worked();
            let el = ui::scale::viewing(scale, || tween::landed(true, || App::view(app, &w.name, SCREEN)));
            let (px, at) = easel.paint(w, el, SCREEN, scale, parts);
            Seen { name: w.name.clone(), px, at, took: worked() - began }
        })
        .collect()
}

#[test]
fn a_change_of_theme_is_prepared_once_and_its_frames_are_only_a_mix() {
    for what in ["nothing", "settings", "dash", "launcher"] {
        let mut app = desk();
        open(&mut app, what);
        let mut easel = ui::Easel::default();
        let mut was = paint(&app, &mut easel, true);
        assert!(was.len() >= if what == "nothing" { 1 } else { 2 }, "{what}: {:?}", was.iter().map(|s| &s.name).collect::<Vec<_>>());
        // The best of some goes: something else may run on this machine.
        let (mut ready, mut frame) = (vec![Duration::MAX; was.len()], Duration::MAX);
        for theme in [Theme::Light, Theme::Dark, Theme::Light] {
            look(theme);
            let is = paint(&app, &mut easel, true);
            // Nothing goes on moving under the change.
            assert!(is.iter().all(|w| !tween::moving(&w.name)), "{what}");
            let t0 = Instant::now();
            let mut all = Vec::new();
            for (i, (old, new)) in was.iter().zip(&is).enumerate() {
                assert_eq!((&old.name, old.at), (&new.name, new.at), "{what}: only its colors change");
                ready[i] = ready[i].min(new.took);
                let mut r = Recolor::new(old.px.clone(), old.at, ui::Pace::new(false));
                assert_eq!(r.set_off(&new.px, new.at, t0), Way::Goes { moved: false }, "{what}: {}", new.name);
                all.push((r, &new.px, vec![0; new.px.len()], new.at.w as usize));
            }
            for ms in (4..220).step_by(24) {
                let now = t0 + Duration::from_millis(ms);
                // All of them as far along.
                let share: Vec<_> = all.iter().map(|(r, ..)| r.share(now)).collect();
                assert!(share.iter().all(|s| s.is_some() && *s == share[0]), "{what}: {share:?}");
                let began = worked();
                for (r, new, out, w) in &mut all {
                    r.draw(new, share[0].unwrap(), out, *w, (0, 0));
                }
                frame = frame.min(worked() - began);
            }
            was = is;
        }
        let names: Vec<_> = was.iter().zip(&ready).map(|(s, t)| format!("{} {}x{} {t:.1?}", s.name, s.at.w, s.at.h)).collect();
        eprintln!("{what}: a frame {frame:.2?}; ready: {}", names.join(", "));
        #[cfg(target_arch = "x86_64")]
        assert!(!std::arch::is_x86_feature_detected!("avx2") || frame < FRAME / 2, "{what}: a frame takes {frame:?}");
        // Nobody sees this, but what moves meanwhile stops for it.
        assert!(ready.iter().all(|t| *t < 8 * FRAME), "{what}: {ready:?}");
    }
    crate::theme::scoped(None);
    crate::theme::scoped_palette(None);
}

/// Painted some rows at a time, a window is what it is painted at once.
#[test]
fn the_pieces_of_a_window_make_all_of_it() {
    for what in ["settings", "dash", "launcher"] {
        let mut app = desk();
        open(&mut app, what);
        for theme in [Theme::Dark, Theme::Light] {
            look(theme);
            // What a view reads of the process may change under this test.
            let same = |a: &[Seen], b: &[Seen]| a.iter().zip(b).all(|(a, b)| a.at == b.at && a.px == b.px);
            let still = (0..5).find_map(|_| {
                let [whole, parts, again] = [false, true, false].map(|parts| paint(&app, &mut ui::Easel::default(), parts));
                same(&whole, &again).then_some((whole, parts))
            });
            let Some((whole, parts)) = still else { continue };
            for (a, b) in whole.iter().zip(&parts) {
                assert_eq!((&a.name, a.at, a.px.len()), (&b.name, b.at, b.px.len()));
                let off = a.px.iter().zip(&b.px).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                assert!(off <= 2, "{what} {theme:?}: {} is {off} off", a.name);
            }
        }
    }
    crate::theme::scoped(None);
    crate::theme::scoped_palette(None);
}

/// One order for all of them, and not a transition for each.
#[test]
fn a_new_palette_is_one_change_of_the_whole_desktop() {
    let mut app = desk();
    open(&mut app, "dash");
    app.palette_fade = true;
    let fx = app.palette_fx();
    assert!(matches!(fx[..], [Effect::Recolor]));
    assert!(app.palette_fx().is_empty(), "once");
}

/// `bench_ready` with `--ignored --nocapture --test-threads=1`: a window (`NOSBAR_BENCH`)
/// painted again and again in other colors, to see where it goes.
#[test]
#[ignore = "microbenchmark"]
fn bench_ready() {
    let what = std::env::var("NOSBAR_BENCH").unwrap_or_else(|_| "settings".into());
    let mut app = desk();
    open(&mut app, &what);
    let mut easel = ui::Easel::default();
    let mut all: std::collections::BTreeMap<String, Vec<Duration>> = Default::default();
    for i in 0..200 {
        look(if i % 2 == 0 { Theme::Light } else { Theme::Dark });
        for w in paint(&app, &mut easel, true) {
            all.entry(w.name).or_default().push(w.took);
        }
    }
    for (name, mut took) in all {
        took.sort();
        println!("{name}: median {:.2?}, worst {:.2?}", took[took.len() / 2], took[took.len() - 1]);
    }
    look(Theme::Dark);
}

/// A list of a page that scrolls, or a row that lights up, views that page and nothing
/// else (`App::only`): the bar was made again, whole, for each step of the wheel.
#[test]
fn a_list_that_scrolls_is_no_news_for_the_other_windows() {
    use crate::ui::ScrollDir::{Down, Up};
    // One moment for all of it: the countdown in the bar turned a second between two looks at it.
    ui::transition::set_now(Some(Instant::now()));
    let mut app = desk();
    open(&mut app, "launcher");
    let others = |app: &ShellApp| {
        let all = App::windows(app).into_iter().filter(|w| w.name != super::NOTCH);
        all.map(|w| ui::frame_hash(&tween::at_rest(|| App::view(app, &w.name, SCREEN)), &Default::default(), 100, 100)).collect::<Vec<_>>()
    };
    assert!(!others(&app).is_empty());
    let acts = [
        Act::Launcher(super::launcher::Act::Wheel(Down)),
        Act::Launcher(super::launcher::Act::Hover(1)),
        Act::Launcher(super::launcher::Act::Wheel(Up)),
        Act::Emoji(super::emoji::Act::Wheel(Down)),
        Act::Notes(super::notes::Act::Wheel(Down)),
        Act::Keys(super::keys::Act::Wheel(Down)),
        Act::Kanban(super::kanban::Act::Scroll(0, Down)),
        Act::Wallpapers(super::wallpapers::Act::Scroll(Down)),
    ];
    for act in acts {
        let (was, msg) = (others(&app), Msg::Notch(act));
        assert_eq!(App::only(&app, &msg), Some(super::NOTCH));
        App::update(&mut app, msg);
        assert!(others(&app) == was);
    }
    assert_eq!(App::only(&app, &Msg::Notch(Act::Close)), None);
    ui::transition::set_now(None);
}

/// While its islands make room for a page the bar is not measured nor fitted again
/// (`bar::sides`): each frame of it is the one that would be made whole.
#[test]
fn a_bar_on_its_way_is_the_one_made_whole() {
    let t0 = Instant::now();
    ui::transition::set_motion(ui::transition::Motion::Full);
    ui::transition::set_now(Some(t0));
    let mut app = desk();
    // The countdown in it goes on by the clock on the wall, and as it turns a second the bar is told
    // (`bar::TICK`): not in these 700 ms, where nothing is new but the time of what glides.
    let until = ui::transition::wall_ms() + 754_950;
    App::on_topic(&mut app, "activity", &serde_json::json!({"items": [{"id": "timer", "icon": "\u{e492}", "until": until, "tint": "pink"}, {"id": "copy", "icon": "x", "progress": 0.6, "tint": "green"}]}));
    let bar = |app: &ShellApp, only_time: bool| {
        let el = tween::only_time(only_time, || App::view(app, super::BAR, SCREEN));
        ui::frame_hash(&el, &Default::default(), 100, 100)
    };
    bar(&app, false);
    for ms in (0..300).step_by(20) {
        ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        bar(&app, false);
    }
    open(&mut app, "dash");
    bar(&app, false);
    let mut seen = std::collections::HashSet::new();
    for ms in (300..700).step_by(20) {
        ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        let (quick, whole) = (bar(&app, true), bar(&app, false));
        assert_eq!(quick, whole, "at {ms} ms");
        // (Or something of it is of another clock, and it would be another one once in a while.)
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(bar(&app, false), whole, "the same moment, at {ms} ms");
        seen.insert(whole);
    }
    assert!(seen.len() > 5, "it did not move: {}", seen.len());
    ui::transition::set_now(None);
}
