//! The controls of a recording for the editor, over the closed notch, in a
//! window of their own: the extension (`modulos/grabadora.js`) leaves it out
//! of the video, where the notch under it is what shows. With the controls
//! hidden it is only a dot, which stops it, and what has to be known all the
//! same: that the keys are recorded, that the microphone is muted. The buttons
//! that throw the take away ask in their own place, and do it the second time.
//!
//! From left to right: how it goes, what goes in it, what is done with it, and
//! throwing it away, at the other end from the time and apart from the stop.

use serde_json::Value;

use super::super::{mic, Msg, State};
use super::kit::{self as k, ic};
use super::{bar, frame, Act as Notch, NOTCH, REC};
use crate::services::screenshot::record;
use crate::settings::tr;
use crate::theme;
use crate::ui::transition::scaled_ms;
use crate::ui::{self, tween, Align, Edges, Element, Radius, Screen, Style};

const GONE: &str = "notch/rec/gone";
/// The zoom key was pressed: it answers, for a moment.
const SAID: &str = "notch/rec/said";
const SAID_MS: u64 = 1100;
const POP: &str = "notch_rec/pop";
const POP_MS: u32 = 360;
/// How much of it is out of the edge, and how it comes on glass.
const OUT: &str = "notch_rec/out";
const COMES: tween::Spring = tween::Spring { period: 0.36, damping: 0.86, after: 0 };
/// How it lets go there, and when it is gone.
const GOES: tween::Spring = tween::Spring { period: 0.28, damping: 1.0, after: 0 };
const GOES_MS: u32 = 340;

/// Its buttons, and what they hold.
const SIDE: f32 = 32.0;
const ICON: f32 = 16.0;
const AIR: f32 = (SIDE - ICON) / 2.0;
/// The box of the lone dot.
const LONE: f32 = 40.0;

#[derive(Default)]
pub struct Model {
    /// What it says; what it said last while it goes away.
    now: Option<Value>,
    leaving: bool,
    marks: u64,
    said: bool,
}

/// A project is being recorded.
pub fn on(st: &State) -> bool {
    st.notch.rec.now.is_some()
}

/// Its window is up. The open notch has its place, and the capture bar.
pub fn shown(st: &State) -> bool {
    on(st) && !st.open.contains(NOTCH) && !st.open.contains(super::super::snip::WINDOW)
}

/// All of the closed notch is under it, as tall as it is: on glass the shadow of both would fall
/// in the same place.
pub fn covers(st: &State) -> bool {
    theme::is_glass() && shown(st) && !st.notch.rec.leaving && st.notch.rec.now.as_ref().is_some_and(|v| v["hidden"] != true)
}

/// It shows how loud the microphone is.
pub fn hears(st: &State) -> bool {
    let on = |v: &Value| v["active"] == true && v["hidden"] != true && v["mic"] == "on";
    shown(st) && !st.notch.rec.leaving && st.notch.rec.now.as_ref().is_some_and(on)
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != record::TOPIC {
        return Vec::new();
    }
    let v = st.topic(record::TOPIC).clone();
    let m = &mut st.notch.rec;
    if v["project"] == true {
        let marks = v["marks"].as_u64().unwrap_or(0);
        let more = marks > std::mem::replace(&mut m.marks, marks);
        let mut out = Vec::new();
        if m.now.replace(v).is_none() {
            tween::forget(REC);
            if theme::is_glass() { tween::value(OUT, 0.0, 0) } else { tween::glide(OUT, 0.0, 1.0, k::MS); 0.0 };
        } else if more {
            m.said = true;
            tween::glide(POP, 0.0, 1.0, POP_MS);
            out.push(Msg::Arm(SAID, SAID_MS));
        }
        if std::mem::take(&mut m.leaving) {
            out.push(Msg::Disarm(GONE));
        }
        return out;
    }
    if m.now.is_none() || std::mem::replace(&mut m.leaving, true) {
        return Vec::new();
    }
    vec![Msg::Arm(GONE, u64::from(scaled_ms(if theme::is_glass() { GOES_MS } else { k::MS })) + 30)]
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    if id == SAID {
        st.notch.rec.said = false;
        return Vec::new();
    }
    st.notch.rec = Model::default();
    tween::forget(REC);
    Vec::new()
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| w.to_string()).collect())
}

fn button(face: Vec<Element<Msg>>, tip: &str, name: &str, what: &str) -> Element<Msg> {
    ui::row(face)
        .spacing(4.0)
        .with(|s| {
            s.height = Some(SIDE);
            s.radius = Radius::all(SIDE / 2.0);
            s.padding = Edges::vh(0.0, AIR);
        })
        .valign(Align::Center)
        .hover(Style { background: Some(k::common_hover()), ..Style::new() })
        .on_click(run(&["rec", what]))
        .tooltip(tip)
        .key(name.to_owned())
}

