//! Monitors on GNOME through Mutter's `org.gnome.Mutter.DisplayConfig`, the
//! interface GNOME Settings and `gdctl` use: one call has the whole state
//! (`GetCurrentState`), one takes a whole layout (`ApplyMonitorsConfig`, all
//! or nothing) and `MonitorsChanged` says when to look again.
//!
//! A layout goes in as temporary and only once kept as persistent, which is
//! what Mutter writes to monitors.xml. GNOME asks about persistent ones with
//! a dialog of its own; the user has answered in the bar by then, so the
//! extension answers it (`monitores.aceptar`).

use super::{is_internal, normalize, rects, tr, Mode, OutCfg, Output, Rect};
use std::collections::HashMap;
use std::sync::OnceLock;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, MessageType};

const NAME: &str = "org.gnome.Mutter.DisplayConfig";
const PATH: &str = "/org/gnome/Mutter/DisplayConfig";

/// `ApplyMonitorsConfig` methods.
pub(super) const TEMPORARY: u32 = 1;
pub(super) const PERSISTENT: u32 = 2;

type Props = HashMap<String, OwnedValue>;
/// connector, vendor, product, serial
type Spec = (String, String, String, String);
/// id, width, height, refresh, preferred scale, supported scales
type RawMode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type Monitor = (Spec, Vec<RawMode>, Props);
/// x, y, scale, transform, primary, monitors
type Logical = (i32, i32, f64, u32, bool, Vec<Spec>, Props);
/// serial, monitors, logical monitors
type State = (u32, Vec<Monitor>, Vec<Logical>, Props);

type NewMonitor<'a> = (&'a str, &'a str, HashMap<&'static str, Value<'a>>);
type NewLogical<'a> = (i32, i32, f64, u32, bool, Vec<NewMonitor<'a>>);

/// Something asked for from the monitors as they are (`plan`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Ask {
    On(String),
    Off(String),
    Mirror(bool),
}

fn bus() -> Result<Connection, String> {
    static BUS: OnceLock<Connection> = OnceLock::new();
    if let Some(c) = BUS.get() {
        return Ok(c.clone());
    }
    let c = Connection::session().map_err(|e| format!("outputs: {e}"))?;
    Ok(BUS.get_or_init(|| c).clone())
}

fn state() -> Result<State, String> {
    let m = bus()?.call_method(Some(NAME), PATH, Some(NAME), "GetCurrentState", &()).map_err(|e| format!("outputs: {e}"))?;
    m.body().deserialize().map_err(|e| format!("outputs: {e}"))
}

/// This run of GNOME Shell: its name on the bus is never used again.
pub(super) fn session() -> String {
    bus()
        .ok()
        .and_then(|c| c.call_method(Some("org.freedesktop.DBus"), "/", Some("org.freedesktop.DBus"), "GetNameOwner", &NAME).ok())
        .and_then(|m| m.body().deserialize::<String>().ok())
        .unwrap_or_default()
}

/// Look again whenever the monitors change, whoever did it.
pub(super) fn watch() {
    let _ = std::thread::Builder::new().name("mutter".into()).spawn(|| {
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(NAME)
            .and_then(|b| b.member("MonitorsChanged"))
            .map(|b| b.build());
        let (Ok(rule), Ok(conn)) = (rule, bus()) else { return };
        let Ok(signals) = MessageIterator::for_match_rule(rule, &conn, None) else { return };
        for _ in signals.flatten() {
            super::refresh();
        }
    });
}

fn flag(p: &Props, key: &str) -> bool {
    p.get(key).is_some_and(|v| matches!(**v, Value::Bool(true)))
}

/// The panel follows the content's refresh (VRR): the same size and rate
/// comes twice, with and without.
fn variable(m: &RawMode) -> bool {
    m.6.get("refresh-rate-mode").is_some_and(|v| matches!(&**v, Value::Str(s) if s.as_str() == "variable"))
}

fn same(a: &RawMode, b: &RawMode) -> bool {
    (a.1, a.2) == (b.1, b.2) && (a.3 - b.3).abs() < 0.05
}

pub(super) fn read() -> Result<Vec<Output>, String> {
    Ok(outputs(&state()?))
}

