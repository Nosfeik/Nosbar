//! The VPN in the bar: the address of its tunnel and the pinned target, each
//! copied with a click. It comes with the tunnel and goes with it
//! (`notch.vpn`). The other button opens where the target is typed
//! (`pop_vpn`).

use serde_json::Value;
use std::net::Ipv4Addr;

use super::super::{Msg, State};
use super::bar::{self, PILL};
use super::kit::{self as k, ic, vstr};
use super::{pop, Act as Notch, Pop};
use crate::services::tunnel;
use crate::settings::{self as cfg, tr};
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, Radius, Style};

pub const NAME: &str = "vpn";
/// What a crowded bar leaves out of it: the button that pins a target while
/// there is none, the target and, in the end, all of it (`NAME`).
pub const PIN: &str = "pin";
pub const TARGET: &str = "target";
/// What the longer side of the bar keeps of it: the address and the target,
/// but not their icons.
pub const WORDS: &str = "address";

pub const SHIELD: &str = ic::VPN;
pub const SLASHED: &str = ic::VPN_OFF;
pub const CROSSHAIR: &str = "\u{e1d6}";

/// What the pill has past the target, or past its button.
const PIN_END: f32 = 4.0;
/// A long host name ends in "…".
const LONGEST: f32 = 150.0;
/// The widest line across the side bar, its size and the least it shrinks to.
const ACROSS: f32 = PILL - 5.0;
const LINE: (f32, f32) = (12.0, 9.0);

pub fn links(st: &State) -> &[Value] {
    k::items(&st.topic(tunnel::TOPIC)["links"])
}
/// Empty without one.
pub fn target(st: &State) -> &str {
    vstr(st.topic(tunnel::TOPIC), "target")
}

fn shown(st: &State) -> bool {
    match cfg::with(|s| s.s("notch.vpn")).as_str() {
        "off" => false,
        "always" => true,
        // Its popup hangs from it.
        _ => !links(st).is_empty() || pop(st) == Some(Pop::Vpn),
    }
}

pub(super) fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| w.to_string()).collect())
}

/// An address or a name in the two lines it takes across the side bar: what
/// tells it from the others on its own.
fn lines(text: &str) -> (String, String) {
    if let Ok(ip) = text.parse::<Ipv4Addr>() {
        let [a, b, c, d] = ip.octets();
        return (format!("{a}.{b}"), format!("{c}.{d}"));
    }
    match text.split_once('.') {
        Some((name, domain)) => (name.to_owned(), domain.to_owned()),
        None => (text.to_owned(), String::new()),
    }
}

/// The ink of what tells it less. So small and by the light of the rim, on glass it is the same.
fn less() -> Color {
    if crate::theme::is_glass() { k::text() } else { k::text2() }
}

/// `text` along the bar: `main` is the ink of what matters, `less` of the rest.
fn words(text: &str, main: Color, less: Color, lit: f32) -> Element<Msg> {
    let mut all = bits(text, main, less, lit, false);
    if all.len() == 1 && !bar::upright() { all.remove(0) } else { ui::column(all) }
}
/// Its lines in the side bar, and in the top one what shows on its own with
/// `apart`: its letters, unless it is cut.
fn bits(text: &str, main: Color, less: Color, lit: f32, apart: bool) -> Vec<Element<Msg>> {
    if !bar::upright() {
        let one = |t: String| {
            k::bold(t).valign(Align::Center).with(|s| {
                s.max_width = Some(LONGEST);
                k::inked(s, main, lit);
            })
        };
        let whole = apart && ui::width_of(&one(text.to_owned()), 8192.0, 100.0) < LONGEST;
        return if whole { bar::letters(text, one) } else { vec![one(text.to_owned())] };
    }
    let line = |t: String, ink: Color| {
        let e = k::label(t, LINE.0, FontWeight::Bold).halign(Align::Center);
        let wide = ui::size_of(&e, 8192.0, 100.0).0;
        e.with(|s| {
            if wide > ACROSS {
                s.font_size = Some((LINE.0 * ACROSS / wide).max(LINE.1));
            }
            s.max_width = Some(ACROSS);
            k::inked(s, ink, lit);
        })
    };
    let (first, second) = lines(text);
    // The octets that change are the last ones; of a name, the first label.
    let ip = text.parse::<Ipv4Addr>().is_ok();
    let (a, b) = if ip { (less, main) } else { (main, less) };
    let mut out = vec![line(first, a)];
    if !second.is_empty() {
        out.push(line(second, b));
    }
    out
}

