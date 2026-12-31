//! What Ajustes costs while somebody types in its search, scrolls or goes from
//! page to page, and that a list which only builds what is in view looks the
//! same as a whole one.

use std::time::Duration;

use super::settings::{self, SEARCH, SECTIONS, SECTION_KEY, WINDOW};
use super::{notch, settings_p2, Msg, ShellApp};
use crate::settings::{self as cfg, Settings};
use crate::ui::bench::{worked, Cost, Window};
use crate::ui::{tween, App, Effect, Screen};

/// A 2560x1600 panel at 1.25.
const SCREEN: Screen = Screen { width: 2048, height: 1280 };
const PIXELS: (u32, u32) = (2560, 1600);
const SCALE: f32 = 1.25;

/// The window with everything in it: a rule for each of many apps, networks,
/// devices, two monitors.
fn app() -> ShellApp {
    crate::services::hypr::pretend(&["aspecto", "reglas.poner"]);
    let mut s = Settings::builtin();
    let rules: Vec<String> = (0..35).map(|i| format!("org.example.App{i}.desktop|App {i}|app{i}={}", i % 9 + 1)).collect();
    for (key, value) in [("notch.enabled", "on"), ("bar.position", "top"), ("general.language", "es"), ("windows.rules", &rules.join(", "))] {
        s.set_cli(key, value).unwrap();
    }
    cfg::install(s);
    let mut app = ShellApp::new();
    app.st.screen = SCREEN;
    settings_p2::shots::sample(&mut app.st);
    app.st.open.insert(WINDOW);
    tween::forget(WINDOW);
    settings::reset_ui();
    // It is open: what comes next is not its opening.
    App::update(&mut app, Msg::Many(Vec::new()));
    app
}

fn page(id: &str) -> usize {
    SECTIONS.iter().position(|s| s.id == id).unwrap()
}

/// A message and the frame that shows it: (the message, the frame, whether a
/// transition of the window keeps the last one on screen).
fn send(app: &mut ShellApp, w: &mut Window, msg: Msg) -> (Duration, Cost, bool) {
    let t = worked();
    let fx = App::update(app, msg);
    let took = worked() - t;
    let fades = fx.iter().any(|e| matches!(e, Effect::Transition { window, .. } if window == WINDOW));
    (took, w.frame(|| App::view(app, WINDOW, SCREEN)), fades)
}

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1e3
}

fn typed(app: &mut ShellApp, w: &mut Window, said: &str) -> Vec<(String, f32, Cost)> {
    let ends = said.char_indices().map(|(i, c)| i + c.len_utf8());
    let texts = ends.map(|i| said[..i].to_owned()).chain((0..said.chars().count()).rev().map(|n| said.chars().take(n).collect()));
    let one = |text: String| {
        let (msg, cost, fades) = send(app, w, Msg::Input(SEARCH, text.clone()));
        assert!(!fades, "{text:?} shows the last results until a fade is over");
        (text, ms(msg + cost.all()), cost)
    };
    texts.map(one).collect()
}

/// The most a letter may cost, in ms of this thread. These tests are built to
/// be quick to build: the released bar takes about a third.
const LETTER: f32 = 40.0;
/// A step of the wheel through the longest page.
const STEP: f32 = 40.0;
/// Painting what lights up under the pointer.
const HOVER: f32 = 1.5;
/// A picture of a transition.
const PIECE: f32 = 8.0;
/// Elements in the window with a hundred settings found: a screen of them.
const NODES: usize = 700;

/// The named elements with the most in them.
fn big(el: &crate::ui::Element<Msg>) -> Vec<(usize, String)> {
    fn walk(el: &crate::ui::Element<Msg>, out: &mut Vec<(usize, String)>) {
        out.extend(el.transition.as_ref().map(|t| (crate::ui::bench::nodes(el), t.to_string())));
        (0..crate::ui::child_count(el)).filter_map(|i| crate::ui::child_at(el, i)).for_each(|c| walk(c, out));
    }
    let mut out = Vec::new();
    walk(el, &mut out);
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.truncate(12);
    out
}

