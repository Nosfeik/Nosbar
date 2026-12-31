//! What is going on now, in the bar: a recording (time, pause, stop), the
//! microphone, the camera or the screen in use, the keyboard's layout and
//! caps lock, the sessions of Claude Code (`pop_claude`) and the VPN
//! (`bar_vpn`).

use serde_json::Value;

use super::super::{Msg, State};
use super::bar::PILL;
use super::kit::{self as k, g, ic, vbool};
use super::{bar, bar_vpn, data, pop_claude};
use crate::services::recorder::take::level::LISTENER;
use crate::services::screenshot::record;
use crate::settings::tr;
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, Radius, Style};

/// The pills, only while there is something to show, but the ones the bar has
/// no room for (`out`).
pub fn view(st: &State, out: &[&str]) -> Vec<Element<Msg>> {
    let now = st.topic(record::TOPIC);
    let claude = (!out.contains(&pop_claude::NAME)).then(|| pop_claude::pill(st, bar::there(pop_claude::COUNT, out))).flatten();
    recording(now).into_iter().chain(privacy(data(st, "privacy"), now)).chain(keyboard(st)).chain(claude).chain(bar_vpn::view(st, out)).collect()
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| w.to_string()).collect())
}

fn small(face: Element<Msg>, tip: &str, name: &str, msg: Msg) -> Element<Msg> {
    const SIDE: f32 = PILL - 8.0;
    ui::row(vec![face.expand(true)])
        .with(|s| {
            s.width = Some(SIDE);
            s.height = Some(SIDE);
            s.radius = Radius::all(SIDE / 2.0);
        })
        .valign(Align::Center)
        .hover(Style { background: Some(k::common()), ..Style::new() })
        .on_click(msg)
        .tooltip(tip)
        .key(name.to_owned())
}

/// The red of what is being recorded, or shared: on glass with a bit of the text in it, or in light over
/// something dark it was 2.5 to 1, and its square had a white glow around it.
fn red() -> crate::ui::Color {
    if crate::theme::is_glass() { bar::alarm().mix(k::text(), 0.80) } else { bar::alarm() }
}

/// The video being recorded, or the seconds left before a capture.
pub(super) fn recording(rec: &Value) -> Option<Element<Msg>> {
    let up = bar::upright();
    // Paddings and margins are given for a pill lying down.
    let turned = |e: Edges| if up { Edges { top: e.left, bottom: e.right, ..Edges::ZERO } } else { e };
    let shape = |children: Vec<Element<Msg>>, pad: Edges| {
        bar::line(children).with(|s| {
            if up {
                s.width = Some(PILL);
            } else {
                s.height = Some(PILL);
            }
            s.radius = Radius::all(PILL / 2.0);
            s.padding = turned(pad);
            s.background = (!crate::theme::is_glass()).then(k::bg);
            s.color = Some(k::text());
        })
    };
    if let Some(n) = rec["countdown"].as_u64() {
        let left = vec![
            k::glyph(ic::COUNTDOWN, k::ICON).with(|s| s.color = Some(k::accent_glyph())),
            if up {
                k::bold(n.to_string()).halign(Align::Center).with(|s| s.margin.top = 2.0)
            } else {
                k::bold(n.to_string()).valign(Align::Center).with(|s| {
                    s.min_width = Some(14.0);
                    s.margin.left = 8.0;
                })
            },
        ];
        return Some(
            shape(left, Edges::vh(0.0, 12.0))
                .hover(Style { background: Some(if crate::theme::is_glass() { k::common() } else { k::pane() }), ..Style::new() })
                .on_click(run(&["screenshot", "snip", "close"]))
                .tooltip(tr("Cancelar", "Cancel"))
                .key(bar::key("countdown")),
        );
    }
    if rec["active"] != true || (rec["project"] == true && super::on()) {
        // The one for the editor has its own controls (`rec`).
        return None;
    }
    let paused = rec["paused"] == true;
    let time = record::clock(rec["elapsed"].as_u64().unwrap_or(0));
    // Room for the widest digits: the pills beside it hold still.
    let room = if time.len() > 5 { 48.0 } else { 34.0 };
    let dot = ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(10.0);
        s.height = Some(10.0);
        s.radius = Radius::all(5.0);
        s.background = Some(if paused { k::text3() } else { red() });
    });
    let color = if paused { k::text2() } else { k::text() };
    let time = if up {
        // The hours on their own line.
        let at = time.len().saturating_sub(6);
        let lines = [&time[..at], time[at..].trim_start_matches(':')].into_iter().filter(|l| !l.is_empty());
        ui::column(lines.map(|l| k::label(l, k::SMALL, FontWeight::Bold).halign(Align::Center)).collect()).with(|s| {
            s.margin = Edges::vh(6.0, 0.0);
            s.color = Some(color);
        })
    } else {
        k::bold(time).valign(Align::Center).with(|s| {
            s.min_width = Some(room);
            s.margin = Edges::vh(0.0, 8.0);
            s.color = Some(color);
        })
    };
    let face = k::either(&bar::slot("rec-paused"), paused, (ic::RESUME, ic::PAUSE), 14.0);
    let tip = if paused { tr("Seguir", "Resume") } else { tr("Pausar", "Pause") };
    let pause = small(face, tip, "notch-rec-pause", run(&["screenshot", "record", "pause"]));
    let stop = small(k::glyph(ic::STOP, 14.0), tr("Detener", "Stop"), "notch-rec-stop", run(&["screenshot", "record", "stop"]))
        .on_release()
        .with(|s| s.color = Some(red()));
    Some(shape(vec![dot, time, pause, stop], Edges { left: 13.0, right: 4.0, ..Edges::ZERO }).key(bar::key("recording")))
}

