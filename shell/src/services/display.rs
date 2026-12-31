//! VM resolution menu. Modes and the current mode are read with RandR
//! (events, no polling); VM changes use `vm-resolution`. When the screen size
//! changes (from here or from VirtualBox's auto-resize) the wallpaper is
//! repainted and a screen event asks the UI to reposition its windows and
//! refresh i3 gaps. Window recreation and full-screen expose belong to UI.

use super::{util, wallpaper};
use serde_json::json;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::Event;

const MAX_MODES: usize = 14;

#[derive(Clone)]
struct Mode {
    name: String,
    w: u16,
    h: u16,
    /// Refresh of this very mode (RandR: from its timings), 0 when the
    /// name says it all (Hyprland's `WxH`, sway's `WxH@R`).
    rate: f64,
}

#[derive(Default)]
struct State {
    output: String,
    modes: Vec<Mode>,
    size: (u16, u16),
    /// Wayland: the `OPENER` this list was made for. Until it is the
    /// current one the rows are another output's (`ready`).
    opener: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Wayland: the output the menu last opened on (each output has its own bar).
static OPENER: Mutex<Option<String>> = Mutex::new(None);
static RESIZE_GEN: AtomicU64 = AtomicU64::new(0);

/// Fixed resolution chosen in the menu (e.g. "1920x1200"), and on its
/// second line the output it is for. While it exists, vbox-autofit and the
/// i3 start chain use it instead of the window size; without it the VM
/// follows the VirtualBox/VMware window (`--preferred`).
/// Under the config dir like the rest of i3-local (`~/.config` in a session,
/// the harness's own dir in x-run).
fn fixed_file() -> Option<std::path::PathBuf> {
    Some(crate::settings::config_dir().join("i3-local/resolution"))
}

/// Match `vm-resolution status` (`test -s`), without starting a process.
fn auto_enabled(file: &Path) -> bool {
    !file.metadata().is_ok_and(|m| m.len() > 0)
}

/// `mode`: the mode and its output, as `vm-resolution fixed` saves them.
fn set_fixed(file: &Path, mode: Option<(&str, &str)>) -> Result<(), String> {
    let result = match mode {
        Some((m, output)) => {
            if let Some(d) = file.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(file, format!("{m}\n{output}\n"))
        }
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
    };
    result.map_err(|e| format!("display: {}: {e}", file.display()))
}

fn vm_hardware(product: &str, vendor: &str) -> bool {
    [product, vendor].iter().any(|s| {
        let s = s.to_ascii_lowercase();
        s.contains("virtualbox") || s.contains("vmware") || s.contains("innotek")
    })
}

pub(crate) fn in_vm() -> bool {
    if crate::session::is_wayland() {
        return false;
    }
    static VM: OnceLock<bool> = OnceLock::new();
    *VM.get_or_init(|| {
        let dmi = Path::new("/sys/class/dmi/id");
        vm_hardware(
            &std::fs::read_to_string(dmi.join("product_name")).unwrap_or_default(),
            &std::fs::read_to_string(dmi.join("sys_vendor")).unwrap_or_default(),
        )
    })
}

#[derive(Clone, Copy)]
enum Policy<'a> {
    Auto,
    Fixed(Option<&'a str>),
}

/// Script completion precedes publication, including when RandR emits no event.
/// Only old installs without the script use the direct file/xrandr fallback.
/// Both act on `output`, the one the menu lists (not the first connected),
/// and change the saved policy only once RandR took the mode.
fn apply_policy(
    file: &Path,
    output: &str,
    current: Option<&str>,
    policy: Policy<'_>,
    mut run: impl FnMut(&Path, &[&str]) -> Result<(), String>,
) -> Result<(), String> {
    let script = file
        .parent()
        .ok_or("display: no config directory")?
        .join("bin/vm-resolution");
    if script.is_file() {
        return match policy {
            Policy::Auto => run(&script, &["--output", output, "auto"]),
            Policy::Fixed(None) => run(&script, &["--output", output, "fixed"]),
            Policy::Fixed(Some(mode)) => run(&script, &["--output", output, "fixed", mode]),
        };
    }
    match policy {
        Policy::Auto => {
            run(Path::new("xrandr"), &["--output", output, "--preferred"])?;
            set_fixed(file, None)
        }
        Policy::Fixed(mode) => {
            let chosen = mode.or(current).ok_or("display: no current mode")?;
            // No mode given: the current one, already on screen.
            if mode.is_some() {
                run(Path::new("xrandr"), &["--output", output, "--mode", chosen])?;
            }
            set_fixed(file, Some((chosen, output)))
        }
    }
}

fn change_policy(output: &str, current: Option<&str>, policy: Policy<'_>) -> Result<(), String> {
    let file = fixed_file().ok_or("display: HOME not set")?;
    apply_policy(&file, output, current, policy, |program, args| {
        let status = util::command(program)
            .args(args)
            .status()
            .map_err(|e| format!("display: {}: {e}", program.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("display: {}: {status}", program.display()))
        }
    })
}

fn read(conn: &impl Connection, root: u32) -> Option<State> {
    let res = conn
        .randr_get_screen_resources_current(root)
        .ok()?
        .reply()
        .ok()?;
    // mode names are concatenated in `names`, in the order of `modes`
    let mut offset = 0usize;
    let mut names = std::collections::HashMap::new();
    for m in &res.modes {
        let len = usize::from(m.name_len);
        let name = String::from_utf8_lossy(res.names.get(offset..offset + len)?).into_owned();
        offset += len;
        names.insert(m.id, (name, m.width, m.height, super::outputs::mode_rate(m)));
    }
    // The bar's output first: the menu opens by the bar, on the primary monitor.
    let mut outputs = res.outputs.clone();
    if let Some(i) = bar_output(conn, root).and_then(|b| outputs.iter().position(|o| *o == b)) {
        outputs[..=i].rotate_right(1);
    }
    for output in &outputs {
        let info = conn
            .randr_get_output_info(*output, res.config_timestamp)
            .ok()?
            .reply()
            .ok()?;
        if info.connection != randr::Connection::CONNECTED || info.crtc == 0 {
            continue;
        }
        let crtc = conn
            .randr_get_crtc_info(info.crtc, res.config_timestamp)
            .ok()?
            .reply()
            .ok()?;
        let (modes, size) = list_modes(
            &names,
            &info.modes,
            usize::from(info.num_preferred),
            crtc.mode,
            (crtc.width, crtc.height),
        );
        return Some(State {
            output: String::from_utf8_lossy(&info.name).into_owned(),
            modes,
            size,
            opener: None,
        });
    }
    None
}

/// One output's list for the menu: a mode per size, and the current size
/// from the CRTC's mode in the RandR table, not from the CRTC (turned 90°
/// its sides are swapped and match no modeline). For that size the row is
/// the CRTC's own mode (a custom modeline, not its `WxH` twin).
fn list_modes(
    names: &std::collections::HashMap<u32, (String, u16, u16, f64)>,
    ids: &[u32],
    preferred: usize,
    crtc_mode: u32,
    crtc_size: (u16, u16),
) -> (Vec<Mode>, (u16, u16)) {
    let size = names.get(&crtc_mode).map_or(crtc_size, |(_, w, h, _)| (*w, *h));
    let mut modes: Vec<Mode> = Vec::new();
    for id in ids.iter().filter(|id| **id == crtc_mode).chain(ids) {
        if let Some((name, w, h, rate)) = names.get(id) {
            if !modes.iter().any(|m| m.w == *w && m.h == *h) {
                modes.push(Mode { name: name.clone(), w: *w, h: *h, rate: *rate });
            }
        }
    }
    let preferred: Vec<_> = ids
        .iter()
        .take(preferred)
        .filter_map(|id| names.get(id).map(|(_, w, h, _)| (*w, *h)))
        .collect();
    retain_modes(&mut modes, size, &preferred);
    (modes, size)
}

/// The output of the monitor the X11 bar sits on: the primary RandR
/// monitor, else the first one (same order as `ui::x11::monitors`).
fn bar_output(conn: &impl Connection, root: u32) -> Option<randr::Output> {
    let rep = conn.randr_get_monitors(root, true).ok()?.reply().ok()?;
    let list: Vec<_> = rep
        .monitors
        .iter()
        .filter(|m| m.width > 0 && m.height > 0)
        .map(|m| (m.primary, m.outputs.first().copied()))
        .collect();
    pick_bar_output(&list)
}

fn pick_bar_output(monitors: &[(bool, Option<randr::Output>)]) -> Option<randr::Output> {
    monitors.iter().find(|(primary, _)| *primary).or(monitors.first()).and_then(|(_, o)| *o)
}

/// Keep the area order and the menu bound, reserving slots for active/preferred
/// resolutions even when a VM advertises many larger synthetic modes.
fn retain_modes(modes: &mut Vec<Mode>, current: (u16, u16), preferred: &[(u16, u16)]) {
    modes.sort_by_key(|m| std::cmp::Reverse(u32::from(m.w) * u32::from(m.h)));
    let mut keep = vec![false; modes.len()];
    let mut count = 0;
    for size in std::iter::once(&current).chain(preferred) {
        if let Some(i) = modes.iter().position(|m| (m.w, m.h) == *size) {
            if !keep[i] && count < MAX_MODES {
                keep[i] = true;
                count += 1;
            }
        }
    }
    for k in &mut keep {
        if count == MAX_MODES {
            break;
        }
        if !*k {
            *k = true;
            count += 1;
        }
    }
    let mut i = 0;
    modes.retain(|_| {
        let selected = keep[i];
        i += 1;
        selected
    });
}


/// The list is the one for the output the menu opened on (X11 has no
/// opener: the bar's monitor is always the one listed). Made for it is not
/// enough: if that output went away the list is another's (the focused or
/// first one), and its rows stay off.
fn ready(st: &State, opener: Option<&str>) -> bool {
    opener.is_none() || (st.opener.as_deref() == opener && Some(st.output.as_str()) == opener)
}

fn publish() {
    let opener = OPENER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = guard.as_ref();
    let (output, size) = st.map(|s| (s.output.clone(), s.size)).unwrap_or_default();
    let is_ready = st.is_some_and(|s| ready(s, opener.as_deref()));
    let modes: Vec<_> = st
        .map(|s| s.modes.as_slice())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(index, m)| {
            json!({
                "index": index,
                // A row changes this output to this mode (`set OUTPUT NAME`).
                "name": m.name,
                "res": format!("{} × {}", m.w, m.h),
                "current": (m.w, m.h) == size,
                // proportional outline for the row icon (max 24px wide)
                "w": format!("{}px", (24 * u32::from(m.w) / 1920).clamp(10, 24)),
                "h": format!("{}px", (24 * u32::from(m.h) / 1920).clamp(6, 16)),
            })
        })
        .collect();
    drop(guard);
    let enabled = crate::session::is_wayland() || fixed_file().is_none_or(|f| auto_enabled(&f));
    crate::bus::publish(
        "display",
        &json!({
            "output": output,
            "ready": is_ready,
            "current": format!("{} × {}", size.0, size.1),
            "modes": modes,
            "auto": { "available": in_vm() && !output.is_empty(), "enabled": enabled },
        }),
    );
}