fn outputs((_, monitors, logical, _): &State) -> Vec<Output> {
    monitors
        .iter()
        .map(|((connector, ..), raw, _)| {
            let now = raw.iter().find(|m| flag(&m.6, "is-current"));
            let vrr = now.is_some_and(variable);
            // One of each size and rate: the kind in use if there are two.
            let listed: Vec<(u32, &RawMode)> = (0u32..)
                .zip(raw)
                .filter(|(_, m)| variable(m) == vrr || !raw.iter().any(|o| variable(o) == vrr && same(o, m)))
                .collect();
            let id = |f: &dyn Fn(&RawMode) -> bool| listed.iter().find(|(_, m)| f(m)).map(|(i, _)| *i);
            let mut o = Output {
                name: connector.clone(),
                transform: 1.0,
                modes: listed
                    .iter()
                    .map(|(i, m)| Mode { id: *i, name: format!("{}x{}", m.1, m.2), w: m.1 as u16, h: m.2 as u16, rate: m.3 })
                    .collect(),
                scales: listed.iter().map(|(_, m)| (m.4, m.5.clone())).collect(),
                preferred: raw.iter().find(|m| flag(&m.6, "is-preferred")).and_then(|p| id(&|m| same(m, p))),
                ..Output::default()
            };
            let place = logical.iter().find(|l| l.5.iter().any(|s| s.0 == *connector));
            if let (Some(l), Some(m)) = (place, now) {
                let (w, h) = if l.3 % 2 == 1 { (m.2, m.1) } else { (m.1, m.2) };
                o.enabled = true;
                o.mode = id(&|m| flag(&m.6, "is-current"));
                (o.x, o.y, o.primary) = (l.0, l.1, l.4);
                (o.rotation, o.turned) = (l.3, l.3 % 2 == 1);
                o.transform = 1.0 / l.2;
                o.w = (f64::from(w) / l.2).round() as u32;
                o.h = (f64::from(h) / l.2).round() as u32;
            }
            o
        })
        .collect()
}

pub(super) fn nearest(scales: &[f64], s: f64) -> Option<f64> {
    scales.iter().copied().min_by(|a, b| (a - s).abs().total_cmp(&(b - s).abs()))
}

/// The scales Mutter takes for a size of this output.
pub(super) fn scales(o: &Output, w: u16, h: u16) -> &[f64] {
    let i = o.modes.iter().position(|m| (m.w, m.h) == (w, h));
    i.and_then(|i| o.scales.get(i)).map_or(&[], |s| s.1.as_slice())
}

pub(super) fn same_place(a: &OutCfg, b: &OutCfg) -> bool {
    (a.x, a.y) == (b.x, b.y)
}

/// The outputs showing the same as `o`.
pub(super) fn partners<'a>(outs: &'a [Output], o: &Output) -> Vec<&'a Output> {
    if !o.enabled {
        return Vec::new();
    }
    outs.iter().filter(|p| p.enabled && p.name != o.name && (p.x, p.y, p.w, p.h) == (o.x, o.y, o.w, o.h) && !p.scales.is_empty()).collect()
}

/// Every scale as Mutter has it (the state's strings round it: 1.74 for
/// 1.7391), the primary there must be, and no seams: it takes monitors that
/// touch and nothing else.
pub(super) fn exact(cfgs: &mut [OutCfg], outs: &[Output]) {
    for c in cfgs.iter_mut() {
        if let Some(o) = outs.iter().find(|o| o.name == c.name) {
            c.scale = nearest(scales(o, c.w, c.h), c.scale).unwrap_or(c.scale);
        }
    }
    super::ensure_primary(cfgs);
    super::tidy(cfgs, 1.0);
    // The ones that show the same are the same monitor.
    if let Some(at) = cfgs.iter().find(|c| c.primary).map(|c| (c.x, c.y)) {
        cfgs.iter_mut().filter(|c| (c.x, c.y) == at).for_each(|c| c.primary = true);
    }
}