/// Throws the take away, and with `again` begins another one: the first time
/// it asks, red and with its name, and the second one it does it.
fn drop_button(v: &Value, again: bool) -> Element<Msg> {
    let (what, icon, name, id) = if again {
        ("restart", ic::TAKE_AGAIN, tr("Reiniciar", "Restart"), "notch-rec-restart")
    } else {
        ("discard", ic::DELETE, tr("Descartar", "Discard"), "notch-rec-discard")
    };
    let asking = v["asking"] == what;
    let (lit, open) = if again { ("notch_rec/restart", "notch_rec/restart_name") } else { ("notch_rec/discard", "notch_rec/discard_name") };
    let t = k::lit(lit, asking);
    let mut face = vec![k::glyph(icon, ICON).valign(Align::Center)];
    let word = || k::bold(name).valign(Align::Center);
    face.extend(k::comes(open, asking, ui::width_of(&word(), 400.0, SIDE), 4.0, || word().with(|s| s.margin.right = 4.0)));
    let over = |a: f32| Style { background: Some(k::alarm().alpha(a)), ..Style::new() };
    // The trash opens, the arrow goes around: what is lost if it is pressed.
    let e = button(face, name, id, what).on_click(run(&["rec", what, "--ask"])).on_release().hints().with(|s| {
        s.background = Some(k::alarm().alpha(t));
        s.color = Some(k::bg().mix(k::text(), t));
        s.raw_color = true;
    });
    if asking { e.hover(over(0.9)).pressed(over(0.8)) } else { e }
}

/// The microphone and how loud it is: a press takes it out of the video,
/// which stays in sight. `short`: with the line under it.
fn mic_button(level: mic::Level, off: bool, short: bool) -> Element<Msg> {
    let t = k::lit("notch_rec/mic", off);
    let icon = k::either("notch_rec/mic_icon", off, (ic::MIC_OFF, ic::MIC), ICON);
    let line = mic::line(if off { mic::Level::default() } else { level }).with(|s| {
        s.width = Some(if short { ICON } else { LEVEL });
        s.opacity *= 1.0 - 0.6 * t;
    });
    let face = if short {
        let line = line.valign(Align::End).with(|s| s.margin.bottom = 3.0);
        vec![ui::overlay(vec![icon.valign(Align::Center), line])]
    } else {
        vec![icon, line]
    };
    let tip = if off { tr("Activar el micrófono", "Unmute microphone") } else { tr("Silenciar el micrófono", "Mute microphone") };
    button(face, tip, "notch-rec-mic", "mic").with(|s| {
        // On glass the red of a letter is nearly white: there it is the box that is red.
        if theme::is_glass() {
            s.background = Some(k::alarm().alpha(0.42 * t));
            return;
        }
        s.background = Some(k::red().alpha(0.22 * t));
        s.color = Some(k::red().mix(k::text(), t));
    })
}
/// How long the line of the microphone is.
const LEVEL: f32 = 28.0;

/// How long the disk lets it go on, once that is not much.
fn disk(secs: u64) -> Element<Msg> {
    let e = ui::row(vec![k::glyph(ic::DISK_LOW, ICON), k::bold(record::clock(secs)).valign(Align::Center)]).spacing(5.0).valign(Align::Center);
    e.tooltip(tr("Espacio en disco", "Disk space")).key("notch-rec-room").with(|s| {
        s.color = Some(red_ink());
        s.margin = Edges { left: 4.0, right: 6.0, ..Edges::ZERO };
    })
}

/// The one that ends it is red: on glass, a drop of it.
fn stop(e: Element<Msg>) -> Element<Msg> {
    if !theme::is_glass() {
        return e.with(|s| s.color = Some(k::red()));
    }
    let drop = |c| { let mut s = Style::new(); s.fill(k::geled(c)); s };
    let e = e.with(|s| {
        s.fill(k::geled(k::alarm()));
        (s.color, s.raw_color) = (Some(k::bg()), true);
    });
    e.hover(k::under_pointer(k::geled(k::alarm()))).pressed(drop(k::alarm()))
}

