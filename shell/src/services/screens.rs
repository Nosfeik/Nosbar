//! Which monitor shows what: workspaces 1-5 on the laptop's panel, 6-10 on
//! the external monitor, and the bar (with i3's gap) only on the primary one.
//!
//! Output names change with the MUX (`HDMI-1-0` in hybrid mode, something else
//! on the dGPU), so nothing here is written into i3's config by name: the
//! panel is the output whose name starts with eDP/LVDS/DSI and the external
//! is any other. Workspaces are moved over i3 IPC (`[con_id=N] move
//! workspace to output`, which leaves focus and visibility alone) when an
//! output appears and when a workspace is created on the wrong side.
//!
//! On Hyprland the first five are the main monitor's (`places`), which is the
//! panel unless Ajustes says otherwise, or there is none: a desktop PC with
//! two monitors has them apart too.
//!
//! The gap: i3 has no per-output gaps, only global and per-workspace ones,
//! and `gaps ... all set` wipes the per-workspace values. So the generated
//! include (`settings::i3_include`) carries the global gap plus `workspace N
//! gaps left 0` for the workspaces that live off the bar's monitor
//! (`off_bar`), and is reloaded when that set changes; i3 applies those lines
//! when it creates a workspace and on reload.

use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use super::outputs::is_internal;
use super::places;
use super::workspace::Workspace;

/// Ajustes → Workspaces → "Todo en el monitor principal" off (the default):
/// 1-5 on the panel, 6-10 on the external monitor.
static SPLIT: AtomicBool = AtomicBool::new(true);
static LAYOUT: Mutex<Layout> = Mutex::new(Layout { external: false, primary_external: false });
static GEN: AtomicU64 = AtomicU64::new(0);

/// What the gaps depend on, from the `outputs` topic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// An external monitor is on.
    pub external: bool,
    /// The primary (the bar's) is the external one.
    pub primary_external: bool,
}

impl Layout {
    pub fn from_outputs(v: &Value) -> Self {
        let enabled: Vec<&Value> = v["outputs"]
            .as_array()
            // (On Hyprland one that mirrors another has no workspaces.)
            .map(|a| a.iter().filter(|o| o["enabled"] == true && o["mirror"].as_str().is_none_or(str::is_empty)).collect())
            .unwrap_or_default();
        let name = |o: &Value| o["name"].as_str().unwrap_or("").to_string();
        let external = enabled.iter().any(|o| !is_internal(&name(o)));
        let primary_external = external
            && enabled
                .iter()
                .find(|o| o["primary"] == true)
                .is_some_and(|o| !is_internal(&name(o)));
        Self { external, primary_external }
    }
}

pub fn set_split(split: bool) {
    if SPLIT.swap(split, Ordering::Relaxed) != split {
        place_later();
        // Which ones are of each monitor is in the topic `wm`.
        super::hyprland::again();
    }
}

pub fn split() -> bool {
    SPLIT.load(Ordering::Relaxed)
}

/// Remember the layout; true if it changed.
pub fn set_layout(l: Layout) -> bool {
    let mut cur = LAYOUT.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *cur != l;
    *cur = l;
    changed
}

pub fn layout() -> Layout {
    *LAYOUT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Workspaces that live on a monitor without the bar: no gap for them.
/// 11-20 are the ones i3 makes up for a monitor with nothing assigned.
pub fn off_bar(primary_only: bool, l: Layout) -> Vec<i64> {
    if !l.external {
        Vec::new()
    } else if primary_only {
        (11..=20).collect()
    } else if l.primary_external {
        (1..=5).collect()
    } else {
        (6..=20).collect()
    }
}

/// The side a numbered workspace belongs on: `true` = external.
fn wants_external(num: i64) -> Option<bool> {
    match num {
        1..=5 => Some(false),
        6..=10 => Some(true),
        _ => None,
    }
}

/// (panel, external) among the outputs there are workspaces on; on Hyprland,
/// the main one and the other.
fn sides(wss: &[Workspace]) -> Option<(&str, &str)> {
    apart_in(wss.iter().map(|w| w.output.as_str()), crate::session::is_hyprland())
}

/// i3 and Sway know no main one but the laptop's (`any`: without it too).
fn apart_in<'a>(outputs: impl Iterator<Item = &'a str> + Clone, any: bool) -> Option<(&'a str, &'a str)> {
    places::pair(outputs).filter(|(main, _)| any || is_internal(main))
}