#[test]
fn a_letter_in_the_search_costs_the_same_with_a_hundred_found() {
    let took = letters();
    assert!(took < LETTER, "a letter takes {took} ms");
}
/// The slowest of them, in ms, and that none builds more than a screen.
fn letters() -> f32 {
    let mut app = app();
    let mut worst = 0f32;
    let mut w = Window::new(PIXELS, SCALE);
    w.frame(|| App::view(&app, WINDOW, SCREEN));
    // The best of three: the first one also reads the fonts.
    let runs: Vec<_> = (0..3).map(|_| ["pantalla", "sonido"].map(|q| typed(&mut app, &mut w, q)).concat()).collect();
    for i in 0..runs[0].len() {
        let best = runs.iter().map(|r| &r[i]).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let (text, took, cost) = best;
        let first = &runs[0][i];
        println!(
            "{text:>9}: {took:5.1} ms (first {:5.1}) view {:4.1} layout {:4.1} paint {:4.1}  {} nodes {} px",
            first.1, ms(cost.view), ms(cost.layout), ms(cost.paint), cost.nodes, cost.pixels
        );
        worst = worst.max(*took);
        if cost.nodes >= NODES {
            settings::set_query(text.clone());
            println!("{:?}", big(&settings::shown_on(&app.st, SCREEN)));
        }
        assert!(cost.nodes < NODES, "{text:?} builds {} elements", cost.nodes);
    }
    worst
}

#[test]
fn a_step_through_the_longest_page_stays_cheap() {
    let took = steps();
    assert!(took < STEP, "a step takes {took} ms");
}
/// Half of the steps of the slowest page are under this, in ms.
fn steps() -> f32 {
    let mut worst = 0f32;
    let mut app = app();
    let mut w = Window::new(PIXELS, SCALE);
    let long = |i: &usize| settings::rows(&app.st, *i).len();
    let longest = (0..SECTIONS.len()).max_by_key(long).unwrap();
    // (The last is how much of the window is painted again under a mask.)
    // The one of the windows has a rule for each of 35 apps, in one row.
    for (id, most) in [(SECTIONS[longest].id, 0.4), ("bar", 0.4), ("windows", 0.4), ("bar", 0.9), (SECTIONS[longest].id, 0.9)] {
        w.most = most;
        app.st.ui.insert(SECTION_KEY, page(id) as i64);
        w.frame(|| App::view(&app, WINDOW, SCREEN));
        let mut steps = Vec::new();
        for i in 0..60 {
            let el = settings::view_on(&app.st, SCREEN);
            let down = settings::wheel(&el, i < 30).unwrap_or(Msg::Many(Vec::new()));
            tween::touch(&format!("{WINDOW}/scroll"));
            let (msg, cost, _) = send(&mut app, &mut w, down);
            steps.push((ms(msg + cost.all()), cost));
        }
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (half, most) = (steps[steps.len() / 2], steps[steps.len() * 9 / 10]);
        println!(
            "{id}: half {:.1} ms (view {:.1} layout {:.1} paint {:.1}), nine in ten {:.1} ms, {} nodes",
            half.0, ms(half.1.view), ms(half.1.layout), ms(half.1.paint), most.0, half.1.nodes
        );
        worst = worst.max(half.0);
    }
    worst
}