/// The monitor the Pantalla menu lists and `display set` changes: the one
/// the menu opened on, else the focused one (Hyprland's focus follows the
/// pointer), else the first active one.
pub(super) fn from_monitors(outs: &[super::outputs::Output], focused: Option<&str>) {
    let opener = OPENER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut state = State { opener: opener.clone(), ..State::default() };
    let named = |n: Option<&str>| n.and_then(|n| outs.iter().find(|o| o.enabled && o.name == n));
    let target = named(opener.as_deref())
        .or_else(|| named(focused))
        .or_else(|| outs.iter().find(|o| o.enabled));
    if let Some(o) = target {
        state.output = o.name.clone();
        state.size = o.current().map(|m| (m.w, m.h)).unwrap_or_default();
        for m in &o.modes {
            if !state.modes.iter().any(|a| (a.w, a.h) == (m.w, m.h)) {
                state.modes.push(Mode { name: m.name.clone(), w: m.w, h: m.h, rate: 0.0 });
            }
        }
        let preferred: Vec<_> = o.modes.first().map(|m| (m.w, m.h)).into_iter().collect();
        retain_modes(&mut state.modes, state.size, &preferred);
    }
    store(state);
}

/// sway has no outputs service: the menu reads `get_outputs` itself.
fn from_sway() {
    let Ok(out) = util::command("swaymsg").args(["-t", "get_outputs", "-r"]).output() else {
        return;
    };
    let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else {
        return;
    };
    let opener = OPENER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    store(sway_state(&list, opener.as_deref()));
}