/// The same among the names of some monitors, however they come.
pub fn sides_of(outputs: impl Iterator<Item = String>) -> Option<(String, String)> {
    let all: Vec<String> = outputs.collect();
    apart_in(all.iter().map(String::as_str), crate::session::is_hyprland()).map(|(a, b)| (a.to_owned(), b.to_owned()))
}

/// `a` and `b` belong to different monitors.
pub fn apart(wss: &[Workspace], a: i64, b: i64) -> bool {
    sides(wss).is_some() && wants_external(a).zip(wants_external(b)).is_some_and(|(a, b)| a != b)
}

/// `nosbar workspace N` for a workspace that doesn't exist yet: the
/// output to focus first so i3 creates it on its side (None: where it is).
pub fn create_on(wss: &[Workspace], num: i64, split: bool) -> Option<String> {
    if !split || wss.iter().any(|w| w.num == num) {
        return None;
    }
    let (int, ext) = sides(wss)?;
    let home = if wants_external(num)? { ext } else { int };
    let here = wss.iter().find(|w| w.focused).map(|w| w.output.as_str());
    (here != Some(home)).then(|| home.to_string())
}

/// One pass of i3 commands that puts each numbered workspace on its side,
/// then makes the external show one of 6-10 instead of the one i3 made up
/// for it (11...): an empty one is left for the lowest of 6-10, one that got
/// windows meanwhile is renamed to the first free number of 6-10. Empty
/// when everything is in place (call again after running them: the moves
/// change what is visible).
pub fn placement(wss: &[Workspace], split: bool) -> Vec<String> {
    if !split {
        return Vec::new();
    }
    let Some((int, ext)) = sides(wss) else {
        return Vec::new();
    };
    let mut moves = Vec::new();
    let mut swaps = Vec::new();
    for w in wss {
        let Some(to_ext) = wants_external(w.num) else { continue };
        let home = if to_ext { ext } else { int };
        if w.output == home {
            continue;
        }
        if !w.windows.is_empty() || wss.iter().filter(|o| o.output == w.output).count() > 1 {
            moves.push(format!("[con_id={}] move workspace to output \"{home}\"", w.id));
            continue;
        }
        // Empty and the only one of its monitor (i3 gave it the lowest free
        // number when the monitor came back): moving it would only make i3
        // make up another there, maybe of the wrong side again. Show a free
        // number of this side instead; i3 drops the empty one.
        let range = if to_ext { 1..=5 } else { 6..=10 };
        if let Some(free) = range.into_iter().find(|n| !wss.iter().any(|o| o.num == *n)) {
            swaps.push(format!("focus output \"{}\"", w.output));
            swaps.push(format!("workspace number {free}"));
        }
    }
    // Moves first: they may leave it with company.
    if !moves.is_empty() {
        return moves;
    }
    if !swaps.is_empty() {
        return swaps;
    }
    // Named workspaces (num -1) are the user's: only numbers above 10.
    let Some(shown) = wss.iter().find(|w| w.visible && w.output == ext && w.num > 10) else {
        return Vec::new();
    };
    if shown.windows.is_empty() {
        let target = wss
            .iter()
            .filter(|w| w.output == ext && wants_external(w.num) == Some(true))
            .map(|w| w.num)
            .min()
            .unwrap_or(6);
        return vec![format!("focus output \"{ext}\""), format!("workspace number {target}")];
    }
    match (6..=10).find(|n| !wss.iter().any(|w| w.num == *n)) {
        Some(free) => vec![format!(
            "rename workspace \"{}\" to \"{free}\"",
            escape(&shown.name)
        )],
        None => Vec::new(),
    }
}