/// The piece, while there is a tunnel (or always). `out`: what the bar has no
/// room for.
pub fn view(st: &State, out: &[&str]) -> Option<Element<Msg>> {
    if out.contains(&NAME) || !shown(st) {
        return None;
    }
    let on = pop(st) == Some(Pop::Vpn) && bar::here(&st.notch.pop_out);
    let lit = bar::lit(NAME, on);
    let menu = Msg::Notch(Notch::Pop(Pop::Vpn));
    let link = links(st).first();
    let target = target(st);
    let up = bar::upright();

    let (icon, ink) = if link.is_some() { (SHIELD, bar::tint(NAME, on)) } else { (SLASHED, k::text2()) };
    let mut parts = vec![k::glyph(icon, k::ICON).with(|s| k::inked(s, ink, lit))];
    let aims = !out.contains(if target.is_empty() { &PIN } else { &TARGET });
    // Without anything to say, the slashed shield says it all.
    let said = bar::there(WORDS, out);
    let short = said <= 0.0;
    let moves = !short && said < 1.0;
    let alone = (link.is_none() || short) && (target.is_empty() || !aims);
    let gap = if up { 4.0 } else { 8.0 };
    let sep = || {
        bar::sep().with(|s| {
            s.background = Some(k::on_accent().alpha(0.3).mix(k::line(), lit));
            // The target has its own air around it, and a line of text some.
            match (up, link.is_some()) {
                (true, true) => s.margin.top = 3.0,
                (true, false) => s.margin.top = 6.0,
                (false, _) => s.margin.left = 5.0,
            }
        })
    };
    if !moves {
        parts.extend(link.filter(|_| !short).map(|l| words(vstr(l, "address"), k::text(), less(), lit)));
    }
    let along = |s: &mut Style, v: f32| *(if up { &mut s.margin.top } else { &mut s.margin.left }) += v;
    // Without a target its button goes too.
    let pins = aims && target.is_empty();
    if alone {
        parts = parts.into_iter().map(|p| p.expand(true)).collect();
    } else if moves {
        // From one icon beside the other, or from one alone, to all of it.
        let mut what = link.map_or_else(Vec::new, |l| bits(vstr(l, "address"), k::text(), less(), lit, true));
        what.extend(aims.then(|| sep().with(|s| along(s, if link.is_some() { gap } else { 0.0 }))));
        what.extend(pins.then(|| aim(target, said, lit, menu.clone()).with(|s| along(s, gap))));
        parts.push(bar::partly(what, true, gap, said, if pins { PIN_END } else { gap }));
        if aims && !pins {
            parts.push(aim(target, said, lit, menu.clone()).with(|s| along(s, 2.0 + (gap - 2.0) * said)));
        }
    } else if aims && short {
        parts.push(aim(target, 0.0, lit, menu.clone()));
    } else if aims {
        parts.extend([sep(), aim(target, 1.0, lit, menu.clone())]);
    }
    let click = if link.is_some() { run(&["vpn", "copy"]) } else { menu.clone() };
    let tip = link.map_or(tr("Sin VPN", "No VPN"), |l| vstr(l, if short { "address" } else { "name" }));
    Some(bar::pill(NAME, parts, on, click).on_right_click(menu).tooltip(tip).spacing(if moves { 0.0 } else if short { 2.0 } else { gap }).with(|s| {
        if alone {
            (s.width, s.height) = (Some(PILL), Some(PILL));
            s.padding = Edges::ZERO;
        } else if moves && (!aims || pins) {
            bar::ends(s, bar::grown(if up { 10.0 } else { 14.0 }, said));
            if pins {
                *(if up { &mut s.padding.bottom } else { &mut s.padding.right }) = bar::grown(if up { 2.0 } else { PIN_END }, said);
            }
        } else if aims {
            // The target goes to the end, with its corner inside the pill's.
            *(if up { &mut s.padding.bottom } else { &mut s.padding.right }) = if up { 2.0 } else { PIN_END };
        }
    }))
}

