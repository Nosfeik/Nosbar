//! Test-mode guard for the dev harnesses (`scripts/dev/x-run`, `hypr-run`,
//! `wl-run`, which set NOSBAR_HEADLESS_TEST=1): a test bar never touches the
//! machine, the user's real session or files outside its own XDG dirs.
//!
//! In test mode every such effect is appended to
//! `$XDG_RUNTIME_DIR/nosbar-test-effects.log` and reported as done without
//! running it; reads still run. Outside test mode everything here allows
//! everything and changes nothing.
//!
//! - Processes: `install` puts a directory of links to this binary first in
//!   PATH, one per program of `PROGRAMS` found on the system. Whatever starts
//!   one of them by name (the bar, `sh -c` lines, scripts) runs this binary;
//!   `main` sees the name and calls `trampoline`, which logs the command line
//!   or execs the real program in place (same PID, stdio and signals).
//!   `classify` decides, from the arguments and the child's environment.
//! - D-Bus and libpulse writes ask `side_effects_allowed` (libpulse through
//!   `sound_allowed`, which lets a sound server of the harness; NetworkManager,
//!   BlueZ, asusd and power profiles through `system_bus_allowed`).
//! - File writes that can leave the XDG dirs (screenshots, recordings, editor
//!   exports) ask `may_write`.

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

/// Under `$XDG_RUNTIME_DIR`.
pub const LOG: &str = "nosbar-test-effects.log";
/// Under `$XDG_RUNTIME_DIR`: one folder of links per binary.
const SHIMS: &str = "nosbar-test-guard";
/// The test session as the first process of the run saw it. A child may get
/// another DISPLAY or runtime dir; these keep the ones of the harness.
const SESSION: [(&str, &str); 2] =
    [("DISPLAY", "NOSBAR_GUARD_DISPLAY"), ("XDG_RUNTIME_DIR", "NOSBAR_GUARD_RUNTIME_DIR")];

/// Programs started through the trampoline in test mode.
pub const PROGRAMS: &[&str] = &[
    // brightness, sound, power profile, ASUS, radios
    "brightnessctl", "pactl", "wpctl", "pw-cli", "pw-metadata", "amixer",
    "powerprofilesctl", "asusctl", "supergfxctl", "nmcli", "bluetoothctl", "rfkill",
    // power, the login session, machine settings, kills by name
    "systemctl", "loginctl", "poweroff", "reboot", "halt", "shutdown", "systemd-inhibit",
    "localectl", "timedatectl", "hostnamectl", "pkill", "killall",
    // clients of a display server or window manager
    "xrandr", "xset", "setxkbmap", "xinput", "xrdb", "xdotool", "xsetroot", "feh", "picom",
    "i3lock", "xclip", "xsel", "maim", "xcolor", "i3-msg", "swaymsg", "hyprctl",
    "wl-copy", "wl-paste", "grim", "slurp", "hyprlock", "swaylock", "wlr-randr",
    // writers of files
    "gpu-screen-recorder", "wf-recorder", "wl-screenrec", "ffmpeg",
    // the user's music: its command line reaches the running player
    "spotifast",
];

/// Started by a harness (NOSBAR_HEADLESS_TEST=1).
pub fn active() -> bool {
    std::env::var_os("NOSBAR_HEADLESS_TEST").is_some_and(|v| v == "1")
}

/// For D-Bus and libpulse writes: false in test mode, after logging `what`.
pub fn side_effects_allowed(what: &str) -> bool {
    if !active() {
        return true;
    }
    eprintln!("nosbar: test mode, not done: {what}");
    log(what);
    false
}

/// For calls to services of the session bus (GNOME's lock screen and
/// session manager): in test mode only on a bus of the harness, where a
/// stand-in answers, never on the user's.
pub fn session_bus_allowed(what: &str) -> bool {
    if !active() {
        return true;
    }
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let ours = own_bus(&bus, unsafe { libc::getuid() });
    if ours {
        log(&format!("test bus: {what}"));
        return true;
    }
    side_effects_allowed(what)
}

/// A session bus that isn't the user's (`/run/user/UID/bus`, or unknown).
fn own_bus(address: &str, uid: u32) -> bool {
    !address.is_empty() && !address.contains(&format!("/run/user/{uid}/"))
}

/// For libpulse writes: in test mode only on a sound server of the harness
/// (`$XDG_RUNTIME_DIR/pulse/native`), never on the user's.
pub fn sound_allowed(what: &str) -> bool {
    if active() && own_sound() {
        log(&format!("test sound: {what}"));
        return true;
    }
    side_effects_allowed(what)
}