/// A mark of that ink, `r` round. A picture and not a box: the ink of a box is not turned over
/// what is light behind the glass.
pub fn mark_of(ink: ui::Color, r: f32) -> Element<Msg> {
    let mark = move |w: u32, h: u32| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let (w, h) = (w as f32, h as f32);
        let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        paint.set_color_rgba8(ink.r, ink.g, ink.b, ink.a);
        pm.fill_path(&k::round_rect(0.0, 0.0, w, h, if r > 0.0 { w.min(h) / 2.0 } else { 0.0 })?, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        Some(pm)
    };
    let gen = u64::from_le_bytes([ink.r, ink.g, ink.b, ink.a, u8::from(r > 0.0), 0x0d, 0x0c, 0x4b]);
    ui::canvas(gen, mark).with(|s| (s.color, s.raw_color) = (Some(ink), true))
}

fn dot(paused: bool) -> Element<Msg> {
    // On glass one that waits is a mark, whose ink turns over what is as light as it.
    if paused && theme::is_glass() {
        return mark_of(k::text2(), 5.0).halign(Align::Center).valign(Align::Center).with(|s| (s.width, s.height) = (Some(10.0), Some(10.0)));
    }
    ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(10.0);
        s.height = Some(10.0);
        s.radius = Radius::all(5.0);
        s.background = Some(if paused { k::text3() } else { k::alarm() });
    })
}

/// `on` for a moment after a zoom was asked for, and `off` the rest: the icon
/// jumps, lit. `wide`: what it takes, whatever it shows.
fn answer(said: bool, icon: &str, off: Element<Msg>, wide: f32) -> Element<Msg> {
    let t = k::lit("notch_rec/said", said);
    if t < 0.5 {
        return off.with(|s| s.opacity *= 1.0 - 2.0 * t);
    }
    let p = tween::value(POP, 1.0, POP_MS);
    let size = (ICON * (1.0 + 0.25 * (p * std::f32::consts::PI).sin())).round();
    k::glyph(icon, size).halign(Align::Center).with(|s| {
        s.color = Some(if theme::is_glass() { k::accent_ink() } else { k::accent() });
        s.opacity *= 2.0 * t - 1.0;
        s.margin = Edges::vh(0.0, (wide - size) / 2.0);
    })
}

/// The dot, or that a zoom was asked for with the keys, where no button says it.
fn light(m: &Model, paused: bool) -> Element<Msg> {
    answer(m.said, ic::ZOOM_MARK, dot(paused), 10.0)
}

/// The red of a glyph on the bare pane: on glass, with some of the text in it, or it is on the
/// edge of what reads there.
fn red_ink() -> ui::Color {
    if theme::is_glass() { k::red().mix(k::text(), 0.6) } else { k::red() }
}

/// That what is pressed is being recorded: never without a sign of it. A key
/// is only the shortcuts, and the whole keyboard, in red, all that is typed.
fn keys(v: &Value, paused: bool) -> Option<Element<Msg>> {
    let (icon, color, tip) = match v["keys"].as_str()? {
        "shortcuts" => (ic::PRESSED, k::text2(), tr("Grabando los atajos", "Recording shortcuts")),
        "all" => (ic::KEYBOARD, red_ink(), tr("Grabando todo lo que escribes", "Recording everything you type")),
        _ => return None,
    };
    let e = k::glyph(icon, ICON).with(|s| s.color = Some(if paused { k::text3() } else { color }));
    Some(ui::row(vec![e.valign(Align::Center)]).valign(Align::Center).tooltip(tip).key("notch-rec-keys"))
}

fn zoom_button() -> bool {
    crate::settings::current().b("recorder.bar.zoom_mark")
}

/// What goes when there is little room, one more each time: the line of the
/// microphone goes under it, and then the buttons that are somewhere else too,
/// in the window of the camera or as a shortcut. What says how the take goes,
/// the pause and the stop are always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Less {
    Nothing,
    Level,
    Restart,
    Camera,
    Zoom,
    Discard,
}
const LESS: [Less; 6] = [Less::Nothing, Less::Level, Less::Restart, Less::Camera, Less::Zoom, Less::Discard];

/// All that fits in `room`.
fn fitting(m: &Model, v: &Value, level: mic::Level, room: f32) -> Element<Msg> {
    let fits = |e: &Element<Msg>| ui::width_of(e, 8192.0, bar::CLOSED.1) <= room;
    LESS.iter().map(|less| row(m, v, level, *less)).find(fits).unwrap_or_else(|| row(m, v, level, Less::Discard))
}