/// The wheel and two fingers, up and down the longest pages, frame by frame: (frames, the
/// ones that had to be viewed, pixels of the list painted, the thread's ms of half of them).
fn glides() -> Result<(usize, usize, usize, f32), String> {
    use crate::ui::transition::{set_motion, set_now, Motion};
    let mut app = app();
    set_motion(Motion::Full);
    let (mut frames, mut viewed, mut took) = (0, 0, Vec::new());
    let mut painted = 0;
    settings::SPARE.set(Duration::MAX);
    let mut now = std::time::Instant::now();
    for id in ["bar", "windows", "keyboard"] {
        set_now(Some(now));
        App::update(&mut app, Msg::SetUi(SECTION_KEY, page(id) as i64));
        let mut w = Window::new(PIXELS, SCALE);
        let mut shown = w.laid(|| App::view(&app, WINDOW, SCREEN));
        w.show(&shown.0, &shown.1);
        let edges = w.edges_of(&shown, settings::LIST);
        for i in 0..150 {
            // A step now and then, a burst of them, and back.
            if i % 30 == 0 || (60..75).contains(&i) {
                // (At another scale, or not at rest, it would move what the window has.)
                let at = crate::ui::scale::Scale::output(SCALE);
                let el = crate::ui::scale::viewing(at, || tween::at_rest(|| settings::view_on(&app.st, SCREEN)));
                if let Some(msg) = settings::wheel(&el, i < 100) {
                    App::update(&mut app, msg);
                }
            }
            now += Duration::from_micros(4167);
            set_now(Some(now));
            let t = worked();
            // Nothing goes: the window is not asked for a frame.
            if !App::animating(&app, WINDOW) && i % 30 != 0 {
                continue;
            }
            let glided = crate::ui::scale::viewing(crate::ui::scale::Scale::output(SCALE), || App::glided(&app, WINDOW));
            if !glided.is_some_and(|at| w.glide(&mut shown, &at)) {
                shown = w.laid(|| App::view(&app, WINDOW, SCREEN));
                viewed += 1;
            }
            w.show(&shown.0, &shown.1);
            took.push(ms(worked() - t));
            frames += 1;
            if i % 7 == 0 || (60..80).contains(&i) {
                let mut whole = Window::new(PIXELS, SCALE);
                settings::aside(|| whole.frame(|| App::view(&app, WINDOW, SCREEN)));
                let (a, b) = (w.canvas.as_ref().unwrap(), whole.canvas.as_ref().unwrap());
                // Where the list is cut a curve has another soft edge, by a bit.
                let wide = a.width() as usize;
                let same = |(i, (a, b)): (usize, (&[u8; 4], &[u8; 4]))| (a != b && !(edges.contains(&(i / wide)) && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) < 32))).then_some(i);
                let off = a.data().as_chunks::<4>().0.iter().zip(b.data().as_chunks::<4>().0).enumerate().find_map(same);
                if let Some(at) = off {
                    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-list");
                    std::fs::create_dir_all(&dir).unwrap();
                    a.save_png(dir.join("glided.png")).unwrap();
                    b.save_png(dir.join("whole.png")).unwrap();
                    set_now(None);
                    return Err(format!("{id}, frame {i}: another pixel at {:?}", (at % wide, at / wide)));
                }
            }
        }
        painted += w.of_list();
    }
    set_now(None);
    took.sort_by(f32::total_cmp);
    println!("{frames} frames, {viewed} viewed, {painted} px of the lists painted, half {:.2} ms, nineteen in twenty {:.2}", took[took.len() / 2], took[took.len() * 19 / 20]);
    Ok((frames, viewed, painted, took[took.len() / 2]))
}
/// A list on its way goes as it was painted: only what comes in is, and each frame is, to the
/// byte, the one painted whole.
#[test]
fn a_list_on_its_way_is_not_painted_again() {
    let check = || {
        // The colors are of the whole process, and another test may change them under this one.
        let mut said = Vec::new();
        let done = (0..4).find_map(|_| glides().map_err(|e| said.push(e)).ok());
        let (frames, viewed, painted, half) = done.unwrap_or_else(|| panic!("{said:?}"));
        assert!(viewed * 4 < frames, "{viewed} views in {frames} frames");
        // Each list is once whole, and then what comes in.
        assert!(painted < 18_000_000, "{painted} px");
        assert!(half < STEP / 3.0, "{half} ms a frame");
    };
    check();
    // On glass also where what is behind is another thing at each height, and at each side: a row
    // is the same wherever it is in the list.
    super::settings_glass::over_snow(check);
    super::settings_glass::over_paper("sierra", check);
    super::settings_glass::over_paper("ventanas", check);
}

/// The pointer goes down the rows and the categories: what lights up is small,
/// and so is what a frame of it costs (it is 4.17 ms at 240 Hz, for all the
/// windows; this build is about four times slower than the released one).
#[test]
fn the_pointer_over_the_rows_costs_what_lights_up() {
    let took = hovers();
    assert!(took < HOVER, "{took} ms to paint");
}
fn hovers() -> f32 {
    let mut app = app();
    app.st.ui.insert(SECTION_KEY, page("bar") as i64);
    let mut w = Window::new(PIXELS, SCALE);
    w.frame(|| App::view(&app, WINDOW, SCREEN));
    let mut worst: (f32, Cost) = Default::default();
    for x in [780.0, 1500.0] {
        let mut frames = Vec::new();
        for i in 0..120 {
            w.point(x, 380.0 + 7.0 * i as f32);
            let cost = w.frame(|| settings::view_on(&app.st, SCREEN));
            if cost.pixels > 0 {
                frames.push((ms(cost.layout + cost.paint), cost));
            }
        }
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(frames.len() > 5, "nothing lit up at {x}");
        let half = frames[frames.len() / 2];
        println!("at {x}: {} frames, half {:.2} ms (layout {:.2} paint {:.2}), worst {:.2}, {} px", frames.len(), half.0, ms(half.1.layout), ms(half.1.paint), frames[frames.len() - 1].0, half.1.pixels);
        if half.0 > worst.0 {
            worst = half;
        }
    }
    ms(worst.1.paint)
}