/// The output the menu opened on (else the focused one, else the first
/// active one) with its modes as sway names them (`WxH@R.RRRHz`).
fn sway_state(list: &[serde_json::Value], opener: Option<&str>) -> State {
    let active: Vec<_> = list.iter().filter(|o| o["active"] == true).collect();
    let named = |n: &str| active.iter().find(|o| o["name"] == n).copied();
    let Some(o) = opener
        .and_then(named)
        .or_else(|| active.iter().find(|o| o["focused"] == true).copied())
        .or_else(|| active.first().copied())
    else {
        return State { opener: opener.map(str::to_owned), ..State::default() };
    };
    let dim = |m: &serde_json::Value, k: &str| m[k].as_u64().and_then(|v| u16::try_from(v).ok()).unwrap_or(0);
    let mode = |m: &serde_json::Value| {
        let (w, h) = (dim(m, "width"), dim(m, "height"));
        let name = match m["refresh"].as_u64().filter(|r| *r > 0) {
            Some(r) => format!("{w}x{h}@{}.{:03}Hz", r / 1000, r % 1000),
            None => format!("{w}x{h}"),
        };
        Mode { name, w, h, rate: 0.0 }
    };
    let current = mode(&o["current_mode"]);
    let mut state = State {
        output: o["name"].as_str().unwrap_or_default().to_owned(),
        size: (current.w, current.h),
        opener: opener.map(str::to_owned),
        ..State::default()
    };
    // The current refresh for the current size, the highest for the others.
    let mut all: Vec<_> = o["modes"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    all.sort_by_key(|m| std::cmp::Reverse(m["refresh"].as_u64().unwrap_or(0)));
    for m in std::iter::once(&o["current_mode"]).chain(all) {
        let m = mode(m);
        if m.w > 0 && m.h > 0 && !state.modes.iter().any(|a| (a.w, a.h) == (m.w, m.h)) {
            state.modes.push(m);
        }
    }
    retain_modes(&mut state.modes, state.size, &[state.size]);
    state
}

fn store(state: State) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    // Only a size change of the same output repositions windows; another
    // output is just the menu opening on a different bar.
    let resized = guard.as_ref().is_some_and(|s| s.output == state.output && s.size != state.size);
    *guard = Some(state);
    drop(guard);
    publish();
    if resized {
        screen_changed_later();
    }
}