/// The logical monitors for `cfgs`: the ones in the same place are one.
fn logical<'a>(monitors: &'a [Monitor], cfgs: &[OutCfg]) -> Result<Vec<NewLogical<'a>>, String> {
    let mut out: Vec<NewLogical> = Vec::new();
    for c in cfgs {
        let ((connector, ..), modes, props) =
            monitors.iter().find(|m| m.0 .0 == c.name).ok_or_else(|| format!("outputs: no output {}", c.name))?;
        let vrr = modes.iter().any(|m| flag(&m.6, "is-current") && variable(m));
        let mode = modes
            .iter()
            .filter(|m| (m.1, m.2) == (i32::from(c.w), i32::from(c.h)))
            .min_by(|a, b| {
                let far = |m: &RawMode| ((m.3 - c.rate).abs() * 100.0).round();
                far(a).total_cmp(&far(b)).then((variable(a) != vrr).cmp(&(variable(b) != vrr)))
            })
            .ok_or_else(|| format!("outputs: {} has no {}x{}", c.name, c.w, c.h))?;
        // What the monitor has and this doesn't change (HDR among it).
        let mut keep = HashMap::new();
        for (from, to) in [("is-underscanning", "underscanning"), ("color-mode", "color-mode"), ("rgb-range", "rgb-range")] {
            match props.get(from).map(|v| &**v) {
                Some(Value::Bool(b)) => keep.insert(to, Value::Bool(*b)),
                Some(Value::U32(n)) => keep.insert(to, Value::U32(*n)),
                _ => None,
            };
        }
        let monitor = (connector.as_str(), mode.0.as_str(), keep);
        match out.iter_mut().find(|l| (l.0, l.1) == (c.x, c.y)) {
            Some(l) => {
                l.4 |= c.primary;
                l.5.push(monitor);
            }
            None => {
                let scale = nearest(&mode.5, c.scale).unwrap_or(c.scale);
                out.push((c.x, c.y, scale, c.rotation, c.primary, vec![monitor]));
            }
        }
    }
    Ok(out)
}

pub(super) fn apply(cfgs: &[OutCfg], method: u32) -> Result<(), String> {
    // Only the GNOME that started this bar (never a test's).
    if !crate::services::gnome::connected() {
        return Err("outputs: not started by GNOME Shell".into());
    }
    if method == PERSISTENT {
        crate::services::gnome::call("monitores.aceptar", serde_json::Value::Null)?;
    }
    let mut last = String::new();
    // The state may change between reading it and this ("stale").
    for _ in 0..3 {
        let (serial, monitors, _, props) = state()?;
        let mut options: HashMap<&str, Value> = HashMap::new();
        if flag(&props, "supports-changing-layout-mode") {
            options.insert("layout-mode", Value::U32(1));
        }
        let body = (serial, method, logical(&monitors, cfgs)?, options);
        match bus()?.call_method(Some(NAME), PATH, Some(NAME), "ApplyMonitorsConfig", &body) {
            Ok(_) => return Ok(()),
            Err(zbus::Error::MethodError(name, detail, _)) => {
                last = detail.unwrap_or_else(|| name.to_string());
                if !name.contains("AccessDenied") {
                    break;
                }
            }
            Err(e) => return Err(format!("outputs: {e}")),
        }
    }
    Err(format!("outputs: {last}"))
}