/// Microphone, camera and screen in use, in one pill. A click stops the
/// sharing of the screen; on Hyprland, that says who it is (`by`), it goes to
/// its window, and the right one stops it.
pub(super) fn privacy(now: &Value, recording: &Value) -> Option<Element<Msg>> {
    let mut parts = Vec::new();
    let mut add = |code: &str, c: Color, tip: String| {
        parts.push(k::glyph(code, k::ICON).counts(code, true).tooltip(tip).with(|s| s.color = Some(c)));
    };
    // Our own recording has its pill.
    let ours = vbool(recording, "active") || vbool(recording, "saving");
    let apps = now["mic"].as_array().map(|apps| apps.iter().filter_map(|a| a.as_str()).filter(|a| !ours || *a != record::PROGRAM).collect::<Vec<_>>());
    // Who only shows its level is not using it (`mic`).
    let only_us = apps.as_ref().is_some_and(|a| !a.is_empty() && a.iter().all(|a| *a == LISTENER));
    let apps = apps.map(|a| a.into_iter().filter(|a| *a != LISTENER).collect::<Vec<_>>()).filter(|_| !only_us);
    let by = |what: &str, apps: &[&str]| if apps.is_empty() { what.to_owned() } else { format!("{what}: {}", apps.join(", ")) };
    if let Some(apps) = apps.filter(|a| !ours || !a.is_empty()) {
        add(g::MIC, k::yellow(), by(tr("Micrófono", "Microphone"), &apps));
    }
    let who = |what: &str| k::items(&now["by"][what]).iter().filter_map(|a| a.as_str()).collect::<Vec<_>>();
    if vbool(now, "camera") {
        let apps = who("camera");
        add(CAMERA, k::green(), if apps.is_empty() { tr("Cámara en uso", "Camera in use").into() } else { by(tr("Cámara", "Camera"), &apps) });
    }
    let shared = vbool(now, "screen");
    let recorded = vbool(now, "recorded") && !ours;
    let named = now["by"].is_object();
    let sharers = who("screen");
    if named && (shared || recorded) {
        let tip = if sharers.is_empty() { tr("Pantalla en uso", "Screen in use").into() } else { by(tr("Pantalla", "Screen"), &sharers) };
        add(if shared { SCREEN } else { g::RECORD }, red(), tip);
    } else if shared {
        add(SCREEN, red(), tr("Dejar de compartir la pantalla", "Stop sharing screen").into());
    } else if recorded {
        add(g::RECORD, red(), tr("Dejar de grabar la pantalla", "Stop recording screen").into());
    }
    if parts.is_empty() {
        return None;
    }
    let alone = parts.len() == 1;
    if alone {
        parts = parts.into_iter().map(|p| p.expand(true)).collect();
    }
    let stop = run(&["gnome", "privacidad.parar"]);
    let mut e = if named {
        bar::pill("privacy", parts, false, run(&["gnome", "privacidad.ver"])).on_right_click(stop)
    } else {
        bar::pill("privacy", parts, false, stop).on_release()
    }
    .with(|s| {
        if alone {
            (s.width, s.height) = (Some(PILL), Some(PILL));
            s.padding = Edges::ZERO;
        }
    });
    if named && ((!shared && !recorded) || sharers.is_empty()) {
        // A program that takes it without the portal has no name nor window.
        e.on_right_click = None;
        e.on_click = None;
        e.hover = None;
    } else if !shared && !recorded {
        e.on_click = None;
        e.hover = None;
    }
    Some(e)
}
const CAMERA: &str = "\u{e4da}";
const SCREEN: &str = "\u{e404}";