fn own_sound() -> bool {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    !set("PULSE_SERVER")
        && !set("PULSE_RUNTIME_PATH")
        && env_path("XDG_RUNTIME_DIR").is_some_and(|d| !d.starts_with("/run/user") && d.join("pulse/native").exists())
}

/// For writes to services of the system bus (NetworkManager, BlueZ, asusd,
/// power profiles): in test mode only on a bus of the harness, where stand-ins
/// answer (`FALSOS=1 sesion …`), never on the machine's. Power, lock and sleep
/// don't use it: those are never done in test mode.
pub fn system_bus_allowed(what: &str) -> bool {
    if active() && own_system_bus() {
        log(&format!("test system bus: {what}"));
        return true;
    }
    side_effects_allowed(what)
}

fn own_system_bus() -> bool {
    let address = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or_default();
    env_path("XDG_RUNTIME_DIR").is_some_and(|d| test_system_bus(&address, &d))
}

/// One Unix socket inside the harness's runtime dir. Anything else (no
/// address, a list of them, the machine's) isn't ours.
fn test_system_bus(address: &str, runtime: &Path) -> bool {
    let Some(socket) = address.strip_prefix("unix:path=") else { return false };
    let (socket, runtime) = (resolve(Path::new(socket)), resolve(runtime));
    !address.contains([',', ';'])
        && !["/run", "/var/run"].iter().any(|d| runtime.starts_with(d) || socket.starts_with(d))
        && inside(&socket, &[runtime])
}

/// For file writes: false in test mode when `path` is outside the XDG dirs
/// of the harness (config, cache, state, data, runtime), after logging it.
pub fn may_write(path: &Path) -> bool {
    if !active() || inside(&resolve(path), &roots()) {
        return true;
    }
    let what = format!("write {}", path.display());
    eprintln!("nosbar: test mode, not done: {what}");
    log(&what);
    false
}

/// Test mode: remember the session and put the links first in PATH. Called
/// at the top of `main`, before any thread (it sets environment variables).
pub fn install() {
    if !active() {
        return;
    }
    let Some(rt) = env_path("XDG_RUNTIME_DIR") else {
        return eprintln!("nosbar: test mode without XDG_RUNTIME_DIR: programs are not guarded");
    };
    if std::env::var_os(SESSION[1].1).is_none() {
        for (var, saved) in SESSION {
            std::env::set_var(saved, std::env::var_os(var).unwrap_or_default());
        }
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let dir = rt.join(SHIMS).join(format!("{:016x}", hash(&exe)));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return eprintln!("nosbar: test guard: {}: {e}", dir.display());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for name in PROGRAMS {
        let link = dir.join(name);
        if link.symlink_metadata().is_ok() || real_program(name, &path, &exe).is_none() {
            continue;
        }
        // Atomic: another process of the run may be doing the same.
        let tmp = dir.join(format!(".{name}.{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        if std::os::unix::fs::symlink(&exe, &tmp).is_ok() && std::fs::rename(&tmp, &link).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    if std::env::split_paths(&path).next().as_deref() != Some(dir.as_path()) {
        if let Ok(joined) = std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&path))) {
            std::env::set_var("PATH", joined);
        }
    }
}

/// In test mode, the guarded program this process was started as (through
/// a link of `install`), if any.
pub fn shim_name() -> Option<String> {
    if !active() {
        return None;
    }
    let argv0 = std::env::args_os().next()?;
    let name = Path::new(&argv0).file_name()?.to_str()?;
    PROGRAMS.contains(&name).then(|| name.to_owned())
}

/// Run as `name`: log and exit 0, or exec the real program.
pub fn trampoline(name: &str) -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let text: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(why) = classify(name, &text, &Ctx::from_env()) {
        log(&format!("exec {} [{why}]", command_line(name, &text)));
        return ExitCode::SUCCESS;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(real) = real_program(name, &std::env::var_os("PATH").unwrap_or_default(), &exe) else {
        eprintln!("{name}: command not found");
        return ExitCode::from(127);
    };
    // In place, not util::command: the program keeps the ignored signals
    // its caller set (`nohup`, background jobs of a shell).
    let err = std::process::Command::new(real).arg0(name).args(&args).exec();
    eprintln!("{name}: {err}");
    ExitCode::from(126)
}