/// The volume goes up in its notice, a step in each frame.
fn levels() -> f32 {
    let mut app = app();
    let mut w = Window::new(PIXELS, SCALE);
    let mut frames: Vec<(f32, Cost)> = (0..90)
        .map(|i| {
            let t = worked();
            App::on_topic(&mut app, "osd", &serde_json::json!({"kind": "volume", "level": 5 + i, "seq": i + 1}));
            let told = worked() - t;
            let cost = w.frame(|| App::view(&app, notch::NOTE, SCREEN));
            (ms(told + cost.all()), cost)
        })
        .skip(10)
        .collect();
    assert!(frames.iter().filter(|f| f.1.pixels > 0).count() > 60, "it does not move");
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = frames[frames.len() / 2];
    println!("a level: half {:.2} ms (view {:.2} layout {:.2} paint {:.2}), nine in ten {:.2}, {} px", half.0, ms(half.1.view), ms(half.1.layout), ms(half.1.paint), frames[frames.len() * 9 / 10].0, half.1.pixels);
    half.0
}
/// A frame of it, in ms of this thread.
const LEVEL: f32 = 3.0;

/// What there is only for glass (the shades under what is written, the ink that follows what is
/// behind, the pieces, the lenses) is not even asked for in a theme of ink: not by the volume,
/// nor by a letter of a search, the pointer over the rows, or a page that comes.
#[test]
fn ink_pays_nothing_of_glass() {
    use crate::ui::glass::COSTS;
    let of: [(&str, fn() -> f32); 4] = [("the volume", levels), ("a letter", letters), ("the pointer", hovers), ("a page", pieces)];
    for (name, take) in of {
        COSTS.set(0);
        let took = take();
        assert_eq!(COSTS.get(), 0, "{name}");
        assert!(name != "the volume" || took < LEVEL * crate::ui::bench::crowd(), "{name}: {took} ms");
    }
    // (And it is counted.)
    super::settings_glass::over_snow(|| {
        hovers();
    });
    assert!(COSTS.get() > 100);
}

/// It opens, and goes to each of its pages: what is new in it is laid out in turns that leave
/// the others their frames, its words are shaped once for its view and its layout, and it is the
/// layout of always. With no time at all it ends too.
#[test]
fn it_opens_in_turns() {
    const TURN: f32 = 12.5;
    let check = || {
        let (mut app, mut most) = (app(), 0f32);
        for by in [Duration::from_micros(2500), Duration::ZERO] {
            let mut w = Window::new(PIXELS, SCALE);
            for (i, s) in SECTIONS.iter().enumerate() {
                app.st.ui.insert(SECTION_KEY, i as i64);
                let (turns, shaped, same) = w.opens(by, || settings::view_on(&app.st, SCREEN));
                assert!(same, "{}: another layout", s.id);
                let longest = ms(turns.iter().max().copied().unwrap_or_default());
                println!("{:>14}: {:3} turns, the longest {longest:4.1} ms, {shaped:3} texts", s.id, turns.len());
                most = most.max(longest);
                // Again it has them all.
                let (turns, shaped, _) = w.opens(by, || settings::view_on(&app.st, SCREEN));
                assert_eq!((turns.len(), shaped), (1, 0), "{}: its words again", s.id);
            }
        }
        most
    };
    let fits = |most: f32| most < TURN * crate::ui::bench::crowd();
    let took: Vec<f32> = (0..3).map(|_| check()).take_while(|most| !fits(*most)).collect();
    assert!(took.len() < 3, "a turn of the layout takes {took:.1?} ms");
}