/// The layout after `ask`, from the monitors as they are.
pub(super) fn plan(outs: &[Output], mut cfgs: Vec<OutCfg>, ask: &Ask) -> Result<Vec<OutCfg>, String> {
    match ask {
        Ask::Off(name) => {
            if cfgs.len() < 2 || !cfgs.iter().any(|c| c.name == *name) {
                return Err(tr("No se puede apagar el monitor", "This display can't be turned off").into());
            }
            cfgs.retain(|c| c.name != *name);
            close_up(&mut cfgs);
        }
        Ask::On(name) => {
            let o = outs.iter().find(|o| o.name == *name && !o.enabled).ok_or_else(|| format!("outputs: {name} is on"))?;
            let new = beside(&cfgs, o).ok_or_else(|| format!("outputs: {name} has no modes"))?;
            cfgs.push(new);
        }
        Ask::Mirror(true) => {
            let first = cfgs.iter().find(|c| c.primary).or(cfgs.first()).cloned().ok_or("outputs: no outputs")?;
            let (w, h) = common_size(outs, (first.w, first.h)).ok_or(tr("No comparten ninguna resolución", "The displays have no resolution in common"))?;
            let main = outs.iter().find(|o| o.name == first.name).ok_or("outputs: no outputs")?;
            let scale = nearest(scales(main, w, h), first.scale).unwrap_or(1.0);
            cfgs = outs
                .iter()
                .map(|o| {
                    let had = cfgs.iter().find(|c| c.name == o.name).map_or(f64::MAX, |c| c.rate);
                    OutCfg {
                        name: o.name.clone(),
                        w,
                        h,
                        rate: rate(o, w, h, had),
                        scale,
                        x: 0,
                        y: 0,
                        primary: o.name == first.name,
                        turned: false,
                        rotation: 0,
                        mode: None,
                    }
                })
                .collect();
        }
        // Nothing mirrored: nothing to take apart.
        Ask::Mirror(false) if !cfgs.iter().enumerate().any(|(i, a)| cfgs[..i].iter().any(|b| (a.x, a.y) == (b.x, b.y))) => {}
        Ask::Mirror(false) => {
            let was = cfgs.iter().find(|c| c.primary).map(|c| c.name.clone());
            let mut on: Vec<&Output> = outs.iter().filter(|o| cfgs.iter().any(|c| c.name == o.name)).collect();
            on.sort_by_key(|o| !is_internal(&o.name));
            cfgs.clear();
            for o in on {
                cfgs.extend(beside(&cfgs, o));
            }
            for c in &mut cfgs {
                c.primary = Some(&c.name) == was.as_ref();
            }
        }
    }
    Ok(cfgs)
}

/// The refresh of `w`×`h` nearest to `want`.
fn rate(o: &Output, w: u16, h: u16, want: f64) -> f64 {
    let rates = o.modes.iter().filter(|m| (m.w, m.h) == (w, h)).map(|m| m.rate);
    rates.min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs())).unwrap_or(60.0)
}

/// `o` at its best mode, on the right of everything else.
fn beside(cfgs: &[OutCfg], o: &Output) -> Option<OutCfg> {
    let m = o.best_mode()?;
    let i = o.modes.iter().position(|a| a.id == m.id)?;
    let (x, y) = rects(cfgs, 1.0).iter().max_by_key(|r| r.x + r.w).map_or((0, 0), |r| (r.x + r.w, r.y));
    Some(OutCfg {
        name: o.name.clone(),
        w: m.w,
        h: m.h,
        rate: m.rate,
        scale: o.scales.get(i).map_or(1.0, |s| s.0),
        x,
        y,
        primary: false,
        turned: false,
        rotation: 0,
        mode: None,
    })
}

/// The size every monitor has: the one in use, else the largest.
fn common_size(outs: &[Output], now: (u16, u16)) -> Option<(u16, u16)> {
    let has = |o: &Output, s: (u16, u16)| o.modes.iter().any(|m| (m.w, m.h) == s);
    let all = |s: &(u16, u16)| outs.iter().all(|o| has(o, *s));
    let sizes = || outs.first().into_iter().flat_map(|o| o.modes.iter().map(|m| (m.w, m.h))).filter(all);
    sizes().find(|s| *s == now).or_else(|| sizes().max_by_key(|s| u32::from(s.0) * u32::from(s.1)))
}