/// What a guarded program would talk to and where it may write.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    /// The child's DISPLAY, WAYLAND_DISPLAY, XDG_RUNTIME_DIR, I3SOCK, SWAYSOCK.
    pub display: Option<String>,
    pub wayland: Option<String>,
    pub runtime: Option<PathBuf>,
    pub i3sock: Option<PathBuf>,
    pub swaysock: Option<PathBuf>,
    /// The test session's DISPLAY ("" = none) and runtime dir.
    pub test_display: String,
    pub test_runtime: Option<PathBuf>,
    /// Where files may be written.
    pub roots: Vec<PathBuf>,
    pub home: PathBuf,
    /// The sound server is the harness's.
    pub own_sound: bool,
    /// PipeWire is the harness's.
    pub own_pipewire: bool,
    /// The system bus is the harness's.
    pub own_system_bus: bool,
}

impl Ctx {
    fn from_env() -> Ctx {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let path = |k: &str| env_path(k).map(|p| resolve(&p));
        Ctx {
            display: var("DISPLAY"),
            wayland: var("WAYLAND_DISPLAY"),
            runtime: path("XDG_RUNTIME_DIR"),
            i3sock: path("I3SOCK"),
            swaysock: path("SWAYSOCK"),
            test_display: var(SESSION[0].1).unwrap_or_default(),
            test_runtime: path(SESSION[1].1),
            roots: roots(),
            home: crate::services::util::home(),
            own_sound: own_sound(),
            own_pipewire: own_sound()
                && path("PIPEWIRE_REMOTE").zip(path("XDG_RUNTIME_DIR")).is_some_and(|(remote, runtime)| inside(&remote, &[runtime])),
            own_system_bus: own_system_bus(),
        }
    }

    fn test_socket(&self, socket: &Path) -> bool {
        self.test_runtime.as_ref().is_some_and(|rt| inside(&resolve(socket), std::slice::from_ref(rt)))
    }
}