/// The Pantalla menu opened on Wayland output `name`: list and change that
/// one (the X11 bar only sits on the primary monitor, see `read`). Until
/// its list arrives the rows of the previous one show as not ready.
pub fn opened_on(name: &str) {
    *OPENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.to_owned());
    publish();
    thread::spawn(refresh_wayland);
}

fn refresh_wayland() {
    match crate::session::wm() {
        crate::session::Wm::Sway => from_sway(),
        _ => super::outputs::refresh(),
    }
}

pub fn start() {
    thread::spawn(|| loop {
        if let Err(e) = run() {
            eprintln!("nosbar: display: {e}");
        }
        thread::sleep(Duration::from_secs(5));
    });
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    conn.randr_query_version(1, 5)?.reply()?;
    conn.randr_select_input(
        root,
        randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE
            | randr::NotifyMask::CRTC_CHANGE,
    )?;
    conn.flush()?;
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = read(&conn, root);
    publish();
    loop {
        match conn.wait_for_event()? {
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                let new = read(&conn, root);
                let resized = {
                    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
                    let old = guard.as_ref().map(|s| s.size);
                    let resized = new.as_ref().map(|s| s.size) != old;
                    *guard = new;
                    resized
                };
                publish();
                super::outputs::refresh();
                super::nightlight::outputs_changed();
                if resized {
                    screen_changed_later();
                }
            }
            _ => {}
        }
    }
}

/// Screen size changes come in bursts (VirtualBox resizes step by step):
/// reopen the bar once things settle.
fn screen_changed_later() {
    let generation = RESIZE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(800));
        if RESIZE_GEN.load(Ordering::SeqCst) == generation {
            wallpaper::repaint();
            let size = STATE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|s| s.size)
                .unwrap_or_default();
            crate::bus::publish(
                "screen",
                &json!({"width": size.0, "height": size.1, "seq": generation}),
            );
        }
    });
}

/// Settings → Pantalla confirmed a new mode for `output` in a VM: make it
/// the fixed mode (vm-resolution), so autofit and the next session keep it.
pub(crate) fn persist_vm_mode(output: &str, mode: &str) -> Result<(), String> {
    change_policy(output, None, Policy::Fixed(Some(mode)))?;
    publish();
    Ok(())
}

/// The output and mode a `display set` names: `OUTPUT NAME` (a row of the
/// menu) or `INDEX` into the list. Refused while the list is not the one
/// for the output the menu opened on, or is another output's.
fn chosen(st: &State, opener: Option<&str>, args: &[&str]) -> Result<(String, Mode), String> {
    if !ready(st, opener) {
        return Err("display: the list is not the opened output's yet".into());
    }
    let mode = match args {
        [output, name] if *output == st.output => st.modes.iter().find(|m| m.name == *name),
        [output, _] => return Err(format!("display: the list is {}'s, not {output}'s", st.output)),
        [index] => st.modes.get(index.parse::<usize>().map_err(|_| "display: set expects an index")?),
        _ => return Err("display: set OUTPUT MODE | set INDEX".into()),
    };
    Ok((st.output.clone(), mode.cloned().ok_or("display: no such mode")?))
}