/// What it says, and what fits in it. `level`: of the microphone.
fn row(m: &Model, v: &Value, level: mic::Level, less: Less) -> Element<Msg> {
    let middle = |e: Element<Msg>| e.valign(Align::Center);
    if v["saving"] == true {
        return ui::row(vec![middle(dot(true)), middle(k::bold(tr("Guardando", "Saving")))]).spacing(10.0);
    }
    let paused = v["paused"] == true;
    let time = record::clock(v["elapsed"].as_u64().unwrap_or(0));
    // Room for the widest digits: the buttons hold still.
    let room = if time.len() > 5 { 54.0 } else { 40.0 };
    let color = if paused { k::text2() } else { k::text() };
    let time = middle(k::bold(time)).with(|s| {
        s.min_width = Some(room);
        s.margin = Edges { left: 6.0, right: 2.0, ..Edges::ZERO };
        s.color = Some(color);
    });
    let tip = if paused { tr("Seguir", "Resume") } else { tr("Pausar", "Pause") };
    let face = k::either("notch_rec/paused", paused, (ic::RESUME, ic::PAUSE), ICON);
    let zooms = zoom_button() && less < Less::Zoom;
    let first = if zooms { dot(paused) } else { light(m, paused) };
    let mut says = vec![
        // As far from its end as the last icon from the other one.
        ui::row(vec![middle(first)]).valign(Align::Center).with(|s| s.margin.left = AIR),
        time,
    ];
    says.extend(keys(v, paused).map(|e| {
        e.with(|s| {
            s.height = Some(SIDE);
            s.padding = Edges::vh(0.0, AIR / 2.0);
        })
    }));
    says.extend(v["room"].as_u64().map(disk));
    let mut inside: Vec<_> = v["mic"].as_str().map(|on| mic_button(level, on == "off", less >= Less::Level)).into_iter().collect();
    if v["camera"] == true && less < Less::Camera {
        let seen = super::cam::wanted();
        let face = k::either("notch_rec/camera", seen, (ic::SELF_VIEW, ic::SELF_VIEW_OFF), ICON);
        inside.push(button(vec![middle(face)], tr("Verme", "Self view"), "notch-rec-camera", "camera"));
    }
    let mut does = Vec::new();
    if zooms {
        let look = answer(m.said, k::g::CHECK, k::glyph(ic::ZOOM_MARK, ICON), ICON);
        let lit = k::accent_soft().alpha(k::lit("notch_rec/said", m.said) * f32::from(k::accent_soft().a) / 255.0);
        does.push(button(vec![middle(look)], tr("Zoom aquí", "Zoom here"), "notch-rec-mark", "mark").with(|s| s.background = Some(lit)));
    }
    does.push(button(vec![middle(face)], tip, "notch-rec-pause", "pause"));
    does.push(
        stop(button(vec![middle(k::glyph(ic::STOP, ICON))], tr("Detener", "Stop"), "notch-rec-stop", "stop").on_release()),
    );
    // What asks is there to be answered.
    let there = |again: bool, gone: Less| less < gone || v["asking"] == if again { "restart" } else { "discard" };
    let drops = [(true, Less::Restart), (false, Less::Discard)].into_iter().filter(|(again, gone)| there(*again, *gone));
    let groups = [says, inside, does, drops.map(|(again, _)| drop_button(v, again)).collect()];
    let mut all = Vec::new();
    for group in groups.into_iter().filter(|g| !g.is_empty()) {
        if !all.is_empty() {
            all.push(k::vline().valign(Align::Center).with(|s| {
                s.height = Some(ICON);
                s.margin = Edges::vh(0.0, 4.0);
            }));
        }
        all.extend(group);
    }
    ui::row(all).spacing(4.0)
}