/// The target, which copies it; its icon alone pins one, or is it with nothing
/// `said`.
fn aim(target: &str, said: f32, lit: f32, menu: Msg) -> Element<Msg> {
    let up = bar::upright();
    let pinned = !target.is_empty();
    let mut face = vec![k::glyph(CROSSHAIR, 16.0).with(|s| k::inked(s, if pinned { k::accent_glyph() } else { k::text2() }, lit))];
    let (short, moves) = (said <= 0.0, said > 0.0 && said < 1.0);
    let says = pinned && !short;
    let lead = if up { 2.0 } else { 6.0 };
    if says && moves {
        face.push(bar::partly(bits(target, k::text(), less(), lit, true), true, lead, said, 6.0));
    } else if says {
        face.push(words(target, k::text(), less(), lit));
    } else {
        face = face.into_iter().map(|e| e.expand(true)).collect();
    }
    // At the end, the same air as the pill has before its shield.
    let (pad, end) = match (says, up) {
        (false, _) => (0.0, 0.0),
        (true, true) => (6.0, 6.0 + 2.0 * said),
        (true, false) => (6.0, 6.0 + 6.0 * said),
    };
    let over = k::on_accent().alpha(0.18).mix(k::common_hover(), lit);
    let e = bar::line(face)
        .spacing(if moves { 0.0 } else { lead })
        .halign(Align::Center)
        .valign(Align::Center)
        .with(|s| {
            const SIDE: f32 = PILL - 8.0;
            if up {
                s.width = Some(PILL - 4.0);
                s.min_height = Some(SIDE);
                s.padding = Edges { top: pad, bottom: end, ..Edges::ZERO };
            } else {
                s.height = Some(SIDE);
                s.min_width = Some(SIDE);
                s.padding = Edges { left: pad, right: end, ..Edges::ZERO };
            }
            if says && moves {
                (s.min_width, s.min_height) = (None, None);
            }
            s.radius = Radius::all(SIDE / 2.0);
        })
        .hover(Style { background: Some(over), ..Style::new() })
        .key("notch-vpn-target");
    if pinned {
        let e = e.on_click(run(&["target", "copy"]));
        // What does not fit is on the tooltip.
        if up || short || target.len() > 18 { e.tooltip(target.to_owned()) } else { e }
    } else {
        e.on_click(menu).tooltip(tr("Fijar target", "Set a target"))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::ShellApp;
    use super::super::{POP, ZONE};
    use super::*;
    use crate::settings::{Settings, Val};
    use crate::ui::{tween, Screen};
    use serde_json::json;

    fn set(vpn: &str) {
        let mut s = Settings::builtin();
        s.set("notch.vpn", Val::Str(vpn.into())).unwrap();
        cfg::install(s);
    }
    fn app(links: &[(&str, &str)], target: Option<&str>) -> ShellApp {
        let mut app = ShellApp::new();
        let links: Vec<Value> = links.iter().map(|(n, a)| json!({"name": n, "address": a})).collect();
        app.st.topics.insert(tunnel::TOPIC, json!({"links": links, "target": target}));
        app
    }
    const TUN: &[(&str, &str)] = &[("tun0", "10.10.14.7")];

    fn says(app: &ShellApp, out: &[&str]) -> Vec<String> {
        let Some(e) = view(&app.st, out) else { return Vec::new() };
        ui::texts(&e, 600.0, 400.0).into_iter().map(|(t, _)| t).filter(|t| t.is_ascii()).collect()
    }
    fn clicks(e: &Element<Msg>, all: &mut Vec<Vec<String>>) {
        if let Some(Msg::Run(words)) = &e.on_click {
            all.push(words.clone());
        }
        if let ui::Kind::Box { children, .. } = &e.kind {
            children.iter().for_each(|c| clicks(c, all));
        }
    }
    fn commands(app: &ShellApp) -> Vec<String> {
        let mut all = Vec::new();
        clicks(&view(&app.st, &[]).unwrap(), &mut all);
        all.into_iter().map(|w| w.join(" ")).collect()
    }

    #[test]
    fn it_comes_with_the_tunnel_unless_told_otherwise() {
        for (setting, without, with) in [("auto", false, true), ("always", true, true), ("off", false, false)] {
            set(setting);
            assert_eq!(view(&ShellApp::new().st, &[]).is_some(), without, "{setting}: nothing known yet");
            assert_eq!(view(&app(&[], Some("box.htb")).st, &[]).is_some(), without, "{setting}: a target alone");
            assert_eq!(view(&app(TUN, None).st, &[]).is_some(), with, "{setting}: a tunnel");
        }
        // Its popup has somewhere to hang from.
        set("auto");
        let mut a = app(&[], None);
        a.st.open.insert(POP);
        a.st.notch.pop = Some(Pop::Vpn);
        assert!(view(&a.st, &[]).is_some());
        cfg::install(Settings::builtin());
    }

    #[test]
    fn it_says_the_address_and_the_target_and_a_click_copies_each() {
        set("always");
        assert_eq!(says(&app(TUN, Some("10.10.11.5")), &[]), ["10.10.14.7", "10.10.11.5"]);
        assert_eq!(commands(&app(TUN, Some("10.10.11.5"))), ["vpn copy", "target copy"]);
        // Without a target its icon pins one, and without a tunnel there is no address to copy.
        assert_eq!(commands(&app(TUN, None)), ["vpn copy"]);
        assert_eq!(commands(&app(&[], Some("box.htb"))), ["target copy"]);
        assert!(commands(&app(&[], None)).is_empty() && says(&app(&[], None), &[]).is_empty());
        // The first one, and in a crowded bar only the address, or nothing.
        assert_eq!(says(&app(&[("tun0", "10.10.14.7"), ("wg0", "10.8.0.2")], Some("box.htb")), &[TARGET]), ["10.10.14.7"]);
        assert!(view(&app(TUN, Some("box.htb")).st, &[TARGET, NAME]).is_none());
        // The button alone goes before a target does.
        let long = |target, out: &[&str]| ui::width_of(&view(&app(TUN, target).st, out).unwrap(), 8192.0, ZONE);
        assert!(long(None, &[PIN]) < long(None, &[]) && long(None, &[TARGET]) == long(None, &[]));
        assert_eq!(long(Some("box.htb"), &[PIN]), long(Some("box.htb"), &[]));
        cfg::install(Settings::builtin());
    }

    #[test]
    fn across_the_side_bar_it_goes_in_two_lines() {
        assert_eq!(lines("10.10.14.7"), ("10.10".into(), "14.7".into()));
        assert_eq!(lines("dc01.corp.example.com"), ("dc01".into(), "corp.example.com".into()));
        assert_eq!(lines("dead:beef::1"), ("dead:beef::1".into(), String::new()));
        set("always");
        for target in ["192.168.255.255", "internal-dashboard.corp.example.com", "dead:beef:dead:beef::1"] {
            let a = app(&[("tun0", "192.168.200.244")], Some(target));
            tween::forget("bar_left");
            bar::standing("bar_left", || {
                let e = view(&a.st, &[]).unwrap();
                let (w, h) = ui::size_of(&e, ZONE, 8192.0);
                assert_eq!(w, PILL, "{target}");
                assert!(h < 170.0, "{target}: {h}");
                for (text, (x, _, wide, _)) in ui::texts(&e, PILL, h) {
                    assert!(x >= 0.0 && x + wide <= PILL + 0.5, "{target}: {text} {x}+{wide}");
                }
            });
        }
        cfg::install(Settings::builtin());
    }

    /// A long name takes its place and no more, and the pieces that matter stay.
    #[test]
    fn the_top_bar_has_room_for_it() {
        set("auto");
        for width in [1280, 1366, 1600, 1920, 2560] {
            let mut a = app(TUN, Some("internal-dashboard.corp.example.com"));
            a.st.topics.insert("sys", json!({"battery": {"percent": 100, "status": "Charging"}}));
            tween::forget(super::super::BAR);
            let screen = Screen { width, height: 1080 };
            let el = bar::view(&a.st, screen);
            let at = |name: &str| ui::locate(&el, width as f32, ZONE, &bar::key(name));
            let (nx, _, nw, _) = ui::locate(&el, width as f32, ZONE, bar::CLOSED_KEY).unwrap();
            let (x, _, w, _) = at(NAME).unwrap();
            assert!(x >= nx + nw && w <= 400.0, "{width}: {x} {w}, the notch ends at {}", nx + nw);
            assert!(at("clock").is_some() && at("power").is_some(), "{width}");
        }
        cfg::install(Settings::builtin());
    }
}