/// Refresh the auto-resize state (it lives outside X) before the menu opens.
/// On Wayland `opened_on` does it, once the UI knows the output.
pub fn refresh() {
    if crate::session::is_wayland() {
        return;
    }
    thread::spawn(publish);
}

pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["set", rest @ ..] => {
            let opener = OPENER.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let (output, mode) = {
                let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
                chosen(guard.as_ref().ok_or("display: RandR not available")?, opener.as_deref(), rest)?
            };
            if crate::session::wm() == crate::session::Wm::Sway {
                let out = util::command("swaymsg")
                    .args(["output", &output, "mode", &mode.name])
                    .output()
                    .map_err(|e| format!("swaymsg: {e}"))?;
                if !out.status.success() {
                    return Err(format!("swaymsg: {}", String::from_utf8_lossy(&out.stdout).trim()));
                }
                thread::spawn(from_sway);
                return Ok(());
            }
            // Like Ajustes → Pantalla: the monitors next to it move along.
            if crate::session::is_wayland() {
                return super::outputs::set_mode(&output, &mode.name, mode.w, mode.h, None);
            }
            if in_vm() {
                change_policy(&output, None, Policy::Fixed(Some(&mode.name)))?;
                publish();
                return Ok(());
            }
            // Saved (for vm-resolution at login) only once RandR shows it.
            // The outputs service applies it with its neighbours and the
            // snapshot, and on a failure has put them all back: plain xrandr
            // (this output alone) only where that service does not run.
            let via_outputs = super::outputs::running();
            // The row's own modeline: its name and its refresh go together.
            let rate = (mode.rate > 0.0).then_some(mode.rate);
            super::outputs::set_mode(&output, &mode.name, mode.w, mode.h, rate).or_else(|e| {
                if via_outputs {
                    return Err(e);
                }
                eprintln!("nosbar: display: {e}; plain xrandr");
                let status = util::command("xrandr")
                    .args(["--output", &output, "--mode", &mode.name])
                    .status()
                    .map_err(|e| format!("display: xrandr: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("display: xrandr: {status}"))
                }
            })?;
            match fixed_file() {
                Some(file) => set_fixed(&file, Some((&mode.name, &output))),
                None => Ok(()),
            }
        }
        ["auto-toggle"] if in_vm() => {
            let (output, current) = {
                let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
                let st = guard.as_ref().ok_or("display: RandR not available")?;
                let cur = st
                    .modes
                    .iter()
                    .find(|m| (m.w, m.h) == st.size)
                    .map(|m| m.name.clone());
                (st.output.clone(), cur)
            };
            let file = fixed_file().ok_or("display: HOME not set")?;
            let policy = if auto_enabled(&file) {
                Policy::Fixed(None)
            } else {
                Policy::Auto
            };
            change_policy(&output, current.as_deref(), policy)?;
            publish();
            Ok(())
        }
        _ => Err("display: expected set OUTPUT MODE | set INDEX | auto-toggle".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Config(std::path::PathBuf);

    impl Config {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "nosbar-display-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> std::path::PathBuf {
            self.0.join("resolution")
        }
    }

    impl Drop for Config {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn auto_state_matches_script_status_without_clients() {
        let config = Config::new();
        let file = config.file();
        assert!(auto_enabled(&file));
        std::fs::write(&file, "").unwrap();
        assert!(auto_enabled(&file));
        for contents in ["1920x1200\n", " \n", "custom-mode"] {
            std::fs::write(&file, contents).unwrap();
            assert!(!auto_enabled(&file));
        }
        set_fixed(&file, None).unwrap();
        assert!(auto_enabled(&file));
    }

    #[test]
    fn toggle_hardware_includes_both_guests_and_excludes_laptop() {
        assert!(vm_hardware("VirtualBox\n", "Oracle Corporation"));
        assert!(vm_hardware("", "innotek GmbH"));
        assert!(vm_hardware("VMware Virtual Platform", "VMware, Inc."));
        assert!(!vm_hardware("ROG Zephyrus G14", "ASUSTeK COMPUTER INC."));
        assert!(!vm_hardware("", ""));
    }

    #[test]
    fn installed_script_handles_auto_current_and_selected_mode() {
        let config = Config::new();
        let script = config.0.join("bin/vm-resolution");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "fixture").unwrap();
        for (policy, expected) in [
            (Policy::Auto, vec!["--output", "Virtual-1", "auto"]),
            (Policy::Fixed(None), vec!["--output", "Virtual-1", "fixed"]),
            (Policy::Fixed(Some("1920x1200")), vec!["--output", "Virtual-1", "fixed", "1920x1200"]),
        ] {
            let mut calls = 0;
            apply_policy(
                &config.file(),
                "Virtual-1",
                None,
                policy,
                |program, args| {
                    assert_eq!(program, script);
                    assert_eq!(args, expected);
                    calls += 1;
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(calls, 1);
            assert!(!config.file().exists());
        }
        // A broken installed script must surface its error, not alter policy.
        set_fixed(&config.file(), Some(("custom-mode", "Virtual-1"))).unwrap();
        let result = apply_policy(&config.file(), "Virtual-1", None, Policy::Auto, |_, _| {
            Err("script failed".into())
        });
        assert_eq!(result, Err("script failed".into()));
        assert!(!auto_enabled(&config.file()));
    }

    #[test]
    fn old_install_fallback_persists_current_selects_mode_and_clears_fixed() {
        let config = Config::new();
        let file = config.file();
        // Current mode need not be in the menu's shortened list.
        apply_policy(
            &file,
            "Virtual1",
            Some("custom-current"),
            Policy::Fixed(None),
            |_, _| panic!("freezing current mode requires no xrandr"),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "custom-current\nVirtual1\n");
        assert!(!auto_enabled(&file));
        apply_policy(
            &file,
            "Virtual1",
            None,
            Policy::Fixed(Some("1920x1200")),
            |program, args| {
                assert_eq!(program, Path::new("xrandr"));
                assert_eq!(args, ["--output", "Virtual1", "--mode", "1920x1200"]);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1920x1200\nVirtual1\n");
        apply_policy(&file, "Virtual1", None, Policy::Auto, |program, args| {
            assert_eq!(program, Path::new("xrandr"));
            assert_eq!(args, ["--output", "Virtual1", "--preferred"]);
            assert!(file.exists(), "the fixed mode went before RandR answered");
            Ok(())
        })
        .unwrap();
        assert!(auto_enabled(&file));
        assert!(
            apply_policy(&file, "Virtual1", None, Policy::Fixed(None), |_, _| panic!(
                "missing current mode"
            ))
            .is_err()
        );
        assert!(auto_enabled(&file));
    }

    #[test]
    fn old_install_fallback_keeps_the_policy_when_randr_refuses() {
        let config = Config::new();
        let file = config.file();
        set_fixed(&file, Some(("1600x900", "Virtual1"))).unwrap();
        let refuse = |_: &Path, _: &[&str]| Err::<(), _>("xrandr: cannot find mode".to_string());
        // A refused mode is not saved over the one that works.
        assert!(apply_policy(&file, "Virtual1", None, Policy::Fixed(Some("1920x1200")), refuse).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1600x900\nVirtual1\n");
        // Going back to auto keeps the fixed mode until RandR took it.
        assert!(apply_policy(&file, "Virtual1", None, Policy::Auto, refuse).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1600x900\nVirtual1\n");
    }

    #[test]
    fn sway_menu_uses_the_output_it_opened_on() {
        let list: Vec<serde_json::Value> = serde_json::from_value(json!([
            {"name": "eDP-1", "active": true, "focused": true,
             "current_mode": {"width": 2560, "height": 1600, "refresh": 165000},
             "modes": [{"width": 2560, "height": 1600, "refresh": 60000}, {"width": 2560, "height": 1600, "refresh": 165000}]},
            {"name": "HDMI-A-1", "active": true, "focused": false,
             "current_mode": {"width": 1920, "height": 1080, "refresh": 60000},
             "modes": [{"width": 1280, "height": 720, "refresh": 60000}, {"width": 1920, "height": 1080, "refresh": 50000},
                       {"width": 1920, "height": 1080, "refresh": 60000}]},
            {"name": "DP-2", "active": false, "focused": false, "current_mode": {}, "modes": []}
        ]))
        .unwrap();
        let st = sway_state(&list, Some("HDMI-A-1"));
        assert_eq!(st.output, "HDMI-A-1");
        assert_eq!(st.size, (1920, 1080));
        let names: Vec<_> = st.modes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["1920x1080@60.000Hz", "1280x720@60.000Hz"]);
        // Unknown or inactive opener: the focused output.
        assert_eq!(sway_state(&list, Some("DP-2")).output, "eDP-1");
        assert_eq!(sway_state(&list, None).modes[0].name, "2560x1600@165.000Hz");
        // Headless outputs have no modes and no refresh.
        let headless = vec![json!({"name": "HEADLESS-1", "active": true, "current_mode": {"width": 1280, "height": 720, "refresh": 0}, "modes": []})];
        assert_eq!(sway_state(&headless, None).modes[0].name, "1280x720");
        assert_eq!(sway_state(&[], None).output, "");
    }

    fn list(output: &str, opener: Option<&str>) -> State {
        State {
            output: output.into(),
            modes: vec![
                Mode { name: "1920x1080".into(), w: 1920, h: 1080, rate: 60.0 },
                Mode { name: "1280x720_60.00".into(), w: 1280, h: 720, rate: 60.0 },
            ],
            size: (1920, 1080),
            opener: opener.map(str::to_owned),
        }
    }

    #[test]
    fn a_row_changes_only_its_output_once_the_list_is_the_opened_ones() {
        // Opened on B while A's list is still there: no row applies.
        let a = list("A", Some("A"));
        assert!(!ready(&a, Some("B")));
        assert!(chosen(&a, Some("B"), &["A", "1920x1080"]).is_err());
        assert!(chosen(&a, Some("B"), &["0"]).is_err());
        // B's list arrived: its rows work, a stale row of A does not.
        let b = list("B", Some("B"));
        assert!(ready(&b, Some("B")));
        assert!(chosen(&b, Some("B"), &["A", "1920x1080"]).is_err());
        let (output, mode) = chosen(&b, Some("B"), &["B", "1280x720_60.00"]).unwrap();
        assert_eq!((output.as_str(), mode.name.as_str(), mode.w), ("B", "1280x720_60.00", 1280));
        assert!(chosen(&b, Some("B"), &["B", "800x600"]).is_err());
        assert_eq!(chosen(&b, Some("B"), &["1"]).unwrap().1.name, "1280x720_60.00");
        // X11: no opener, the bar's monitor is always the listed one.
        assert!(ready(&list("eDP-1", None), None));
        assert!(chosen(&list("eDP-1", None), None, &["eDP-1", "1920x1080"]).is_ok());
    }

    /// `vm-resolution` with a stand-in `xrandr`: two connected outputs, the
    /// menu's (Virtual-2) is not the first.
    #[test]
    fn vm_script_acts_on_the_output_it_is_given() {
        let config = Config::new();
        let home = config.0.join("home");
        let bin = config.0.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = config.0.join("xrandr.log");
        let xrandr = bin.join("xrandr");
        std::fs::write(
            &xrandr,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = --query ]; then\n\
                 printf 'Screen 0: minimum 1 x 1\\nVirtual-1 connected primary 1280x800+0+0\\n   1280x800 60.00*+\\nVirtual-2 connected 1920x1080+1280+0\\n   1920x1080 60.00*+\\n   1600x900_60.00 59.95\\nVirtual-3 disconnected\\n'\n\
                 elif [ -n \"$XRANDR_REFUSES\" ]; then exit 1\n\
                 else echo \"$*\" >>'{}'; fi\n",
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&xrandr, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../profiles/vm/bin/vm-resolution");
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let run_with = |args: &[&str], refuses: &str| {
            util::command("sh")
                .arg(&script)
                .args(args)
                .env("HOME", &home)
                .env("PATH", &path)
                .env("XRANDR_REFUSES", refuses)
                .status()
                .unwrap()
                .success()
        };
        let run = |args: &[&str]| run_with(args, "");
        let saved = home.join(".config/i3-local/resolution");
        let calls = || std::fs::read_to_string(&log).unwrap_or_default();
        // fixed MODE: applied to Virtual-2 and saved with it.
        assert!(run(&["--output", "Virtual-2", "fixed", "1600x900_60.00"]));
        assert_eq!(calls(), "--output Virtual-2 --mode 1600x900_60.00\n");
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "1600x900_60.00\nVirtual-2\n");
        // fixed alone: Virtual-2's current mode, not Virtual-1's.
        assert!(run(&["--output", "Virtual-2", "fixed"]));
        assert!(calls().ends_with("--output Virtual-2 --mode 1920x1080\n"));
        // At login (no output given): the saved one.
        std::fs::write(&saved, "1600x900_60.00\nVirtual-2\n").unwrap();
        assert!(run(&[]));
        assert!(calls().ends_with("--output Virtual-2 --mode 1600x900_60.00\n"));
        // An old file (mode only) or an output that is gone: the first.
        std::fs::write(&saved, "1280x800\n").unwrap();
        assert!(run(&[]));
        assert!(calls().ends_with("--output Virtual-1 --mode 1280x800\n"));
        std::fs::write(&saved, "1280x800\nVirtual-3\n").unwrap();
        assert!(run(&[]));
        assert!(calls().ends_with("--output Virtual-1 --mode 1280x800\n"));
        // auto on the given output; a given output that is not connected fails.
        assert!(run(&["--output", "Virtual-2", "auto"]));
        assert!(calls().ends_with("--output Virtual-2 --preferred\n"));
        assert!(!saved.exists());
        assert!(!run(&["--output", "Virtual-3", "auto"]));
        assert!(run(&["--output", "Virtual-2", "status"]));
        // RandR refuses: the saved policy stays as it was, fixed or auto.
        std::fs::write(&saved, "1600x900_60.00\nVirtual-2\n").unwrap();
        assert!(!run_with(&["--output", "Virtual-2", "fixed", "1280x720"], "1"));
        assert!(!run_with(&["--output", "Virtual-2", "auto"], "1"));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "1600x900_60.00\nVirtual-2\n");
    }

    #[test]
    fn x11_menu_uses_the_bar_monitor() {
        assert_eq!(pick_bar_output(&[(false, Some(7)), (true, Some(9))]), Some(9));
        assert_eq!(pick_bar_output(&[(false, Some(7)), (false, Some(9))]), Some(7));
        assert_eq!(pick_bar_output(&[]), None);
    }

    #[test]
    fn mode_limit_keeps_small_current_and_preferred_in_area_order() {
        let mut modes: Vec<_> = (1..=25)
            .map(|n| Mode {
                name: n.to_string(),
                w: n * 100,
                h: 800,
                rate: 60.0,
            })
            .collect();
        retain_modes(&mut modes, (300, 800), &[(200, 800)]);
        assert_eq!(modes.len(), MAX_MODES);
        assert!(modes.iter().any(|m| m.w == 300));
        assert!(modes.iter().any(|m| m.w == 200));
        assert!(modes.windows(2).all(|p| p[0].w >= p[1].w));
        assert_eq!(modes[0].w, 2500);
    }

    #[test]
    fn mode_limit_handles_overlap_missing_and_short_lists() {
        for count in [0, 3, 25] {
            let mut modes: Vec<_> = (1..=count)
                .map(|n| Mode {
                    name: n.to_string(),
                    w: n * 100,
                    h: 800,
                    rate: 60.0,
                })
                .collect();
            retain_modes(&mut modes, (100, 800), &[(100, 800), (99, 99)]);
            assert_eq!(modes.len(), usize::from(count).min(MAX_MODES));
            if count > 0 {
                assert!(modes.iter().any(|m| m.w == 100));
            }
        }
    }

    /// Opened on B, B went away while the list came: it is the focused A's,
    /// made for B. Its rows stay off; a row of A changes nothing.
    #[test]
    fn a_menu_whose_output_went_away_waits() {
        let list: Vec<serde_json::Value> = serde_json::from_value(json!([
            {"name": "A", "active": true, "focused": true,
             "current_mode": {"width": 1920, "height": 1080, "refresh": 60000},
             "modes": [{"width": 1920, "height": 1080, "refresh": 60000}]}
        ]))
        .unwrap();
        let st = sway_state(&list, Some("B"));
        assert_eq!((st.output.as_str(), st.opener.as_deref()), ("A", Some("B")));
        assert!(!ready(&st, Some("B")));
        assert!(chosen(&st, Some("B"), &["A", "1920x1080@60.000Hz"]).is_err());
        // Opened on A: A's list is ready.
        assert!(ready(&sway_state(&list, Some("A")), Some("A")));
    }

    /// i3 with a monitor turned 90°: the CRTC is 1080 wide, its mode is
    /// 1920x1080. The current row is that mode (by its own name), kept in
    /// a list cut to `MAX_MODES` from many larger ones.
    #[test]
    fn a_turned_crtc_lists_its_own_mode_as_current() {
        let mut names = std::collections::HashMap::new();
        names.insert(1, ("1920x1080".to_string(), 1920, 1080, 60.0));
        names.insert(2, ("1920x1080_60.00".to_string(), 1920, 1080, 59.96));
        let mut ids: Vec<u32> = Vec::new();
        for k in 0..16u16 {
            let id = 10 + u32::from(k);
            let (w, h) = (2000 + 64 * k, 1200 + 40 * k);
            names.insert(id, (format!("{w}x{h}"), w, h, 60.0));
            ids.push(id);
        }
        ids.extend([1, 2]);
        let (modes, size) = list_modes(&names, &ids, 1, 2, (1080, 1920));
        assert_eq!(size, (1920, 1080));
        assert!(modes.len() <= MAX_MODES);
        let current: Vec<_> = modes.iter().filter(|m| (m.w, m.h) == size).collect();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].name, "1920x1080_60.00");
        // With its own refresh, not the plain mode's.
        assert_eq!(current[0].rate, 59.96);
        // Not turned and on the plain one: that one.
        let (modes, _) = list_modes(&names, &ids, 1, 1, (1920, 1080));
        assert!(modes.iter().any(|m| m.name == "1920x1080"));
    }
}