/// What is behind it is asked for before it is laid out, and nothing of its glass is left out.
#[test]
fn it_is_where_it_says_before_it_is_laid_out() {
    super::settings_glass::over_snow(|| {
        for pos in ["top", "left", "right", "bottom"] {
            let mut app = app();
            let mut s = cfg::current();
            s.set_cli("bar.position", pos).unwrap();
            cfg::install(s);
            app.st.pos = super::BarPos::parse(pos).unwrap().shown();
            let r = settings::at(&app.st, SCREEN);
            let says = [r.x, r.y, r.x + r.w as i32, r.y + r.h as i32].map(|v| (v as f32 * SCALE) as i32);
            let is = Window::new(PIXELS, SCALE).glass_at(|| settings::view_on(&app.st, SCREEN)).expect("a pane of glass");
            println!("{pos}: {says:?} and it is {is:?}");
            // The engine asks by steps of 256.
            assert!((0..4).all(|i| (says[i] - is[i]).abs() < 24), "{pos}: {says:?} and it is {is:?}");
            let step = |r: [i32; 4]| [r[0].div_euclid(256), r[1].div_euclid(256), (r[2] + 255).div_euclid(256), (r[3] + 255).div_euclid(256)];
            assert_eq!(step(says), step(is), "{pos}: {says:?} and it is {is:?}");
        }
    });
}

/// Going to another page is painted by pieces, some each turn, so that what
/// else moves goes on: no piece may take a turn's time by itself.
#[test]
fn a_page_is_painted_in_small_pieces() {
    let took = pieces();
    assert!(took < PIECE, "a piece takes {took} ms");
}
/// The longest one of all the pages, in ms.
fn pieces() -> f32 {
    let mut worst = 0f32;
    let mut app = app();
    let mut w = Window::new(PIXELS, SCALE);
    for (i, s) in SECTIONS.iter().enumerate() {
        app.st.ui.insert(SECTION_KEY, i as i64);
        // (The first time its fonts and its texts are read too.) What a piece costs is the least
        // it took: the caches are shared with whatever else the machine is at.
        let mut runs: Vec<_> = (0..3).map(|_| w.pictures(|| settings::view_on(&app.st, SCREEN))).collect();
        let longest = |runs: &[Vec<Duration>]| {
            let least = |piece: usize| runs.iter().filter_map(|r| r.get(piece)).min().copied().unwrap_or_default();
            ms((0..runs[0].len()).map(least).max().unwrap_or_default())
        };
        for _ in 0..5 {
            if longest(&runs) < PIECE {
                break;
            }
            runs.push(w.pictures(|| settings::view_on(&app.st, SCREEN)));
        }
        let sum = |r: &Vec<Duration>| ms(r.iter().sum());
        let best = runs.iter().min_by(|a, b| sum(a).total_cmp(&sum(b))).unwrap();
        let most = longest(&runs);
        println!("{:>14}: {:2} pieces, {:4.1} ms, the longest {most:4.1}; the first time {:4.1}", s.id, best.len(), sum(best), sum(&runs[0]));
        worst = worst.max(most);
    }
    worst
}

/// A setting that changes while its page comes in, and the window around two pages: only the
/// pictures that are others are painted, and all of them are the ones painted from nothing.
#[test]
fn what_is_the_same_in_a_transition_is_painted_once() {
    let check = || {
        let mut app = app();
        app.st.ui.insert(SECTION_KEY, page("bar") as i64);
        let mut w = Window::new(PIXELS, SCALE);
        let view = |app: &ShellApp| tween::at_rest(|| settings::shown_on(&app.st, SCREEN));
        let was = view(&app);
        let mut s = cfg::current();
        s.set_cli("bar.autohide", if s.autohide() { "off" } else { "on" }).unwrap();
        cfg::install(s);
        let is = view(&app);
        let (painted, all, same) = w.renewed(|| was, || is);
        println!("a switch: {painted} pieces of {all}");
        assert!(same, "a switch: another picture");
        assert!(painted * 3 < all, "a switch: {painted} pieces of {all}");
        let was = view(&app);
        app.st.ui.insert(SECTION_KEY, page("dock") as i64);
        let is = view(&app);
        let (painted, all, same) = w.renewed(|| was, || is);
        println!("another page: {painted} pieces of {all}");
        assert!(same, "another page: another picture");
        assert!(painted < all, "another page: {painted} pieces of {all}");
    };
    check();
    super::settings_glass::over_snow(check);
}