/// The `notch_rec` window.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let m = &st.notch.rec;
    let Some(v) = &m.now else {
        return ui::spacer();
    };
    let (h, wide) = (bar::CLOSED.1, screen.width as f32);
    let to = f32::from(!m.leaving);
    let out = if theme::is_glass() { tween::spring(OUT, to, if m.leaving { GOES } else { COMES }, 0.004) } else { tween::value(OUT, to, k::MS) };
    let slide = |e: Element<Msg>| e.with(|s| s.margin.top = h * (out - 1.0));
    // The middle and the width of the notch under it, and the room there is.
    let closed = if super::top() { bar::closed_in(st, screen) } else { (wide / 2.0, 0.0, wide - 2.0 * (bar::CLOSED.1 + bar::AROUND)) };
    if v["hidden"] == true {
        let paused = v["paused"] == true || v["saving"] == true;
        // What the keys ask has no button here to say it.
        let asks = match v["asking"].as_str() {
            Some("restart") => Some(ic::TAKE_AGAIN),
            Some(_) => Some(ic::DELETE),
            None => v["room"].is_u64().then_some(ic::DISK_LOW),
        };
        let face = match asks {
            Some(icon) => k::glyph(icon, ICON).with(|s| s.color = Some(red_ink())),
            None => light(m, paused),
        };
        // Neither what is typed nor a voice that is lost goes without a word.
        let muted = (v["mic"] == "off").then(|| {
            let ink = match () {
                () if paused => k::text3(),
                () => red_ink(),
            };
            let icon = k::glyph(ic::MIC_OFF, ICON).with(|s| s.color = Some(ink));
            icon.valign(Align::Center).tooltip(tr("Micrófono silenciado", "Microphone muted")).key("notch-rec-muted")
        });
        let all: Vec<_> = [Some(face.valign(Align::Center)), keys(v, paused), muted].into_iter().flatten().collect();
        let lone = LONE + 26.0 * (all.len() - 1) as f32;
        let inside = ui::row(all).spacing(10.0).halign(Align::Center).valign(Align::Center);
        let mut e = frame::hanging(inside.expand(true), lone, h, h / 2.0, Edges::ZERO).key("notch-rec-dot");
        if v["active"] == true {
            e = e.on_click(run(&["rec", "stop"])).on_release().tooltip(tr("Detener", "Stop"));
        }
        // Beside the closed notch, or in its place.
        // On glass their joints would cross: each has the room of its own.
        let apart = if theme::is_glass() { 2.0 * frame::JOINT + 2.0 } else { 14.0 };
        let at = if closed.1 > 0.0 { closed.0 + (closed.1 + lone) / 2.0 + apart } else { closed.0 };
        return ui::column(vec![frame::hung_at(slide(e), at, lone, wide)]);
    }
    let content = fitting(m, v, mic::level(st), closed.2 - 2.0 * PAD);
    // All of the notch under it, which would show beside it.
    let own = ui::width_of(&content, 8192.0, h);
    let w = (own + 2.0 * PAD).max(closed.1);
    let whole = |inside: Element<Msg>, w: f32, pad: f32| {
        frame::hanging(inside.halign(Align::Center), w, h, h / 2.0, Edges::vh(0.0, pad)).on_click(Msg::Notch(Notch::Dash)).key("notch-rec")
    };
    if theme::is_glass() && closed.1 > 0.0 {
        // Of the same water as the notch it covers, whose rim would show under one that slides:
        // it takes its place, gets as wide as it needs, and then says it.
        let (over, wider) = ((out / COVERS).clamp(0.0, 1.0), ((out - COVERS) / (1.0 - COVERS)).max(0.0));
        let now = closed.1 + (w - closed.1) * wider;
        let says = ((wider - 0.88) / 0.10).clamp(0.0, 1.0);
        let e = whole(content.with(|s| s.opacity *= says), now, ((now - own) / 2.0).max(0.0)).with(|s| s.opacity = over);
        return ui::column(vec![frame::hung_at(e, closed.0, now, wide)]);
    }
    ui::column(vec![frame::hung_at(slide(whole(content, w, PAD)), closed.0, w, wide)])
}
/// So much of its way it only covers the notch.
const COVERS: f32 = 0.25;
const PAD: f32 = 14.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recorder::take;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::theme::{self, ColorStyle, Theme};
    use serde_json::json;

    fn beside(pos: &str) -> State {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(pos.into())).unwrap();
        cfg::install(s);
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        crate::views::ShellApp::new().st
    }

    fn say(st: &mut State, v: Value) -> Vec<Msg> {
        st.topics.insert(record::TOPIC, v);
        topic(st, record::TOPIC)
    }

    fn going() -> Value {
        json!({"active": true, "elapsed": 65, "paused": false, "project": true, "hidden": false, "marks": 0})
    }

    #[test]
    fn only_a_project_has_them_and_they_give_way_to_the_notch() {
        let mut st = beside("top");
        say(&mut st, json!({"active": true, "elapsed": 1, "paused": false}));
        assert!(!shown(&st), "the quick video has its pill");
        say(&mut st, going());
        assert!(shown(&st));
        st.open.insert(NOTCH);
        assert!(!shown(&st));
        st.open.clear();
        // Saving it is part of it; then it goes, once.
        assert!(say(&mut st, json!({"active": false, "saving": true, "project": true})).is_empty() && shown(&st));
        assert!(matches!(say(&mut st, json!({"active": false}))[..], [Msg::Arm(GONE, _)]));
        assert!(say(&mut st, json!({"active": false})).is_empty() && shown(&st));
        super::timer(&mut st, GONE);
        assert!(!shown(&st) && !tween::moving(REC));
        theme::scoped(None);
    }

    /// On glass they come out of the notch they cover: never narrower than it, always at the
    /// edge, and with nothing said that has no room.
    #[test]
    fn on_glass_they_swell_out_of_the_notch() {
        use crate::ui::transition::{motion, set_now, Motion};
        use std::time::{Duration, Instant};
        if motion() != Motion::Full {
            return;
        }
        let mut st = beside("top");
        crate::theme::scoped_palette(Some(crate::theme::Palette::Glass));
        let screen = Screen { width: 2048, height: 1280 };
        let t0 = Instant::now();
        let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        let seen = |st: &State| {
            let e = view(st, screen);
            let (x, y, w, _) = ui::panes(&e, 2048.0, 1280.0)[0].0;
            let says = ui::marks(&e, 2048.0, 1280.0).iter().filter(|m| !m.0.is_empty()).map(|m| m.2).fold(0.0, f32::max);
            (x, y, w, says)
        };
        at(0);
        let mut v = going();
        (v["mic"], v["camera"]) = (json!("on"), json!(true));
        say(&mut st, v);
        let closed = bar::closed_in(&st, screen).1;
        assert_eq!(seen(&st).2, closed);
        for ms in (0..1200).step_by(4) {
            at(ms);
            let (_, y, w, says) = seen(&st);
            assert!(y == 0.0 && w >= closed, "{ms}: {y} {w}");
            assert!(says <= 0.02 || w > closed + 0.8 * (tween::at_rest(|| seen(&st)).2 - closed), "{ms}: {says} of it in {w}");
        }
        assert_eq!((seen(&st).3, tween::moving(REC)), (1.0, false));
        say(&mut st, json!({"active": false}));
        at(1200 + u64::from(GOES_MS) + 30);
        seen(&st);
        at(1200 + 2 * u64::from(GOES_MS) + 60);
        let (_, _, w, says) = seen(&st);
        assert!((w - closed).abs() < 1.0 && says < 0.02, "{w} {says}");
        crate::theme::scoped_palette(None);
        theme::scoped(None);
        set_now(None);
    }

    /// The zoom button is only there if it was asked for, and pressing it (or
    /// its shortcut) is answered for a moment, never with a count.
    #[test]
    fn the_zoom_button_is_asked_for_and_answers() {
        let screen = Screen { width: 1920, height: 1200 };
        let wide = |st: &State| ui::width_of(&row(&st.notch.rec, st.notch.rec.now.as_ref().unwrap(), mic::level(st), Less::Nothing), 8192.0, 40.0);
        for button in [false, true] {
            let mut st = beside("top");
            let mut s = cfg::current();
            s.set("recorder.bar.zoom_mark", Val::Bool(button)).unwrap();
            cfg::install(s);
            say(&mut st, going());
            let there = |st: &State| ui::keyed_mut(&mut view(st, screen), "notch-rec-mark").is_some();
            assert_eq!(there(&st), button);
            if button {
                assert_eq!(ui::acts_on(&view(&st, screen), "notch-rec-mark", 1), ui::Acts::Press);
            }
            let before = wide(&st);
            let mut v = going();
            v["marks"] = json!(3);
            assert!(matches!(say(&mut st, v.clone())[..], [Msg::Arm(SAID, SAID_MS)]));
            assert!(st.notch.rec.said && there(&st) == button);
            tween::forget("notch_rec/said");
            tween::forget(POP);
            assert!((wide(&st) - before).abs() < 0.01, "nothing beside it moves");
            // The next second says the same: nobody pressed it again.
            assert!(say(&mut st, v).is_empty());
            assert!(super::timer(&mut st, SAID).is_empty() && shown(&st) && !st.notch.rec.said);
        }
        cfg::install(Settings::builtin());
        theme::scoped(None);
    }

    /// What throws the take away says so in its place before it does it; the
    /// microphone has its button only in a take that has it.
    #[test]
    fn it_asks_before_it_throws_the_take_away() {
        let screen = Screen { width: 1920, height: 1200 };
        let mut st = beside("top");
        say(&mut st, going());
        let runs = |st: &State, key: &str| {
            let mut e = view(st, screen);
            let b = ui::keyed_mut(&mut e, key)?;
            let Some(Msg::Run(words)) = b.on_click.clone() else { panic!("{key}") };
            assert!(take::control(&words), "{words:?}: a click of ours");
            Some((words.join(" "), b.style.background))
        };
        let wide = |st: &State| ui::width_of(&row(&st.notch.rec, st.notch.rec.now.as_ref().unwrap(), mic::level(st), Less::Nothing), 8192.0, 40.0);
        assert_eq!(runs(&st, "notch-rec-mic"), None);
        for (what, key) in [("discard", "notch-rec-discard"), ("restart", "notch-rec-restart")] {
            say(&mut st, going());
            tween::forget(REC);
            tween::forget("notch_rec");
            let (words, plain) = runs(&st, key).unwrap();
            assert_eq!((words, plain), (format!("rec {what} --ask"), Some(k::red().alpha(0.0))));
            assert_eq!(ui::acts_on(&view(&st, screen), key, 1), ui::Acts::Release);
            let before = wide(&st);
            let mut v = going();
            v["asking"] = json!(what);
            say(&mut st, v);
            tween::forget("notch_rec");
            assert_eq!(runs(&st, key).unwrap().1, Some(k::red()));
            assert!(wide(&st) > before + 20.0, "its name comes out");
        }
        let mut v = going();
        (v["mic"], v["room"]) = (json!("on"), json!(95));
        say(&mut st, v.clone());
        assert_eq!(runs(&st, "notch-rec-mic").unwrap().0, "rec mic");
        assert!(ui::keyed_mut(&mut view(&st, screen), "notch-rec-room").is_some());
        assert!(hears(&st), "its level is on screen");
        v["mic"] = json!("off");
        say(&mut st, v.clone());
        assert!(!hears(&st), "muted there is nothing to hear");
        (v["mic"], v["hidden"]) = (json!("on"), json!(true));
        say(&mut st, v);
        assert!(!hears(&st), "the dot shows none");
        theme::scoped(None);
    }

    /// With everything on, what says how it goes, the pause and the stop are
    /// there however little room there is, and what asks comes back.
    #[test]
    fn what_goes_with_little_room() {
        const KEYS: [(&str, Less); 9] = [
            ("notch-rec-keys", Less::Nothing), ("notch-rec-room", Less::Nothing), ("notch-rec-mic", Less::Nothing), ("notch-rec-pause", Less::Nothing), ("notch-rec-stop", Less::Nothing),
            ("notch-rec-restart", Less::Restart), ("notch-rec-camera", Less::Camera), ("notch-rec-mark", Less::Zoom), ("notch-rec-discard", Less::Discard),
        ];
        let mut st = beside("top");
        let mut s = cfg::current();
        s.set("recorder.bar.zoom_mark", Val::Bool(true)).unwrap();
        cfg::install(s);
        let mut v = going();
        (v["mic"], v["camera"], v["keys"], v["room"]) = (json!("on"), json!(true), json!("all"), json!(95));
        say(&mut st, v.clone());
        let (m, level) = (&st.notch.rec, mic::Level::default());
        let wide = |e: &Element<Msg>| ui::width_of(e, 8192.0, 40.0);
        let has = |e: &mut Element<Msg>, key: &str| ui::keyed_mut(e, key).is_some();
        let mut before = f32::INFINITY;
        for less in LESS {
            let mut e = row(m, &v, level, less);
            assert!(wide(&e) < before, "{less:?} saves something");
            before = wide(&e);
            for (key, gone) in KEYS {
                assert_eq!(has(&mut e, key), gone == Less::Nothing || less < gone, "{key} with {less:?}");
            }
            // As much as fits, and no less than that.
            let mut fit = fitting(m, &v, level, before);
            assert_eq!((wide(&fit), has(&mut fit, "notch-rec-restart")), (before, less < Less::Restart));
        }
        v["asking"] = json!("discard");
        let mut e = fitting(m, &v, level, 10.0);
        assert!(has(&mut e, "notch-rec-discard") && !has(&mut e, "notch-rec-restart"));
        // A big screen has room for all of it, with the bar on top or beside.
        for (pos, w, all) in [("top", 1920, true), ("left", 1920, true), ("top", 1000, false), ("left", 1000, true)] {
            let mut st = beside(pos);
            let mut s = cfg::current();
            s.set("recorder.bar.zoom_mark", Val::Bool(true)).unwrap();
            cfg::install(s);
            v["asking"] = Value::Null;
            say(&mut st, v.clone());
            let e = &mut view(&st, Screen { width: w, height: 1200 });
            assert_eq!(has(e, "notch-rec-restart"), all, "{pos} {w}");
            assert!(has(e, "notch-rec-stop"));
        }
        cfg::install(Settings::builtin());
        theme::scoped(None);
    }

    /// With only the dot, a voice that is not recorded is still said.
    #[test]
    fn the_dot_says_that_the_microphone_is_muted() {
        let mut st = beside("top");
        let screen = Screen { width: 1920, height: 1200 };
        for (mic, there) in [(Value::Null, false), (json!("on"), false), (json!("off"), true)] {
            let mut v = going();
            (v["mic"], v["hidden"]) = (mic, json!(true));
            say(&mut st, v);
            assert_eq!(ui::keyed_mut(&mut view(&st, screen), "notch-rec-muted").is_some(), there);
        }
        theme::scoped(None);
    }

    /// Only a recording with a camera has the button of its window.
    #[test]
    fn oneself_is_there_with_the_camera() {
        let mut st = beside("top");
        let screen = Screen { width: 1920, height: 1200 };
        let mut there = |camera: Value| {
            let mut v = going();
            v["camera"] = camera;
            say(&mut st, v);
            ui::keyed_mut(&mut view(&st, screen), "notch-rec-camera").is_some()
        };
        assert!(!there(Value::Null) && !there(json!(false)) && there(json!(true)));
        theme::scoped(None);
    }

    /// With the controls or with only the dot.
    #[test]
    fn it_says_that_the_keys_are_recorded() {
        let screen = Screen { width: 1920, height: 1200 };
        let mut st = beside("top");
        for hidden in [false, true] {
            for (mode, there) in [("off", false), ("shortcuts", true), ("all", true)] {
                let mut v = going();
                (v["hidden"], v["keys"]) = (json!(hidden), json!(mode));
                say(&mut st, v);
                assert_eq!(ui::keyed_mut(&mut view(&st, screen), "notch-rec-keys").is_some(), there, "{mode} {hidden}");
            }
        }
        theme::scoped(None);
    }

    #[test]
    fn what_each_thing_does() {
        for pos in ["top", "left"] {
            let mut st = beside(pos);
            say(&mut st, going());
            tween::forget(REC);
            let screen = Screen { width: 1920, height: 1200 };
            let e = view(&st, screen);
            // Only what ends it waits for the button to be let go.
            assert_eq!(ui::acts_on(&e, "notch-rec-stop", 1), ui::Acts::Release);
            assert_eq!(ui::acts_on(&e, "notch-rec-pause", 1), ui::Acts::Press);
            let mut hidden = going();
            hidden["hidden"] = json!(true);
            say(&mut st, hidden);
            let mut e = view(&st, screen);
            assert_eq!(ui::acts_on(&e, "notch-rec-dot", 1), ui::Acts::Release);
            assert!(ui::keyed_mut(&mut e, "notch-rec-stop").is_none());
        }
        theme::scoped(None);
    }

    /// Every state of them in one sheet for each theme, and with less room each
    /// time: `scripts/dev/cargo-prueba test --lib render_the_controls -- --ignored` →
    /// target/notch-shots/rec-*.png
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_the_controls() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/notch-shots");
        let with = |more: Value| {
            let mut v = going();
            (v["mic"], v["camera"], v["keys"]) = (json!("on"), json!(true), json!("shortcuts"));
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let all = json!({"keys": "all", "room": 95, "elapsed": 4210});
        let states = [
            (1920, true, going()),
            (1920, false, with(json!({}))),
            (1920, false, with(json!({"paused": true}))),
            (1920, false, with(json!({"mic": "off"}))),
            (1920, false, with(json!({"asking": "discard"}))),
            (1920, false, with(json!({"asking": "restart"}))),
            (1920, true, with(all.clone())),
            (1180, true, with(all.clone())),
            (1120, true, with(all.clone())),
            (1060, true, with(all.clone())),
            (1000, true, with(all.clone())),
            (900, true, with(all.clone())),
            (900, true, with(json!({"keys": "all", "room": 95, "asking": "discard"}))),
            (1920, false, with(json!({"hidden": true, "keys": "off"}))),
            (1920, false, with(json!({"hidden": true}))),
            (1920, false, with(json!({"hidden": true, "keys": "all", "mic": "off"}))),
            (1920, false, with(json!({"hidden": true, "keys": "off", "mic": "off", "asking": "discard"}))),
        ];
        const ROW: f32 = 64.0;
        for theme in [Theme::Dark, Theme::Light] {
            let rows = states.iter().map(|(w, zoom, v)| {
                let mut st = beside("top");
                let mut s = cfg::current();
                s.set("recorder.bar.zoom_mark", Val::Bool(*zoom)).unwrap();
                cfg::install(s);
                theme::scoped(Some((theme, ColorStyle::Nosbar)));
                st.topics.insert(mic::TOPIC, json!({"level": 62, "cut": false}));
                say(&mut st, v.clone());
                for what in [REC, "notch_rec"] {
                    tween::forget(what);
                }
                let e = view(&st, Screen { width: *w, height: 1200 });
                ui::row(vec![e.expand(true)]).halign(Align::Center).with(|s| (s.width, s.height) = (Some(*w as f32), Some(ROW)))
            });
            let page = ui::column(rows.collect()).with(|s| s.background = Some(k::common()));
            let file = out.join(format!("rec-{}.png", theme.as_str()));
            let h = (ROW * states.len() as f32) as u32;
            ui::render_to_png_scaled(page, 1920, h, ui::scale::Scale::new(4.0 / 3.0), None, &file).unwrap();
        }
        cfg::install(Settings::builtin());
        theme::scoped(None);
    }
}