/// Bring the monitors that touch nothing any more next to the others.
fn close_up(cfgs: &mut [OutCfg]) {
    let touch = |a: &Rect, b: &Rect| {
        let (across, down) = (a.x < b.x + b.w && b.x < a.x + a.w, a.y < b.y + b.h && b.y < a.y + a.h);
        across && (a.y + a.h == b.y || b.y + b.h == a.y) || down && (a.x + a.w == b.x || b.x + b.w == a.x) || across && down
    };
    let mut r = rects(cfgs, 1.0);
    let mut placed: Vec<usize> = (0..r.len()).take(1).collect();
    while placed.len() < r.len() {
        let left: Vec<usize> = (0..r.len()).filter(|i| !placed.contains(i)).collect();
        match left.iter().find(|i| placed.iter().any(|p| touch(&r[*p], &r[**i]))) {
            Some(i) => placed.push(*i),
            None => {
                let mut near: Vec<Rect> = placed.iter().map(|i| r[*i]).collect();
                near.push(r[left[0]]);
                // Its place among the ones already there, which don't move.
                let origin = near[0];
                let last = near.len() - 1;
                super::snap(&mut near, last);
                let (dx, dy) = (origin.x - near[0].x, origin.y - near[0].y);
                r[left[0]] = Rect { x: near[last].x + dx, y: near[last].y + dy, ..near[last] };
                placed.push(left[0]);
            }
        }
    }
    normalize(&mut r);
    for (c, r) in cfgs.iter_mut().zip(&r) {
        (c.x, c.y) = (r.x, r.y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(p: &[(&str, Value<'static>)]) -> Props {
        p.iter().map(|(k, v)| ((*k).to_owned(), v.try_to_owned().unwrap())).collect()
    }

    fn mode(w: i32, h: i32, rate: f64, vrr: bool, flags: &[&'static str], scales: &[f64]) -> RawMode {
        let mut p: Vec<(&str, Value)> = flags.iter().map(|f| (*f, Value::Bool(true))).collect();
        if vrr {
            p.push(("refresh-rate-mode", Value::from("variable")));
        }
        let id = format!("{w}x{h}@{rate:.3}{}", if vrr { "+vrr" } else { "" });
        (id, w, h, rate, scales[0], scales.to_vec(), props(&p))
    }

    /// A laptop's panel (240 Hz, with and without VRR) and a 1080p monitor.
    fn laptop(vrr: bool, second: bool) -> State {
        let spec = |c: &str| (c.to_owned(), "V".to_owned(), "P".to_owned(), "S".to_owned());
        let s = &[1.25, 1.0, 1.3333333730697632, 1.6666666269302368, 2.0];
        let now = |v: bool| if v == vrr { vec!["is-current"] } else { vec![] };
        let mut first = now(false);
        first.push("is-preferred");
        let panel = vec![
            mode(2560, 1600, 240.0, false, &first, s),
            mode(2560, 1600, 240.0, true, &now(true), s),
            mode(2560, 1600, 60.0, false, &[], s),
            mode(1920, 1080, 60.0, false, &[], &[1.0, 1.25]),
        ];
        let hd = vec![
            mode(1920, 1080, 144.0, false, &["is-preferred"], &[1.0, 1.25, 1.5, 1.7391303777694702]),
            mode(1920, 1080, 60.0, false, &["is-current"], &[1.0, 1.25, 1.5, 1.7391303777694702]),
            mode(1280, 720, 60.0, false, &[], &[1.0]),
        ];
        let mut logical = vec![(0, 0, 1.25, 0, true, vec![spec("eDP-2")], props(&[]))];
        if second {
            logical.push((2048, 0, 1.0, 1, false, vec![spec("DP-1")], props(&[])));
        }
        let hdr = props(&[("color-mode", Value::U32(1)), ("is-underscanning", Value::Bool(false))]);
        (7, vec![(spec("eDP-2"), panel, hdr), (spec("DP-1"), hd, props(&[]))], logical, props(&[]))
    }

    fn cfgs(outs: &[Output]) -> Vec<OutCfg> {
        outs.iter().filter(|o| o.enabled).filter_map(|o| o.config(1.0)).collect()
    }

    #[test]
    fn the_state_reads_as_logical_monitors() {
        let outs = outputs(&laptop(false, true));
        let (a, b) = (&outs[0], &outs[1]);
        assert_eq!((a.name.as_str(), a.primary, a.w, a.h), ("eDP-2", true, 2048, 1280));
        assert_eq!(a.current().map(|m| (m.w, m.h, m.rate)), Some((2560, 1600, 240.0)));
        // The VRR twin of 240 Hz is not a second choice.
        assert_eq!(a.modes.len(), 3);
        // On its side: the sides are swapped, its modes are not.
        assert!(b.turned && b.rotation == 1);
        assert_eq!((b.x, b.w, b.h), (2048, 1080, 1920));
        assert!(!outputs(&laptop(false, false))[1].enabled);
    }

    #[test]
    fn the_same_kind_of_mode_is_kept() {
        for (vrr, id) in [(false, "2560x1600@240.000"), (true, "2560x1600@240.000+vrr")] {
            let state = laptop(vrr, false);
            let l = logical(&state.1, &cfgs(&outputs(&state))).unwrap();
            assert_eq!((l.len(), l[0].5[0].0, l[0].5[0].1), (1, "eDP-2", id));
            // Its color mode goes back as it was.
            assert_eq!(l[0].5[0].2.get("color-mode"), Some(&Value::U32(1)));
        }
        // 60 Hz has no VRR twin: the plain one.
        let state = laptop(true, false);
        let mut c = cfgs(&outputs(&state));
        c[0].rate = 60.0;
        assert_eq!(logical(&state.1, &c).unwrap()[0].5[0].1, "2560x1600@60.000");
        c[0].w = 1234;
        assert!(logical(&state.1, &c).is_err());
    }

    #[test]
    fn scales_are_the_ones_mutter_takes() {
        let outs = outputs(&laptop(false, true));
        let mut c = cfgs(&outs);
        // 1.74 is how the state's strings write 1.7391.
        c[1].scale = 1.74;
        c[1].x = 2048;
        exact(&mut c, &outs);
        assert_eq!(c[1].scale, 1.7391303777694702);
        assert_eq!(nearest(&[1.0, 1.25, 2.0], 1.6), Some(1.25));
        assert_eq!(nearest(&[], 1.6), None);
    }

    #[test]
    fn monitors_in_the_same_place_are_one() {
        let state = laptop(false, true);
        let outs = outputs(&state);
        let c = plan(&outs, cfgs(&outs), &Ask::Mirror(true)).unwrap();
        // The only size both have.
        assert!(c.iter().all(|c| (c.w, c.h, c.x, c.y, c.rotation) == (1920, 1080, 0, 0, 0)), "{c:?}");
        let l = logical(&state.1, &c).unwrap();
        assert_eq!((l.len(), l[0].5.len(), l[0].4), (1, 2, true));
        let mut other = c.clone();
        (other[0].primary, other[1].primary) = (false, true);
        exact(&mut other, &outs);
        assert!(other[0].primary && other[1].primary);
        // And apart again: each at its best, side by side.
        let c = plan(&outs, c, &Ask::Mirror(false)).unwrap();
        assert_eq!((c[0].name.as_str(), c[0].w, c[0].x, c[0].primary), ("eDP-2", 2560, 0, true));
        assert_eq!((c[1].w, c[1].rate, c[1].x), (1920, 144.0, 2048));
        assert_eq!(logical(&state.1, &c).unwrap().len(), 2);
        assert_eq!(plan(&outs, c.clone(), &Ask::Mirror(false)).unwrap(), c);
    }

    #[test]
    fn off_closes_the_hole_and_on_goes_to_the_right() {
        let outs = outputs(&laptop(false, true));
        let c = plan(&outs, cfgs(&outs), &Ask::Off("eDP-2".into())).unwrap();
        assert_eq!((c.len(), c[0].x), (1, 0));
        assert!(plan(&outs, c, &Ask::Off("DP-1".into())).is_err(), "never the last one");
        let outs = outputs(&laptop(false, false));
        let c = plan(&outs, cfgs(&outs), &Ask::On("DP-1".into())).unwrap();
        assert_eq!((c[1].name.as_str(), c[1].x, c[1].y, c[1].rate), ("DP-1", 2048, 0, 144.0));
        assert!(plan(&outs, c, &Ask::On("eDP-2".into())).is_err());
    }

    #[test]
    fn a_row_without_its_middle_one_closes_up() {
        let base = cfgs(&outputs(&laptop(false, true))).remove(0);
        let at = |name: &str, x: i32| OutCfg { name: name.into(), x, ..base.clone() };
        let mut c = vec![at("A", 0), at("C", 4096)];
        close_up(&mut c);
        assert_eq!((c[0].x, c[1].x, c[1].y), (0, 2048, 0));
        // The ones that touch stay where they are.
        let mut c = vec![at("A", 0), OutCfg { y: 300, ..at("B", 2048) }];
        close_up(&mut c);
        assert_eq!((c[0].y, c[1].x, c[1].y), (0, 2048, 300));
    }
}