/// The same budgets on glass, over a bright picture; a piece may take what a turn of 240 Hz has
/// in this build (4.17 ms in the released one, that is three times as quick): one of them is
/// the body of the whole window. With every core busy (the rest of the suite, somebody's
/// builds) the same work takes a thread up to twice as long, in ink too: then what is held is
/// how much more than in ink it is, measured right before.
#[test]
fn on_glass_it_is_as_quick() {
    const TURN: f32 = 12.5;
    /// Alone it is 2.4 to 3.6 times.
    const MORE: f32 = 4.2;
    let of: [(&str, f32, fn() -> f32); 4] = [("a letter", LETTER, letters), ("a step", STEP, steps), ("the pointer", HOVER, hovers), ("a piece", TURN, pieces)];
    for (name, budget, take) in of {
        let mut said = Vec::new();
        // Something else may have come in only one of the two.
        let fits = (0..3).any(|_| {
            let ink = take();
            let glass = std::cell::Cell::new(0.0);
            super::settings_glass::over_snow(|| glass.set(take()));
            said.push((ink, glass.get()));
            glass.get() < budget.max(ink * MORE)
        });
        println!("{name}: {said:.1?} ms in ink and on glass, of {budget}");
        assert!(fits, "{name}: {said:.1?} ms in ink and on glass, of {budget}");
    }
}

/// What a page and a click on a setting cost, to read.
#[test]
#[ignore = "prints what each page costs"]
fn bench_pages() {
    let mut app = app();
    let mut w = Window::new(PIXELS, SCALE);
    for _ in 0..2 {
        for (i, s) in SECTIONS.iter().enumerate() {
            let (msg, cost, _) = send(&mut app, &mut w, Msg::SetUi(SECTION_KEY, i as i64));
            println!(
                "{:>14}: msg {:4.1} view {:4.1} layout {:4.1} paint {:4.1}  {} nodes",
                s.id, ms(msg), ms(cost.view), ms(cost.layout), ms(cost.paint), cost.nodes
            );
        }
    }
}

/// Nothing is asked of the machine because of what somebody types: no scan, no
/// list, no device opened. A page asks for its own, and the camera is asked
/// what it offers once its row is in view.
#[test]
fn a_search_opens_no_device() {
    use settings_p2::{Wake, WOKEN};
    let mut app = app();
    crate::views::snip::cameras().push(crate::services::recorder::take::Device { path: "/none".into(), name: "Webcam".into() });
    let mut s = cfg::current();
    s.set_cli("other.capture_mic", "on").unwrap();
    cfg::install(s);
    let asked = || WOKEN.take();
    settings::shown_on(&app.st, SCREEN);
    assert_eq!(asked(), [Wake::Cameras], "their names, when it opens");
    for word in ["cámara", "webcam", "micrófono", "wifi", "bluetooth", "sonido", "pantalla", "monitor", "grabadora", "resolución"] {
        for text in word.char_indices().map(|(i, c)| &word[..i + c.len_utf8()]) {
            App::update(&mut app, Msg::Input(SEARCH, text.into()));
            for off in [0, 400, 4000, 40_000] {
                if let Some(Msg::ScrollUi(at, list, id, _, _)) = settings::wheel(&settings::shown_on(&app.st, SCREEN), true) {
                    (app.st.ui.insert(list, id), app.st.ui.insert(at, off));
                }
                App::view(&app, WINDOW, SCREEN);
                assert_eq!(asked(), [], "{text:?} at {off}");
                assert!(!super::mic::here(&app.st), "{text:?} opens the microphone");
            }
        }
        assert!(!settings::search(word).is_empty(), "{word:?} finds nothing");
    }
    App::update(&mut app, Msg::Input(SEARCH, String::new()));
    app.st.ui.insert(SECTION_KEY, page("recorder") as i64);
    App::view(&app, WINDOW, SCREEN);
    let modes = |w: &Vec<Wake>| w.iter().filter(|w| matches!(w, Wake::CameraModes(_))).count();
    assert_eq!(modes(&asked()), 0, "its row is further down");
    let mut opened = 0;
    for _ in 0..80 {
        let Some(down) = settings::wheel(&settings::shown_on(&app.st, SCREEN), true) else { break };
        App::update(&mut app, down);
        tween::at_rest(|| App::view(&app, WINDOW, SCREEN));
        App::view(&app, WINDOW, SCREEN);
        opened += modes(&asked());
    }
    assert_eq!(opened, 1, "once, in its page");
}