/// Why `program args` must not run in test mode, or None for a read or an
/// action on the test session.
pub fn classify(program: &str, args: &[String], ctx: &Ctx) -> Option<&'static str> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let first = |takes: &[&str]| operands(&a, takes).first().copied();
    let has = |flags: &[&str]| a.iter().any(|x| flags.contains(x));
    match program {
        "brightnessctl" => (first(&["-d", "--device", "-c", "--class"]) == Some("set")
            || has(&["-s", "--save", "-r", "--restore"]))
        .then_some("brightness"),
        "pactl" => match first(&["-s", "--server", "-n", "--client-name", "-f", "--format"]) {
            None | Some("info" | "list" | "stat" | "subscribe" | "help") => None,
            Some(c) if c.starts_with("get-") => None,
            _ => (!ctx.own_sound).then_some("sound"),
        },
        "wpctl" => match first(&[]) {
            None | Some("status" | "get-volume" | "inspect" | "help") => None,
            _ => Some("sound"),
        },
        "pw-cli" => match first(&["-r", "--remote"]) {
            Some("ls" | "list-objects" | "info" | "i" | "dump" | "help" | "h") => None,
            _ => Some("sound"),
        },
        "pw-metadata" => (!ctx.own_pipewire
            && (operands(&a, &["-r", "--remote", "-n", "--name"]).len() >= 3 || has(&["-d", "--delete"])))
        .then_some("sound"),
        "amixer" => matches!(first(&["-c", "--card", "-D", "--device"]), Some("set" | "sset" | "cset"))
            .then_some("sound"),
        "powerprofilesctl" => match first(&[]) {
            Some("set" | "launch") => Some("power profile"),
            Some(c) if c.starts_with("configure") => Some("power profile"),
            _ => None,
        },
        "asusctl" | "supergfxctl" => {
            (a.is_empty() || !a.iter().all(|x| matches!(*x, "-h" | "--help" | "-v" | "--version"))).then_some("ASUS")
        }
        "nmcli" => (nmcli_writes(&operands(&a, NMCLI_VALUES)) && !ctx.own_system_bus).then_some("network"),
        "bluetoothctl" => match first(&["-a", "--agent", "-t", "--timeout"]) {
            Some("show" | "devices" | "list" | "info" | "paired-devices" | "version" | "help") => None,
            _ if has(&["-v", "--version", "-h", "--help"]) => None,
            _ => Some("bluetooth"),
        },
        "rfkill" => matches!(first(&["-o", "--output"]), Some("block" | "unblock" | "toggle")).then_some("radio"),
        "systemctl" => match first(SYSTEMD_VALUES) {
            None => None,
            Some(c) if SYSTEMCTL_READS.contains(&c) || c.starts_with("list-") || c.starts_with("is-") => None,
            _ => Some("power or services"),
        },
        "loginctl" => match first(SYSTEMD_VALUES) {
            None => None,
            Some(c) if c.starts_with("list-") || c.ends_with("-status") || c.starts_with("show-") => None,
            _ => Some("login session"),
        },
        "localectl" | "timedatectl" | "hostnamectl" => match first(SYSTEMD_VALUES) {
            None | Some("status" | "show" | "timesync-status" | "show-timesync") => None,
            Some(c) if c.starts_with("list-") => None,
            _ => Some("machine settings"),
        },
        "poweroff" | "reboot" | "halt" | "shutdown" => Some("power"),
        "spotifast" => (first(&[]) != Some("now-playing")).then_some("music"),
        "systemd-inhibit" => (!has(&["--list"])).then_some("power"),
        // By name it can hit the real session's processes; children of a
        // PID (`pkill -P`) are fine.
        "pkill" => (!a.iter().any(|x| *x == "-P" || x.starts_with("--parent"))).then_some("kill by name"),
        "killall" => Some("kill by name"),
        "i3-msg" | "swaymsg" => {
            let ops = operands(&a, &["-s", "--socket", "-t", "--type"]);
            if words(&ops).any(|w| w == "exit") {
                return Some("window manager exit");
            }
            let env = if program == "swaymsg" { ctx.swaysock.clone().or(ctx.i3sock.clone()) } else { ctx.i3sock.clone() };
            match flag(&a, &["-s", "--socket"]).map(PathBuf::from).or(env) {
                Some(socket) => (!ctx.test_socket(&socket)).then_some("another session"),
                // Found through DISPLAY's root window.
                None => x_foreign(ctx.display.as_deref(), ctx).then_some("another session"),
            }
        }
        "hyprctl" => {
            let ops = operands(&a, &["-i", "--instance"]);
            if ops.iter().any(|o| o.contains("hl.dsp.exit"))
                || (words(&ops).any(|w| w == "dispatch") && words(&ops).any(|w| w == "exit"))
            {
                return Some("window manager exit");
            }
            // Instances live in $XDG_RUNTIME_DIR/hypr (/run/user/UID without it).
            let ours = ctx.runtime.is_some() && ctx.runtime == ctx.test_runtime;
            (!ours).then_some("another session")
        }
        "xrandr" | "picom" | "xclip" => {
            x_foreign(flag(&a, &["-display", "--display", "-d"]).or(ctx.display.as_deref()), ctx).then_some("another session")
        }
        "xset" | "setxkbmap" | "xinput" | "xrdb" | "xdotool" | "xsetroot" | "feh" | "i3lock" | "xsel" | "xcolor" => {
            x_foreign(flag(&a, &["-display", "--display"]).or(ctx.display.as_deref()), ctx).then_some("another session")
        }
        "maim" => {
            if x_foreign(flag(&a, &["-x", "--xdisplay"]).or(ctx.display.as_deref()), ctx) {
                Some("another session")
            } else {
                writes_outside(&a, &[], ctx).then_some("file outside the test dirs")
            }
        }
        "wl-copy" | "wl-paste" | "slurp" | "hyprlock" | "swaylock" | "wlr-randr" => {
            wl_foreign(ctx).then_some("another session")
        }
        "grim" => {
            if wl_foreign(ctx) {
                Some("another session")
            } else {
                writes_outside(&a, &[], ctx).then_some("file outside the test dirs")
            }
        }
        "gpu-screen-recorder" | "wf-recorder" | "wl-screenrec" => {
            writes_outside(&a, &[], ctx).then_some("file outside the test dirs")
        }
        // Inputs (-i) are read.
        "ffmpeg" => writes_outside(&a, &["-i"], ctx).then_some("file outside the test dirs"),
        _ => None,
    }
}

const NMCLI_VALUES: &[&str] = &[
    "-f", "--fields", "-g", "--get-values", "-m", "--mode", "-c", "--colors", "-e", "--escape", "-w", "--wait",
    "--rescan",
];
const SYSTEMD_VALUES: &[&str] = &[
    "-p", "--property", "-t", "--type", "-H", "--host", "-M", "--machine", "-n", "--lines", "-o", "--output",
    "-s", "--signal", "--state", "--kill-whom", "--root",
];
const SYSTEMCTL_READS: &[&str] =
    &["status", "show", "cat", "help", "get-default", "show-environment", "whoami"];