fn escape(name: &str) -> String {
    name.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Hyprland opens each workspace where its rule says, whoever asks for it (a
/// shortcut of its own, the bar, an app): the rules of 1 to 10, ours, kept in
/// a table of its Lua so that they are the same ones each time. The ones of
/// the user's files that already say so are left alone. None: none of ours.
fn rules(wanted: Option<(&str, &str)>, there: &[Value]) -> String {
    let Some((panel, external)) = wanted else {
        return "for _, o in pairs(nosbar_spaces or {}) do pcall(o.r.set_enabled, o.r, false) end".into();
    };
    let mut lua = String::from(
        "nosbar_spaces = nosbar_spaces or {} \
         local function put(n, m, d) local o = nosbar_spaces[n] \
         if o and o.m == m and pcall(o.r.set_enabled, o.r, true) then return end \
         nosbar_spaces[n] = { m = m, r = hl.workspace_rule({ workspace = n, monitor = m, default = d }) } end",
    );
    for n in 1..=10 {
        let home = if wants_external(n) == Some(true) { external } else { panel };
        let name = n.to_string();
        if !there.iter().any(|r| r["workspaceString"] == name.as_str() && r["enabled"] != false && r["monitor"] == home) {
            lua.push_str(&format!(" put(\"{n}\", {}, {})", super::hyprland::lua_string(home), n == 1 || n == 6));
        }
    }
    lua
}

/// The workspaces a monitor shows only because it had to show one (empty and
/// of the other side), each with the one that goes there instead.
fn strays(wss: &[Workspace]) -> Vec<(String, i64)> {
    let Some((panel, external)) = sides(wss) else { return Vec::new() };
    wss.iter()
        .filter(|w| w.visible && w.windows.is_empty() && (w.output == panel || w.output == external))
        .filter_map(|w| {
            let of_external = w.output == external;
            // 11 and on are the ones Hyprland makes up when 1 to 10 are taken.
            if wants_external(w.num) == Some(of_external) {
                return None;
            }
            let own = wss.iter().filter(|o| o.output == w.output && wants_external(o.num) == Some(of_external)).map(|o| o.num).min();
            Some((w.output.clone(), own.unwrap_or(if of_external { 6 } else { 1 })))
        })
        .collect()
}

/// The monitors our rules are for (None: no rules of ours). The outer one:
/// nobody put them since Hyprland read its files.
type Ruled = Option<Option<(String, String)>>;
static RULED: Mutex<Ruled> = Mutex::new(None);

/// Hyprland forgot them (it read its files, or it is another one).
pub(super) fn forget_rules() {
    *RULED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// When the last workspace was sent to its monitor.
static PLACED: Mutex<Option<Instant>> = Mutex::new(None);

/// What Hyprland says of its workspaces may be of that.
pub(super) fn placing() -> bool {
    PLACED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_millis(400))
}

fn send_home(what: &str) -> Result<(), String> {
    *PLACED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    super::hyprland::command(what)
}

fn place_hypr() -> Result<(), String> {
    use super::hyprland::{command, query, syntax, Syntax};
    let lua = matches!(syntax()?, Syntax::Lua);
    let mut spaces = super::wm::current()?.workspaces()?;
    let split = split();
    let wanted = sides(&spaces).filter(|_| split);
    // With one monitor they do no harm, and the other may come back.
    if lua && (wanted.is_some() || !split) {
        let mut ruled = RULED.lock().unwrap_or_else(|e| e.into_inner());
        let owned = wanted.map(|(p, e)| (p.to_owned(), e.to_owned()));
        if ruled.as_ref() != Some(&owned) {
            let there: Vec<Value> = query("workspacerules").unwrap_or_default();
            command(&format!("eval {}", rules(wanted, &there)))?;
            *ruled = Some(owned);
        }
    }
    if !split {
        return Ok(());
    }
    if let Some((panel, external)) = sides(&spaces) {
        for w in &spaces {
            let Some(ext) = wants_external(w.num) else { continue };
            let home = if ext { external } else { panel };
            // The empty one a monitor shows comes after, once the rest are home.
            if w.output != home && (!w.windows.is_empty() || !w.visible) {
                send_home(&syntax()?.move_workspace(w.num, home))?;
            }
        }
        spaces = super::wm::current()?.workspaces()?;
    }
    if !lua {
        return Ok(());
    }
    for (output, n) in strays(&spaces) {
        // In one go, and back to where the user was.
        let output = super::hyprland::lua_string(&output);
        send_home(&format!(
            "eval local at, here = hl.get_cursor_pos(), hl.get_active_monitor() \
             hl.dispatch(hl.dsp.focus({{ monitor = {output} }})) \
             hl.dispatch(hl.dsp.focus({{ workspace = \"{n}\", on_current_monitor = true }})) \
             if here then hl.dispatch(hl.dsp.focus({{ monitor = here.name }})) end \
             if at then hl.dispatch(hl.dsp.cursor.move({{ x = at.x, y = at.y }})) end"
        ))?;
    }
    Ok(())
}

/// Run `placement` until nothing is left, then give the focus back to the
/// workspace that had it (if it still exists).
fn place_now() -> Result<(), String> {
    if crate::session::is_hyprland() {
        return place_hypr();
    }
    // GNOME's workspaces aren't tied to a monitor by their number.
    if !split() || crate::session::is_gnome() {
        return Ok(());
    }
    if crate::session::is_wayland() {
        let spaces = super::wm::current()?.workspaces()?;
        let Some((internal, external)) = sides(&spaces) else { return Ok(()) };
        for w in &spaces {
            let Some(ext) = wants_external(w.num) else { continue };
            let home = if ext { external } else { internal };
            // Moving the last empty workspace creates another one on its
            // old monitor. Leave these placeholders to the compositor.
            if w.output != home && (!w.windows.is_empty() || !w.visible) {
                let cmd = super::hyprland::syntax()?.move_workspace(w.num, home);
                super::hyprland::command(&cmd)?;
            }
        }
        return Ok(());
    }
    let start = super::workspace::workspaces(&super::i3::tree()?);
    let focused = start.iter().find(|w| w.focused).map(|w| (w.id, w.num));
    let mut ran = false;
    for _ in 0..4 {
        let wss = super::workspace::workspaces(&super::i3::tree()?);
        let cmds = placement(&wss, true);
        if cmds.is_empty() {
            break;
        }
        ran = true;
        super::i3::run_command(&cmds.join("; "))?;
    }
    if !ran {
        return Ok(());
    }
    if let Some((id, num)) = focused {
        let wss = super::workspace::workspaces(&super::i3::tree()?);
        if num > 0 && wss.iter().any(|w| w.id == id && !w.focused) {
            super::i3::run_command(&format!("workspace number {num}"))?;
        }
    }
    Ok(())
}

/// Outputs or workspaces changed: place the workspaces once things settle.
pub fn place_later() {
    let generation = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        if GEN.load(Ordering::SeqCst) == generation {
            if let Err(e) = place_now() {
                eprintln!("nosbar: screens: {e}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ws(id: u64, num: i64, output: &str, visible: bool, focused: bool, windows: &[u64]) -> Workspace {
        Workspace { id, num, name: num.to_string(), output: output.into(), visible, focused, windows: windows.to_vec() }
    }

    /// The first five are the main one's: also with two monitors and no
    /// laptop, on Hyprland.
    #[test]
    fn who_has_the_first_five() {
        let of = |names: &[&str], any: bool| apart_in(names.iter().copied(), any).map(|(a, b)| (a.to_owned(), b.to_owned()));
        let is = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(of(&["HDMI-1", "eDP-1"], false), is("eDP-1", "HDMI-1"));
        assert_eq!(of(&["HDMI-A-1", "DP-1"], true), is("DP-1", "HDMI-A-1"));
        assert_eq!(of(&["HDMI-A-1", "DP-1"], false), None, "i3 leaves them as they are");
        assert_eq!(of(&["eDP-1", "eDP-1"], true), None);
    }

    #[test]
    fn layout_from_the_outputs_topic() {
        let v = |hdmi_on: bool, hdmi_primary: bool| {
            json!({"outputs": [
                {"name": "eDP-1", "enabled": true, "primary": !hdmi_primary},
                {"name": "HDMI-1-0", "enabled": hdmi_on, "primary": hdmi_primary},
            ]})
        };
        assert_eq!(Layout::from_outputs(&v(false, false)), Layout::default());
        assert_eq!(Layout::from_outputs(&v(true, false)), Layout { external: true, primary_external: false });
        assert_eq!(Layout::from_outputs(&v(true, true)), Layout { external: true, primary_external: true });
        assert_eq!(Layout::from_outputs(&json!({})), Layout::default());
    }

    #[test]
    fn gaps_only_where_the_bar_is() {
        let alone = Layout::default();
        let ext = Layout { external: true, primary_external: false };
        let ext_primary = Layout { external: true, primary_external: true };
        assert!(off_bar(false, alone).is_empty());
        assert!(off_bar(true, alone).is_empty());
        assert_eq!(off_bar(false, ext), (6..=20).collect::<Vec<_>>());
        assert_eq!(off_bar(false, ext_primary), vec![1, 2, 3, 4, 5]);
        assert_eq!(off_bar(true, ext), (11..=20).collect::<Vec<_>>());
    }

    #[test]
    fn new_workspaces_are_born_on_their_side() {
        let wss = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(2, 11, "HDMI-1-0", true, false, &[])];
        assert_eq!(create_on(&wss, 6, true).as_deref(), Some("HDMI-1-0"));
        assert_eq!(create_on(&wss, 4, true), None); // already focused there
        assert_eq!(create_on(&wss, 2, true), None); // exists
        assert_eq!(create_on(&wss, 6, false), None);
        assert_eq!(create_on(&wss, 12, true), None);
        let on_ext = vec![ws(1, 2, "eDP-1", true, false, &[1]), ws(2, 7, "HDMI-1-0", true, true, &[])];
        assert_eq!(create_on(&on_ext, 3, true).as_deref(), Some("eDP-1"));
        // Without an external monitor everything is on the laptop.
        let alone = vec![ws(1, 2, "eDP-1", true, true, &[1])];
        assert_eq!(create_on(&alone, 8, true), None);
        // Names from the dGPU mode work the same.
        let dgpu = vec![ws(1, 1, "eDP-1-1", true, true, &[]), ws(2, 6, "DP-1-2", true, false, &[])];
        assert_eq!(create_on(&dgpu, 9, true).as_deref(), Some("DP-1-2"));
        assert_eq!(create_on(&dgpu, 3, true), None);
    }

    #[test]
    fn plugging_in_brings_6_to_10_back() {
        // Unplugged earlier: 7 and 9 went to the laptop; i3 made up 11 for the HDMI.
        let wss = vec![
            ws(1, 2, "eDP-1", true, true, &[1]),
            ws(2, 7, "eDP-1", false, false, &[2]),
            ws(3, 9, "eDP-1", false, false, &[3]),
            ws(4, 11, "HDMI-1-0", true, false, &[]),
        ];
        assert_eq!(
            placement(&wss, true),
            vec![
                "[con_id=2] move workspace to output \"HDMI-1-0\"".to_string(),
                "[con_id=3] move workspace to output \"HDMI-1-0\"".to_string(),
            ]
        );
        // After the moves the HDMI still shows the empty 11: show the lowest of 6-10.
        let wss = vec![
            ws(1, 2, "eDP-1", true, true, &[1]),
            ws(2, 7, "HDMI-1-0", false, false, &[2]),
            ws(3, 9, "HDMI-1-0", false, false, &[3]),
            ws(4, 11, "HDMI-1-0", true, false, &[]),
        ];
        assert_eq!(placement(&wss, true), vec!["focus output \"HDMI-1-0\"", "workspace number 7"]);
        // Nothing of 6-10 yet: the HDMI shows 6.
        let wss = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(4, 11, "HDMI-1-0", true, false, &[])];
        assert_eq!(placement(&wss, true), vec!["focus output \"HDMI-1-0\"", "workspace number 6"]);
        // Done.
        let wss = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(5, 6, "HDMI-1-0", true, false, &[])];
        assert!(placement(&wss, true).is_empty());
    }

    #[test]
    fn a_lone_workspace_on_the_wrong_side_is_swapped() {
        // After the monitor came back i3 gave it 1 (the lowest free number).
        let wss = vec![ws(1, 3, "eDP-1", true, true, &[1]), ws(2, 1, "HDMI-1-0", true, false, &[])];
        assert_eq!(placement(&wss, true), vec!["focus output \"HDMI-1-0\"", "workspace number 6"]);
        // Moves go first: after them it isn't alone and goes home too.
        let wss = vec![
            ws(1, 3, "eDP-1", true, true, &[1]),
            ws(3, 6, "eDP-1", false, false, &[2]),
            ws(2, 1, "HDMI-1-0", true, false, &[]),
        ];
        assert_eq!(placement(&wss, true), vec!["[con_id=3] move workspace to output \"HDMI-1-0\""]);
        // The same on the laptop's side.
        let wss = vec![ws(1, 8, "eDP-1", true, false, &[]), ws(2, 6, "HDMI-1-0", true, true, &[1])];
        assert_eq!(placement(&wss, true), vec!["focus output \"eDP-1\"", "workspace number 1"]);
    }

    #[test]
    fn hyprland_has_a_rule_for_each_one() {
        assert!(!rules(None, &[]).contains("workspace_rule"));
        let says = |n: &str, monitor: &str, on: bool| json!({"workspaceString": n, "enabled": on, "monitor": monitor});
        let lua = rules(Some(("eDP-1", "HDMI-A-1")), &[says("2", "eDP-1", true), says("3", "eDP-1", false), says("7", "eDP-1", true)]);
        assert!(lua.contains(r#" put("1", "eDP-1", true)"#) && lua.contains(r#" put("6", "HDMI-A-1", true)"#));
        assert!(lua.contains(r#" put("3", "eDP-1", false)"#) && lua.contains(r#" put("7", "HDMI-A-1", false)"#));
        assert!(!lua.contains(r#" put("2""#), "it says so already");
        assert_eq!(lua.matches(" put(\"").count(), 9);
    }

    #[test]
    fn a_monitor_does_not_stay_on_an_empty_one_of_the_other() {
        // Just plugged in: Hyprland showed the lowest free number there.
        let mut wss = vec![ws(1, 1, "eDP-1", true, true, &[1]), ws(2, 2, "HDMI-A-1", true, false, &[])];
        assert_eq!(strays(&wss), [("HDMI-A-1".to_owned(), 6)]);
        // Its own came back from the panel: the first of them.
        wss.push(ws(8, 8, "HDMI-A-1", false, false, &[4]));
        assert_eq!(strays(&wss), [("HDMI-A-1".to_owned(), 8)]);
        wss[1].num = 7;
        assert!(strays(&wss).is_empty());
        // One with windows is moved, not hidden; alone there are no sides.
        wss[1] = ws(2, 2, "HDMI-A-1", true, false, &[9]);
        assert!(strays(&wss).is_empty() && strays(&wss[..1]).is_empty());
        assert!(apart(&wss, 5, 6) && !apart(&wss, 1, 2) && !apart(&wss[..1], 5, 6));
    }

    #[test]
    fn placement_leaves_alone_what_it_should() {
        // 1-5 created on the external (a window rule while it had focus) go home.
        let wss = vec![ws(1, 2, "eDP-1", true, false, &[1]), ws(2, 4, "HDMI-1-0", true, true, &[5])];
        assert_eq!(placement(&wss, true), vec!["[con_id=2] move workspace to output \"eDP-1\"".to_string()]);
        // The made-up 11 got windows before the bar placed it: it becomes 6.
        let wss = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(2, 11, "HDMI-1-0", true, false, &[4])];
        assert_eq!(placement(&wss, true), vec!["rename workspace \"11\" to \"6\""]);
        // ...or the first free of 6-10; with all of them taken it stays.
        let mut full: Vec<Workspace> = (6..=10).map(|n| ws(n as u64 + 10, n, "HDMI-1-0", false, false, &[9])).collect();
        full.push(ws(2, 11, "HDMI-1-0", true, false, &[4]));
        full.push(ws(1, 2, "eDP-1", true, true, &[1]));
        full[0].num = 12;
        assert_eq!(placement(&full, true), vec!["rename workspace \"11\" to \"6\""]);
        full[0].num = 6;
        assert!(placement(&full, true).is_empty());
        // A named workspace is left alone.
        let mut named = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(2, -1, "HDMI-1-0", true, false, &[])];
        named[1].name = "chat".into();
        assert!(placement(&named, true).is_empty());
        // No external, or everything on the primary: nothing.
        let alone = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(2, 8, "eDP-1", false, false, &[2])];
        assert!(placement(&alone, true).is_empty());
        let wss = vec![ws(1, 2, "eDP-1", true, true, &[1]), ws(2, 11, "HDMI-1-0", true, false, &[])];
        assert!(placement(&wss, false).is_empty());
    }
}