/// Every page and a few searches, at each part of the list: the pixels of the
/// list that leaves rows out are the ones of the whole list.
#[test]
fn what_is_out_of_view_changes_nothing_on_screen() {
    let mut app = app();
    assert!(notch::on());
    settings::SPARE.set(Duration::MAX);
    for (scale, screen, pixels) in [(SCALE, SCREEN, PIXELS), (1.0, Screen { width: 1280, height: 800 }, (1280, 800))] {
        for (id, query) in SECTIONS.iter().map(|s| (s.id, "")).chain([("bar", "p"), ("bar", "monitor"), ("bar", "nothing like it")]) {
            app.st.ui.insert(SECTION_KEY, page(id) as i64);
            settings::set_query(query.into());
            for part in 0..4 {
                let whole = |app: &ShellApp| tween::at_rest(|| settings::view_on(&app.st, screen));
                if part > 0 {
                    let mut steps = 0;
                    while let Some(Msg::ScrollUi(off, list, id, _, max)) = crate::ui::scale::viewing(crate::ui::scale::Scale::output(scale), || settings::wheel(&whole(&app), true)) {
                        app.st.ui.insert(list, id);
                        app.st.ui.insert(off, max * part / 3);
                        steps += 1;
                        if steps > 1 {
                            break;
                        }
                    }
                }
                let picture = |view: &dyn Fn() -> crate::ui::Element<Msg>| {
                    let mut w = Window::new(pixels, scale);
                    w.frame(view);
                    w.canvas.unwrap()
                };
                // Again if the whole one is another by then: some rows say
                // what time it is.
                let (mut all, mut some) = (picture(&|| whole(&app)), None);
                for _ in 0..5 {
                    some = Some(picture(&|| tween::at_rest(|| settings::shown_on(&app.st, screen))));
                    let again = picture(&|| whole(&app));
                    if std::mem::replace(&mut all, again.clone()).data() == again.data() {
                        break;
                    }
                }
                let some = some.unwrap();
                let off = all.data().iter().zip(some.data()).filter(|(a, b)| a != b).count();
                if off > 0 {
                    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-list");
                    std::fs::create_dir_all(&dir).unwrap();
                    all.save_png(dir.join(format!("{id}-{part}-all.png"))).unwrap();
                    some.save_png(dir.join(format!("{id}-{part}-some.png"))).unwrap();
                }
                if off > 0 {
                    let el = crate::ui::scale::viewing(crate::ui::scale::Scale::output(scale), || whole(&app));
                    let tall = |id: &str| crate::ui::scale::viewing(crate::ui::scale::Scale::output(scale), || crate::ui::locate(&el, screen.width as f32, screen.height as f32, &format!("settings_row_{id}"))).map(|r| r.3);
                    for (id, h) in settings::heights() {
                        if let Some(is) = tall(id).filter(|is| (is - h).abs() > 0.01) {
                            println!("{id}: {h} kept, {is} in the list");
                        }
                    }
                }
                assert_eq!((all.width(), all.height(), off), (some.width(), some.height(), 0), "{id} {query:?} at {part}/3, scale {scale}");
            }
        }
    }
    settings::reset_ui();
}

/// A list in view that gets longer takes its room, and one out of view too
/// once something was heard.
#[test]
fn a_list_that_grows_moves_what_is_under_it() {
    let mut app = app();
    app.st.ui.insert(SECTION_KEY, page("network") as i64);
    let most = |app: &ShellApp| match settings::wheel(&settings::shown_on(&app.st, SCREEN), true) {
        Some(Msg::ScrollUi(_, _, _, _, max)) => max,
        _ => 0,
    };
    settings::SPARE.set(Duration::MAX);
    let was = most(&app);
    let wifi = |n: usize| {
        let nets: Vec<_> = (0..n).map(|i| serde_json::json!({"ssid": format!("Red {i}"), "signal": 50, "secure": true, "active": false, "saved": true, "uuid": format!("u{i}")})).collect();
        let mut v = app.st.topic("wifi").clone();
        v["networks"] = nets.into();
        v
    };
    let many = wifi(30);
    App::on_topic(&mut app, "wifi", &many);
    let now = most(&app);
    assert!(now > was, "{was} px to scroll, then {now}");
    let whole = match settings::wheel(&settings::view_on(&app.st, SCREEN), true) {
        Some(Msg::ScrollUi(_, _, _, _, max)) => max,
        _ => 0,
    };
    assert_eq!(now, whole);
}