/// `nmcli` objects and verbs may be abbreviated to any prefix.
fn nmcli_writes(ops: &[&str]) -> bool {
    let is = |w: &str, full: &str| !w.is_empty() && full.starts_with(w);
    let Some((&object, rest)) = ops.split_first() else { return false };
    let verb = rest.first().copied().unwrap_or("");
    if is(object, "general") {
        ((is(verb, "hostname") || is(verb, "logging")) && rest.len() > 1) || is(verb, "reload")
    } else if is(object, "networking") || is(object, "radio") {
        rest.iter().any(|w| matches!(*w, "on" | "off"))
    } else if is(object, "connection") {
        !(verb.is_empty() || is(verb, "show"))
    } else if is(object, "device") {
        if verb.is_empty() || ["status", "show", "lldp", "monitor"].iter().any(|f| is(verb, f)) {
            false
        } else if is(verb, "wifi") {
            let sub = rest.get(1).copied().unwrap_or("");
            !(sub.is_empty() || ["list", "rescan", "show-password"].iter().any(|f| is(sub, f)))
        } else {
            true
        }
    } else {
        !is(object, "monitor") && !is(object, "help")
    }
}

/// Arguments that aren't options nor option values (`takes` = the options
/// with a separate value).
fn operands<'a>(args: &[&'a str], takes: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut it = args.iter();
    let mut rest = false;
    while let Some(&a) = it.next() {
        if rest || !a.starts_with('-') || a == "-" {
            out.push(a);
        } else if a == "--" {
            rest = true;
        } else if takes.contains(&a) {
            it.next();
        }
    }
    out
}

/// The value of `-x VALUE` or `--x=VALUE` for any of `names`.
fn flag<'a>(args: &[&'a str], names: &[&str]) -> Option<&'a str> {
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        if names.contains(&a) {
            return it.next().copied();
        }
        if let Some((k, v)) = a.split_once('=') {
            if names.contains(&k) {
                return Some(v);
            }
        }
    }
    None
}

fn words<'a>(ops: &'a [&'a str]) -> impl Iterator<Item = &'a str> + 'a {
    ops.iter().flat_map(|o| o.split(|c: char| c.is_whitespace() || c == ';' || c == ',')).filter(|w| !w.is_empty())
}

/// `unix:0.0` and `:0` are the same display.
fn norm_display(d: &str) -> String {
    let d = d.strip_prefix("unix").unwrap_or(d);
    match d.rfind(':') {
        Some(i) => format!("{}{}", &d[..i], d[i..].split('.').next().unwrap_or("")),
        None => d.to_owned(),
    }
}

/// An X client aimed at a display other than the test one (none: it fails).
fn x_foreign(target: Option<&str>, ctx: &Ctx) -> bool {
    match target.filter(|t| !t.is_empty()) {
        None => false,
        Some(t) => ctx.test_display.is_empty() || norm_display(t) != norm_display(&ctx.test_display),
    }
}

/// A Wayland client whose socket isn't in the test runtime dir.
fn wl_foreign(ctx: &Ctx) -> bool {
    let name = ctx.wayland.as_deref().unwrap_or("wayland-0");
    let socket = if name.starts_with('/') {
        PathBuf::from(name)
    } else {
        match &ctx.runtime {
            Some(rt) => rt.join(name),
            // libwayland refuses a relative name without a runtime dir.
            None => return false,
        }
    };
    !ctx.test_socket(&socket)
}

/// Any path argument (`/x`, `~/x`, `--opt=/x`) outside the test dirs, but
/// not devices and kernel files; values of `skip` options are inputs.
fn writes_outside(args: &[&str], skip: &[&str], ctx: &Ctx) -> bool {
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        if skip.contains(&a) {
            it.next();
            continue;
        }
        let v = match a.split_once('=') {
            Some((k, v)) if k.starts_with('-') => v,
            _ => a,
        };
        let p = if let Some(rest) = v.strip_prefix("~/") {
            ctx.home.join(rest)
        } else if v.starts_with('/') {
            PathBuf::from(v)
        } else {
            continue;
        };
        if ["/dev", "/proc", "/sys"].iter().any(|d| p.starts_with(d)) {
            continue;
        }
        if !inside(&resolve(&p), &ctx.roots) {
            return true;
        }
    }
    false
}