/// The layout, with more than one (a click: the next one), and the caps lock.
fn keyboard(st: &State) -> Option<Element<Msg>> {
    let kb = st.topic("keyboard");
    let layouts = k::items(&kb["layouts"]);
    let mut parts = Vec::new();
    let mut tip = String::new();
    if layouts.len() > 1 {
        parts.push(k::label(k::vstr(kb, "short"), k::SMALL, FontWeight::Bold).halign(Align::Center).valign(Align::Center));
        tip = layouts.iter().find(|l| l["active"] == true).map(|l| k::vstr(l, "name").to_owned()).unwrap_or_default();
    }
    if vbool(kb, "caps") {
        parts.push(k::glyph(CAPS, k::ICON).with(|s| s.color = Some(k::accent_glyph())));
        if tip.is_empty() {
            tip = tr("Bloq Mayús", "Caps Lock").into();
        }
    }
    let alone = parts.len() == 1;
    if alone {
        parts = parts.into_iter().map(|p| p.expand(true)).collect();
    } else if parts.is_empty() {
        return None;
    }
    let mut e = bar::pill("keyboard", parts, false, run(&["keyboard", "next"]))
        .spacing(2.0)
        .on_right_click(Msg::Toggle("keyboard"))
        .tooltip(tip);
    if alone {
        (e.style.height, e.style.padding) = (Some(PILL), Edges::ZERO);
    }
    if layouts.len() < 2 {
        e.on_click = None;
    }
    Some(e)
}
const CAPS: &str = "\u{e522}";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_pill_shows_what_is_in_use_and_only_the_screen_can_be_stopped() {
        let privacy = |st: &State| super::privacy(st.topic("privacy"), st.topic(record::TOPIC));
        let mut st = crate::views::ShellApp::new().st;
        assert!(privacy(&st).is_none());
        st.topics.insert("privacy", json!({"mic": null, "camera": false, "screen": false, "recorded": false}));
        assert!(privacy(&st).is_none());
        st.topics.insert("privacy", json!({"mic": ["Zoom"], "camera": true, "screen": false, "recorded": false}));
        assert!(privacy(&st).unwrap().on_click.is_none());
        st.topics.insert("privacy", json!({"mic": null, "camera": false, "screen": false, "recorded": true}));
        assert!(privacy(&st).unwrap().on_click.is_some());
        st.topics.insert("recording", json!({"active": true}));
        assert!(privacy(&st).is_none());
    }

    /// Hyprland says who: its window is a click away.
    #[test]
    fn the_pill_goes_to_who_shares_where_it_is_known() {
        let by = |screen: Value| json!({"screen": true, "by": {"camera": [], "screen": screen}});
        let pill = privacy(&by(json!(["Zoom"])), &Value::Null).unwrap();
        assert!(pill.on_click.is_some() && pill.on_right_click.is_some());
        let pill = privacy(&by(json!([])), &Value::Null).unwrap();
        assert!(pill.on_click.is_none() && pill.on_right_click.is_none());
        // The camera alone goes nowhere.
        let pill = privacy(&json!({"camera": true, "by": {"camera": ["Zoom"], "screen": []}}), &Value::Null).unwrap();
        assert!(pill.on_click.is_none() && pill.on_right_click.is_none());
    }

    #[test]
    fn shows_only_while_something_happens() {
        let mut app = crate::views::ShellApp::new();
        assert!(view(&app.st, &[]).is_empty());
        for v in [json!({"active": true, "elapsed": 5, "paused": true}), json!({"active": false, "countdown": 3})] {
            app.st.topics.insert(record::TOPIC, v);
            assert_eq!(view(&app.st, &[]).len(), 1);
        }
        app.st.topics.insert(record::TOPIC, json!({"active": false}));
        assert!(view(&app.st, &[]).is_empty());
    }

    /// A recording that ends, or a screen that is no longer shared in the
    /// middle of a call, does not come back.
    #[test]
    fn what_cannot_go_on_again_can_be_slid_off() {
        let pill = recording(&json!({"active": true, "elapsed": 5})).unwrap();
        assert_eq!(ui::acts_on(&pill, "notch-rec-stop", 1), ui::Acts::Release);
        assert_eq!(ui::acts_on(&pill, "notch-rec-pause", 1), ui::Acts::Press);
        for what in ["screen", "recorded"] {
            let pill = privacy(&json!({what: true}), &Value::Null).unwrap();
            assert_eq!(ui::acts_on(&pill, &bar::key("privacy"), 1), ui::Acts::Release, "{what}");
        }
    }
}