/// The XDG dirs of the harness, resolved.
fn roots() -> Vec<PathBuf> {
    // The data folder only when the harness has its own: notes live there.
    let real = resolve(&crate::services::util::home().join(".local/share"));
    ["XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", SESSION[1].1]
        .iter()
        .filter_map(|k| env_path(k))
        .map(|p| resolve(&p))
        .filter(|p| *p != real)
        .collect()
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Absolute, with symlinks resolved as far as the path exists. A `..` that
/// is left after that makes it unusable (empty: inside nothing).
fn resolve(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut base = abs.as_path();
    let mut tail = Vec::new();
    loop {
        if let Ok(real) = base.canonicalize() {
            let mut out = real;
            for c in tail.iter().rev() {
                out.push(c);
            }
            return out;
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_owned());
                base = parent;
            }
            _ => break,
        }
    }
    if abs.components().any(|c| c == Component::ParentDir) {
        return PathBuf::new();
    }
    abs
}

fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    !path.as_os_str().is_empty()
        && !path.components().any(|c| c == Component::ParentDir)
        && roots.iter().any(|r| !r.as_os_str().is_empty() && path.starts_with(r))
}

/// The first `name` in PATH that isn't a link to this binary.
fn real_program(name: &str, path: &std::ffi::OsStr, exe: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let me = exe.canonicalize().ok();
    std::env::split_paths(path).map(|d| d.join(name)).find(|c| {
        c.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            && c.canonicalize().ok() != me
    })
}

fn hash(p: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// `name args` on one line, secrets (Wi-Fi passwords) hidden.
fn command_line(name: &str, args: &[String]) -> String {
    let secret = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.contains("password") || s.contains("psk") || s.contains("secret")
    };
    let mut out = vec![name.to_owned()];
    let mut hide = false;
    for a in args {
        if hide {
            out.push("***".into());
            hide = false;
        } else if let Some((k, _)) = a.split_once('=').filter(|(k, _)| secret(k)) {
            out.push(format!("{k}=***"));
        } else {
            hide = secret(a);
            out.push(if a.is_empty() || a.contains(char::is_whitespace) { format!("{a:?}") } else { a.clone() });
        }
    }
    out.join(" ")
}

/// One line per effect: `<unix ms> <pid> <what>`.
fn log(what: &str) {
    let Some(dir) = env_path(SESSION[1].1).or_else(|| env_path("XDG_RUNTIME_DIR")) else { return };
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("{ms} {} {}\n", std::process::id(), what.replace('\n', "\\n"));
    if let Ok(mut f) =
        std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join(LOG))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            display: Some(":91".into()),
            wayland: None,
            runtime: Some("/t/rt".into()),
            i3sock: Some("/t/rt/x-run.abc/i3.sock".into()),
            swaysock: None,
            test_display: ":91".into(),
            test_runtime: Some("/t/rt".into()),
            roots: vec!["/t/cfg".into(), "/t/cfg/cache".into(), "/t/rt".into()],
            home: "/home/u".into(),
            own_sound: false,
            own_pipewire: false,
            own_system_bus: false,
        }
    }

    fn check(line: &str, c: &Ctx) -> Option<&'static str> {
        let mut words = line.split(' ').map(str::to_owned);
        let program = words.next().unwrap();
        let args: Vec<String> = words.collect();
        classify(&program, &args, c)
    }

    #[track_caller]
    fn guarded(lines: &[&str], c: &Ctx) {
        for l in lines {
            assert!(check(l, c).is_some(), "should be guarded: {l}");
        }
    }

    #[track_caller]
    fn runs(lines: &[&str], c: &Ctx) {
        for l in lines {
            assert_eq!(check(l, c), None, "should run: {l}");
        }
    }

    #[test]
    fn the_sound_server_of_the_harness_can_be_changed() {
        let own = Ctx { own_sound: true, ..ctx() };
        runs(&["pactl set-sink-volume @DEFAULT_SINK@ +5%"], &own);
        // pw-metadata has a server of its own to look at.
        guarded(&["wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%+", "pw-metadata -n default 80 target.object 31 Spa:Id"], &own);
        runs(&["pw-metadata -n default 80 target.object 31 Spa:Id"], &Ctx { own_pipewire: true, ..own });
    }

    #[test]
    fn only_a_system_bus_of_the_harness_can_be_written() {
        let rt = Path::new("/tmp/t/run");
        assert!(test_system_bus("unix:path=/tmp/t/run/sistema", rt));
        for (address, runtime) in [
            ("", "/tmp/t/run"),
            ("unix:path=/run/dbus/system_bus_socket", "/tmp/t/run"),
            ("unix:path=/var/run/dbus/system_bus_socket", "/run/dbus"),
            ("unix:path=/run/user/1000/sistema", "/run/user/1000"),
            ("unix:path=/tmp/t/run/no;unix:path=/run/dbus/system_bus_socket", "/tmp/t/run"),
            ("unix:path=/tmp/t/run/../../../run/dbus/system_bus_socket", "/tmp/t/run"),
            ("unix:path=/tmp/other/sistema", "/tmp/t/run"),
            ("tcp:host=localhost,port=1", "/tmp/t/run"),
        ] {
            assert!(!test_system_bus(address, Path::new(runtime)), "{address}");
        }
        let own = Ctx { own_system_bus: true, ..ctx() };
        runs(&["nmcli radio wifi off", "nmcli -w 30 connection up uuid 123"], &own);
        guarded(&["bluetoothctl power off", "rfkill block all", "systemctl suspend", "asusctl profile -P Quiet"], &own);
    }

    #[test]
    fn hardware_writes_are_guarded_and_reads_run() {
        let c = ctx();
        guarded(
            &[
                "brightnessctl -d amdgpu_bl1 -e4 -n2 -q set 5%+",
                "brightnessctl --restore",
                "pactl set-sink-volume @DEFAULT_SINK@ +5%",
                "pactl set-default-sink alsa_output.x",
                "pactl load-module module-null-sink",
                "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%+",
                "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle",
                "pw-metadata 0 default.audio.sink x",
                "amixer -c 0 sset Master 5%+",
                "powerprofilesctl set performance",
                "asusctl profile -P Quiet",
                "nmcli radio wifi off",
                "nmcli r all on",
                "nmcli -w 30 connection up uuid 123",
                "nmcli connection delete uuid 123",
                "nmcli c down uuid 123",
                "nmcli -w 30 device wifi connect Casa password hunter2",
                "nmcli dev disconnect wlan0",
                "nmcli networking off",
                "bluetoothctl power off",
                "bluetoothctl connect AA:BB",
                "bluetoothctl",
                "rfkill block bluetooth",
            ],
            &c,
        );
        runs(
            &[
                "brightnessctl -d amdgpu_bl1 -e4 -n2 -m",
                "brightnessctl -l -m",
                "brightnessctl get",
                "pactl -f json list sinks",
                "pactl info",
                "pactl get-sink-volume @DEFAULT_SINK@",
                "wpctl status",
                "wpctl get-volume @DEFAULT_AUDIO_SINK@",
                "pw-metadata 0",
                "amixer get Master",
                "powerprofilesctl get",
                "powerprofilesctl",
                "nmcli -t radio wifi",
                "nmcli -t -f DEVICE,TYPE,STATE device",
                "nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list --rescan yes",
                "nmcli -t -f NAME,UUID,TYPE,ACTIVE connection show",
                "nmcli general status",
                "bluetoothctl show",
                "bluetoothctl devices Paired",
                "rfkill list",
                "rfkill",
            ],
            &c,
        );
    }

    #[test]
    fn power_menu_and_session_actions_are_guarded() {
        let c = ctx();
        guarded(
            &[
                "systemctl suspend",
                "systemctl reboot",
                "systemctl poweroff",
                "systemctl --user restart xss-lock",
                "systemctl -i hibernate",
                "loginctl lock-session",
                "loginctl terminate-session 2",
                "poweroff",
                "systemd-inhibit sleep 10",
                "localectl set-x11-keymap us",
                "pkill -x -u 1000 picom",
                "killall kitty",
                "i3-msg exit",
                "swaymsg exit",
                "hyprctl dispatch exit",
                "hyprctl dispatch hl.dsp.exit()",
            ],
            &c,
        );
        runs(
            &[
                "systemctl --user is-active xss-lock",
                "systemctl status",
                "systemctl -p ActiveState show foo.service",
                "systemctl list-units",
                "loginctl list-sessions",
                "loginctl show-session 2 -p Active",
                "localectl status",
                "systemd-inhibit --list",
                "pkill -P 4242",
                "i3-msg workspace 3",
                "i3-msg -t get_outputs",
            ],
            &c,
        );
        // The lock and the logout of the power menu, as `sh -c` runs them.
        assert_eq!(check("hyprctl dispatch hl.dsp.focus({ monitor = \"X\" })", &c), None);
    }

    #[test]
    fn only_the_test_session_is_reachable() {
        let mut c = ctx();
        runs(&["xrandr --output screen --mode 1280x1024", "xset dpms force off", "i3lock -n", "xclip -selection clipboard"], &c);
        guarded(&["xrandr --display :0 --output eDP-1 --off", "xrandr -d :0 -q", "setxkbmap -display :0 us", "i3-msg -s /run/user/1000/i3/ipc-socket.1 workspace 1"], &c);
        c.display = Some(":0".into());
        guarded(&["xrandr -q", "feh --bg-fill /x.png", "i3lock -n", "xdotool key super"], &c);
        // i3-msg goes to I3SOCK (the test i3), else to DISPLAY's i3.
        runs(&["i3-msg workspace 1"], &c);
        c.i3sock = None;
        guarded(&["i3-msg workspace 1"], &c);
        c.display = Some("unix:91.0".into());
        runs(&["xrandr -q"], &c);
        c.display = None;
        runs(&["xrandr -q"], &c);

        // Wayland: the socket must be in the test runtime dir.
        let mut w = ctx();
        w.wayland = Some("wayland-1".into());
        runs(&["wl-copy --type text/plain", "hyprctl monitors", "hyprctl -i 0 monitors", "grim -o HEADLESS-1 -"], &w);
        w.wayland = Some("/run/user/1000/wayland-0".into());
        guarded(&["wl-copy x", "grim -"], &w);
        w.wayland = Some("wayland-1".into());
        w.runtime = Some("/run/user/1000".into());
        guarded(&["wl-paste", "hyprctl monitors", "hyprlock"], &w);
        w.runtime = None;
        guarded(&["hyprctl monitors"], &w);
        let mut s = ctx();
        s.swaysock = Some("/t/rt/sway-ipc.1000.42.sock".into());
        runs(&["swaymsg -t get_outputs -r"], &s);
        s.swaysock = Some("/run/user/1000/sway-ipc.1000.7.sock".into());
        guarded(&["swaymsg -t get_outputs -r"], &s);

        // No test X display (a Wayland harness): any X target is foreign.
        let mut n = ctx();
        n.test_display.clear();
        guarded(&["xrandr -q"], &n);
    }

    #[test]
    fn writers_stay_in_the_test_dirs() {
        let c = ctx();
        guarded(
            &[
                "gpu-screen-recorder -w screen -o /home/u/Videos/R.mp4",
                "wf-recorder -f ~/Videos/R.mp4",
                "wf-recorder --file=/home/u/R.mp4",
                "ffmpeg -i /dev/video0 /home/u/x.mp4",
                "grim /home/u/Pictures/s.png",
                "maim /home/u/s.png",
                "gpu-screen-recorder -o /t/cfg/../../home/u/R.mp4",
            ],
            &c,
        );
        runs(
            &[
                "gpu-screen-recorder -w screen -o /t/cfg/videos/R.mp4",
                "wf-recorder -f /t/rt/R.mp4",
                "ffmpeg -i /home/u/in.mp4 /t/cfg/cache/out.mp4",
                "grim -g 0,0_10x10 -",
                "maim /dev/stdout",
            ],
            &c,
        );
    }

    #[test]
    fn paths_resolve_symlinks_and_reject_escapes() {
        let base = std::env::temp_dir().join(format!("nosbar-guard-{}", std::process::id()));
        let root = base.join("cfg");
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&root, base.join("short")).unwrap();
        std::os::unix::fs::symlink(std::env::temp_dir(), root.join("out")).unwrap();
        let roots = vec![resolve(&base.join("short"))];
        assert!(inside(&resolve(&root.join("a/b.png")), &roots));
        assert!(inside(&resolve(&base.join("short/new/dir/f")), &roots));
        assert!(!inside(&resolve(&root.join("out/f")), &roots), "a link out of the root");
        assert!(!inside(&resolve(&root.join("x/../../f")), &roots));
        assert!(!inside(&resolve(Path::new("/home/u/Pictures/s.png")), &roots));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn logged_command_lines_hide_secrets() {
        let args: Vec<String> =
            ["device", "wifi", "connect", "Casa", "password", "hunter2"].iter().map(|s| s.to_string()).collect();
        assert_eq!(command_line("nmcli", &args), "nmcli device wifi connect Casa password ***");
        let args = vec!["con".to_string(), "modify".into(), "x".into(), "wifi-sec.psk".into(), "s3cret".into()];
        assert_eq!(command_line("nmcli", &args), "nmcli con modify x wifi-sec.psk ***");
        assert_eq!(command_line("x", &["--password=abc".into()]), "x --password=***");
    }

    #[test]
    fn displays_compare_without_screen_or_unix_prefix() {
        assert_eq!(norm_display(":91.0"), ":91");
        assert_eq!(norm_display("unix:91"), ":91");
        assert_eq!(norm_display("localhost:10.0"), "localhost:10");
    }
}
