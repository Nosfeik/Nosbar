//! The machine for the notch's metrics page: processor, memory, GPUs, disks
//! and, only while its view asks for them, fans, network, power and
//! processes. `watch` starts a sampling thread and `watch(None)` ends it:
//! with the page closed there is no thread and nothing is read.
//!
//! Everything comes from /proc and /sys, except a discrete NVIDIA GPU: the
//! driver only answers to `nvidia-smi`, and asking keeps the card awake. So a
//! GPU that can power off is asked only while the kernel says it already is
//! on, and one that sits idle is left alone for a while (`Quiet`) so that it
//! can go back to sleep with the page open.
//!
//! Topic `metrics` (null = unknown):
//! `{seq, ms, host: {user, name, os, id}, cpu: {name, pct, temp, threads: [pct]},
//!   ram: {used, total, pct}, gpus: [{name, asleep, pct, temp, watts, used, total}],
//!   disks: [{mount, model, used, total, pct, temp}]}` plus, for the views that
//! show them, `net: {iface, rx, tx}` (bytes/s), `fans: [{name, rpm}]`,
//! `battery: {pct, status, watts}` and `procs: [{pid, start, name, cpu, mem, own}]`
//! (percent of the whole machine, bytes). `seq` grows with each tick; a view
//! change publishes in between with the same one.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Rows of the process list, on the page with the most room.
const PROCS: usize = 12;
/// Disks fill up slowly and their temperature is a command to the drive.
const DISK_EVERY: Duration = Duration::from_secs(10);
/// Time for the first percentages, which need two readings.
const FIRST: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Cpu,
    Mem,
}

/// What the page needs now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub ms: u64,
    /// Fans, network and power.
    pub sensors: bool,
    pub procs: Option<Sort>,
}

struct Ctl {
    want: Option<Want>,
    running: bool,
    /// Something changed that must show now (a process ended).
    poke: bool,
    /// Pid and start of the rows that stay on the page.
    kept: Vec<(i32, u64)>,
}
static CTL: Mutex<Ctl> = Mutex::new(Ctl { want: None, running: false, poke: false, kept: Vec::new() });
static WAKE: Condvar = Condvar::new();

fn ctl() -> MutexGuard<'static, Ctl> {
    CTL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sample like this from now on; None = stop.
pub fn watch(want: Option<Want>) {
    let mut c = ctl();
    c.want = want;
    if want.is_some() && !c.running && crate::settings::live() {
        c.running = std::thread::Builder::new().name("metrics".into()).spawn(run).is_ok();
    }
    WAKE.notify_all();
}

/// A reading for the page to open with, without waking a GPU or asking it
/// anything.
pub fn once() {
    if ctl().running || !crate::settings::live() {
        return;
    }
    let read = || {
        let mut m = Machine::new(Path::new("/"));
        for g in m.gpus.iter_mut().filter(|g| g.nvidia || g.can_sleep()) {
            g.quiet.until = Some(Instant::now() + Quiet::REST);
        }
        m.read_cpu();
        std::thread::sleep(FIRST);
        // Opened meanwhile: it has its own.
        if !ctl().running {
            m.publish(&Want { ms: 0, sensors: false, procs: None });
        }
    };
    let _ = std::thread::Builder::new().name("metrics".into()).spawn(read);
}

/// From the next reading on also tell how these are, under `kept`, whatever
/// they use: the page doesn't move them for now.
pub fn keep(rows: Vec<(i32, u64)>) {
    ctl().kept = rows;
}

fn run() {
    let mut m = Machine::new(Path::new("/"));
    let Some(mut shown) = ctl().want else {
        ctl().running = false;
        return;
    };
    // What needs no second reading shows at once.
    m.publish(&shown);
    let mut tick = Instant::now();
    let mut next = tick + FIRST;
    loop {
        let mut c = ctl();
        let want = loop {
            let Some(want) = c.want else {
                c.running = false;
                return;
            };
            let now = Instant::now();
            if want.ms != shown.ms {
                next = next.min(tick + Duration::from_millis(want.ms));
                shown.ms = want.ms;
            }
            if now >= next || want != shown || std::mem::take(&mut c.poke) {
                break want;
            }
            c = WAKE.wait_timeout(c, next - now).unwrap_or_else(|e| e.into_inner()).0;
        };
        drop(c);
        shown = want;
        let now = Instant::now();
        if now >= next {
            m.seq += 1;
            tick = now;
            next = now + Duration::from_millis(want.ms);
        }
        m.publish(&want);
    }
}

/// Ask a process of the user to end. `start` tells it from another one that
/// took its number meanwhile.
pub fn terminate(pid: i32, start: u64) {
    std::thread::spawn(move || {
        let same = Proc::read(pid, page_size()).is_some_and(|p| p.start == start);
        if pid <= 1 || !same || !own(pid) || !super::guard::side_effects_allowed(&format!("kill -TERM {pid}")) {
            return;
        }
        // SAFETY: plain syscall.
        if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
            eprintln!("nosbar: metrics: kill {pid}: {}", std::io::Error::last_os_error());
        }
        std::thread::sleep(Duration::from_millis(250));
        ctl().poke = true;
        WAKE.notify_all();
    });
}

fn own(pid: i32) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: always succeeds.
    fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == unsafe { libc::getuid() })
}

fn page_size() -> u64 {
    // SAFETY: plain query.
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64
}

fn text(p: &Path) -> Option<String> {
    Some(fs::read_to_string(p).ok()?.trim().to_owned())
}
fn number(p: &Path) -> Option<f64> {
    text(p)?.parse().ok()
}
fn dir(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(p).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}
fn name_of(p: &Path) -> &str {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("")
}
fn pct(used: f64, total: f64) -> f64 {
    if total > 0.0 { (used * 100.0 / total).clamp(0.0, 100.0) } else { 0.0 }
}
/// One decimal is all the page shows.
fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

// ---------------------------------------------------------------- the machine

struct Machine {
    root: PathBuf,
    seq: u64,
    host: Value,
    cpu_name: String,
    /// (idle, total) of the whole and of each thread at the last reading.
    ticks: Vec<(u64, u64)>,
    cpu: Vec<Option<f64>>,
    cpu_temp: Option<PathBuf>,
    gpus: Vec<Gpu>,
    smi: Option<Smi>,
    disks: Value,
    disks_at: Option<Instant>,
    fans: Vec<(String, PathBuf)>,
    net: Option<(String, u64, u64, Instant)>,
    /// Start, ticks and percent of each process at `procs_at`.
    procs: HashMap<i32, (u64, u64, f64)>,
    procs_at: Option<Instant>,
}

impl Machine {
    fn new(root: &Path) -> Self {
        let hwmons = dir(&root.join("sys/class/hwmon"));
        let hwmon = |names: &[&str]| {
            names.iter().find_map(|n| hwmons.iter().find(|h| text(&h.join("name")).as_deref() == Some(n)))
        };
        let info = fs::read_to_string(root.join("proc/cpuinfo")).unwrap_or_default();
        let model = info.lines().find_map(|l| l.strip_prefix("model name")?.split_once(':')).map_or("", |(_, v)| v.trim());
        let (cpu_name, igpu) = cpu_names(model);
        Machine {
            root: root.to_owned(),
            seq: 0,
            host: host(root),
            cpu_name,
            ticks: Vec::new(),
            cpu: Vec::new(),
            cpu_temp: hwmon(&["k10temp", "zenpower", "coretemp", "cpu_thermal", "acpitz"]).map(|h| h.join("temp1_input")),
            gpus: gpus(root, igpu.as_deref()),
            smi: None,
            disks: Value::Null,
            disks_at: None,
            fans: fans(&hwmons),
            net: None,
            procs: HashMap::new(),
            procs_at: None,
        }
    }

    fn publish(&mut self, want: &Want) {
        let now = Instant::now();
        self.read_cpu();
        let (used, total) = memory(&fs::read_to_string(self.root.join("proc/meminfo")).unwrap_or_default());
        if self.disks_at.is_none_or(|t| now - t >= DISK_EVERY) {
            self.disks = disks(&self.root);
            self.disks_at = Some(now);
        }
        let gpus: Vec<Value> = self.gpus.iter_mut().map(|g| g.read(&mut self.smi, now)).collect();
        let muted = self.gpus.iter().map(|g| g.mute).collect::<Vec<_>>();
        let gpus: Vec<Value> = gpus.into_iter().zip(&muted).filter(|(_, mute)| !**mute).map(|(g, _)| g).collect();
        self.gpus.retain(|g| !g.mute);
        let mut out = json!({
            "seq": self.seq,
            "ms": want.ms,
            "host": self.host,
            "cpu": {
                "name": self.cpu_name,
                "pct": self.cpu.first().copied().flatten(),
                "temp": self.cpu_temp.as_deref().and_then(number).map(|t| (t / 1000.0).round()),
                "threads": self.cpu.get(1..).unwrap_or_default(),
            },
            "ram": {"used": used, "total": total, "pct": round1(pct(used as f64, total as f64))},
            "gpus": gpus,
            "disks": self.disks,
        });
        if want.sensors {
            out["net"] = self.network(now);
            out["fans"] = self
                .fans
                .iter()
                .filter_map(|(name, p)| Some(json!({"name": name, "rpm": number(p)?})))
                .collect();
            out["battery"] = battery(&self.root);
        } else {
            self.net = None;
        }
        match want.procs {
            Some(sort) => {
                let kept = ctl().kept.clone();
                (out["procs"], out["kept"]) = self.processes(sort, &kept);
            }
            None => {
                self.procs.clear();
                self.procs_at = None;
            }
        }
        crate::bus::publish("metrics", &out);
    }

    fn read_cpu(&mut self) {
        let now = cpu_ticks(&fs::read_to_string(self.root.join("proc/stat")).unwrap_or_default());
        let whole = |v: &[(u64, u64)]| v.first().map_or(0, |t| t.1);
        // A view change right after a tick: too short to tell anything new.
        if whole(&now).saturating_sub(whole(&self.ticks)) < 2 * now.len() as u64 {
            return;
        }
        self.cpu = now
            .iter()
            .enumerate()
            .map(|(i, &(idle, total))| {
                let &(idle0, total0) = self.ticks.get(i)?;
                let dt = total.checked_sub(total0).filter(|d| *d > 0)?;
                Some(round1(pct(dt.saturating_sub(idle.saturating_sub(idle0)) as f64, dt as f64)))
            })
            .collect();
        self.ticks = now;
    }

    fn network(&mut self, now: Instant) -> Value {
        let Some(iface) = super::sys::default_iface() else {
            self.net = None;
            return Value::Null;
        };
        let read = |n: &str| number(&self.root.join(format!("sys/class/net/{iface}/statistics/{n}"))).unwrap_or(0.0) as u64;
        let (rx, tx) = (read("rx_bytes"), read("tx_bytes"));
        let rates = match &self.net {
            Some((i, rx0, tx0, at)) if *i == iface && now > *at => {
                let dt = (now - *at).as_secs_f64().max(0.05);
                Some((rx.saturating_sub(*rx0) as f64 / dt, tx.saturating_sub(*tx0) as f64 / dt))
            }
            _ => None,
        };
        let out = json!({"iface": iface, "rx": rates.map(|r| r.0.round()), "tx": rates.map(|r| r.1.round())});
        self.net = Some((iface, rx, tx, now));
        out
    }

    /// The processes that use the most, measured between two calls, and those
    /// of `kept`: the ones that are no more only say so.
    fn processes(&mut self, sort: Sort, kept: &[(i32, u64)]) -> (Value, Value) {
        let last = *self.procs_at.get_or_insert_with(|| {
            self.procs = scan_procs().into_iter().map(|p| (p.pid, (p.start, p.ticks, 0.0))).collect();
            let at = Instant::now();
            std::thread::sleep(FIRST);
            at
        });
        let (now, list) = (Instant::now(), scan_procs());
        let cpus = self.ticks.len().saturating_sub(1).max(1) as f64;
        // SAFETY: plain query.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        let span = (now - last).as_secs_f64() * hz * cpus;
        // Another order right after a tick: too short to tell anything new.
        let fresh = now - last >= FIRST;
        let mut rows: Vec<(f64, Proc)> = list
            .into_iter()
            .map(|p| {
                // New since the last reading: all its time is of this span.
                let (before, pct0) = match self.procs.get(&p.pid) {
                    Some((start, ticks, pct)) if *start == p.start => (*ticks, *pct),
                    _ => (0, 0.0),
                };
                (if fresh { pct(p.ticks.saturating_sub(before) as f64, span) } else { pct0 }, p)
            })
            .collect();
        if fresh {
            self.procs = rows.iter().map(|(cpu, p)| (p.pid, (p.start, p.ticks, *cpu))).collect();
            self.procs_at = Some(now);
        }
        rows.sort_by(|a, b| match sort {
            Sort::Cpu => b.0.total_cmp(&a.0).then(b.1.mem.cmp(&a.1.mem)),
            Sort::Mem => b.1.mem.cmp(&a.1.mem),
        });
        let row = |(cpu, p): &(f64, Proc)| {
            json!({"pid": p.pid, "start": p.start, "name": program(p.pid).unwrap_or_else(|| p.name.clone()),
                   "cpu": round1(*cpu), "mem": p.mem, "own": own(p.pid)})
        };
        let still = |&(pid, start): &(i32, u64)| {
            let at = rows.iter().find(|(_, p)| (p.pid, p.start) == (pid, start));
            at.map_or_else(|| json!({"pid": pid, "start": start, "gone": true}), row)
        };
        (rows.iter().take(PROCS).map(row).collect(), kept.iter().map(still).collect())
    }
}

fn scan_procs() -> Vec<Proc> {
    let page = page_size();
    fs::read_dir("/proc")
        .map(|d| d.flatten().filter_map(|e| Proc::read(e.file_name().to_str()?.parse().ok()?, page)).collect())
        .unwrap_or_default()
}

/// (idle, total) ticks of the machine and of each thread, from /proc/stat.
fn cpu_ticks(stat: &str) -> Vec<(u64, u64)> {
    stat.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            // user nice system idle iowait irq softirq steal
            let v: Vec<u64> = l.split_whitespace().skip(1).take(8).filter_map(|w| w.parse().ok()).collect();
            (v.get(3).unwrap_or(&0) + v.get(4).unwrap_or(&0), v.iter().sum())
        })
        .collect()
}

/// (used, total) bytes from /proc/meminfo.
fn memory(info: &str) -> (u64, u64) {
    let field = |name: &str| -> u64 {
        info.lines()
            .find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = field("MemTotal:");
    (total.saturating_sub(field("MemAvailable:")), total)
}

/// "AMD Ryzen 7 7840HS w/ Radeon 780M" → the processor and its own GPU.
fn cpu_names(model: &str) -> (String, Option<String>) {
    let mut name = model.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let mut igpu = None;
    for sep in [" w/ ", " with "] {
        if let Some((cpu, gpu)) = name.split_once(sep) {
            igpu = Some(gpu.trim().trim_end_matches(" Graphics").to_owned());
            name = cpu.to_owned();
            break;
        }
    }
    let name = name.split(" @ ").next().unwrap_or("");
    let words: Vec<&str> =
        name.split_whitespace().filter(|w| !matches!(*w, "CPU" | "Processor") && !w.ends_with("-Core")).collect();
    // "Radeon" alone says nothing: the PCI table knows more.
    (words.join(" "), igpu.filter(|g| g.contains(|c: char| c.is_ascii_digit())))
}

fn host(root: &Path) -> Value {
    let os = fs::read_to_string(root.join("etc/os-release")).unwrap_or_default();
    let field = |k: &str| {
        os.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map_or("", |v| v.trim_matches('"'))
            .to_owned()
    };
    // SAFETY: the record is read before any other passwd call of this thread.
    let (login, full) = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        let get = |p: *const libc::c_char| {
            if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        if pw.is_null() { Default::default() } else { (get((*pw).pw_name), get((*pw).pw_gecos)) }
    };
    let full = full.split(',').next().unwrap_or("").trim().to_owned();
    json!({
        "user": if full.is_empty() { login } else { full },
        "name": text(&root.join("proc/sys/kernel/hostname")).unwrap_or_default(),
        "os": field("NAME"),
        "id": field("ID"),
    })
}

/// The labelled fans, or every one when none has a name.
fn fans(hwmons: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let all: Vec<(String, PathBuf)> = hwmons
        .iter()
        .flat_map(|h| dir(h))
        .filter(|p| name_of(p).starts_with("fan") && name_of(p).ends_with("_input"))
        .map(|p| {
            let label = text(&p.with_file_name(name_of(&p).replace("_input", "_label"))).unwrap_or_default();
            (label.trim_end_matches("_fan").to_lowercase(), p)
        })
        .collect();
    let named: Vec<_> = all.iter().filter(|(n, _)| !n.is_empty()).cloned().collect();
    let mut list = if named.is_empty() { all } else { named };
    list.truncate(4);
    list
}

/// The system battery with what it takes or gives in W.
fn battery(root: &Path) -> Value {
    for p in dir(&root.join("sys/class/power_supply")) {
        if text(&p.join("type")).as_deref() != Some("Battery") || text(&p.join("scope")).as_deref() == Some("Device") {
            continue;
        }
        let micro = |n: &str| number(&p.join(n)).map(|v| v.abs() / 1e6);
        let watts = micro("power_now").or_else(|| Some(micro("current_now")? * micro("voltage_now")?));
        return json!({
            "pct": number(&p.join("capacity")),
            "status": text(&p.join("status")),
            "watts": watts.map(round1),
        });
    }
    Value::Null
}

// ---------------------------------------------------------------- processes

struct Proc {
    pid: i32,
    name: String,
    /// User plus system time, in clock ticks.
    ticks: u64,
    /// When it started, in ticks since boot: with the pid, its identity.
    start: u64,
    /// Resident bytes.
    mem: u64,
}

impl Proc {
    fn read(pid: i32, page: u64) -> Option<Self> {
        Self::parse(pid, &fs::read_to_string(format!("/proc/{pid}/stat")).ok()?, page)
    }

    /// `pid (name) state ppid …`; the name may hold spaces and parentheses.
    fn parse(pid: i32, stat: &str, page: u64) -> Option<Self> {
        let (a, b) = (stat.find('(')?, stat.rfind(')')?);
        let f: Vec<&str> = stat.get(b + 2..)?.split(' ').collect();
        let n = |field: usize| f.get(field - 3)?.trim().parse::<u64>().ok();
        Some(Self {
            pid,
            name: stat.get(a + 1..b)?.to_owned(),
            ticks: n(14)? + n(15)?,
            start: n(22)?,
            mem: n(24)? * page,
        })
    }
}

/// The program's file name: the kernel cuts names at 15 letters and threads
/// rename themselves ("Isolated Web Co").
fn program(pid: i32) -> Option<String> {
    let exe = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = name_of(&exe).trim_end_matches(" (deleted)").trim_end_matches("-bin");
    if name.chars().any(char::is_alphabetic) {
        return Some(name.to_owned());
    }
    // A file named by its version ("…/versions/2.1.0"): what it was run as.
    let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let run = String::from_utf8_lossy(line.split(|b| *b == 0).next()?).into_owned();
    let name = name_of(Path::new(&run)).to_owned();
    (!name.is_empty()).then_some(name)
}

// ---------------------------------------------------------------- disks

/// Mounted block devices, each once, without the boot partitions.
fn mounts(info: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in info.lines() {
        // … mount-point options … - fstype source super-options
        let Some((left, right)) = l.split_once(" - ") else { continue };
        let (Some(mount), mut right) = (left.split(' ').nth(4), right.split(' ')) else { continue };
        let (Some(fs), Some(source)) = (right.next(), right.next()) else { continue };
        let skip = ["/boot", "/efi", "/var/lib/docker", "/snap"].iter().any(|p| mount.starts_with(p));
        if !source.starts_with("/dev/") || source.starts_with("/dev/loop") || fs == "squashfs" || skip {
            continue;
        }
        let mount = mount.replace("\\040", " ");
        match out.iter_mut().find(|(s, _)| s == source) {
            Some((_, m)) if mount.len() < m.len() => *m = mount,
            Some(_) => {}
            None => out.push((source.to_owned(), mount)),
        }
    }
    out.sort_by_key(|(_, m)| m.len());
    out.truncate(3);
    out
}

fn disks(root: &Path) -> Value {
    let info = fs::read_to_string(root.join("proc/self/mountinfo")).unwrap_or_default();
    mounts(&info)
        .into_iter()
        .filter_map(|(source, mount)| {
            let (used, avail, total) = space(&mount)?;
            let drive = drive(root, &source);
            let temp = drive.as_ref().and_then(|d| {
                let h = dir(&d.join("device")).into_iter().find(|p| {
                    let n = name_of(p);
                    n.starts_with("hwmon") && n != "hwmon"
                })?;
                number(&h.join("temp1_input"))
            });
            Some(json!({
                "mount": mount,
                "model": drive.and_then(|d| text(&d.join("device/model"))),
                "used": used,
                "total": total,
                // Like df: of what the user can use.
                "pct": round1(pct(used as f64, (used + avail) as f64)),
                "temp": temp.map(|t| (t / 1000.0).round()),
            }))
        })
        .collect()
}

/// (used, free for the user, total) bytes.
fn space(mount: &str) -> Option<(u64, u64, u64)> {
    let path = std::ffi::CString::new(mount).ok()?;
    // SAFETY: plain query into a zeroed struct.
    let st = unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut st) != 0 {
            return None;
        }
        st
    };
    let b = st.f_frsize;
    (st.f_blocks > 0).then(|| ((st.f_blocks - st.f_bfree) * b, st.f_bavail * b, st.f_blocks * b))
}

/// The drive under a partition, a LUKS or an LVM volume: /sys/block/nvme0n1.
fn drive(root: &Path, source: &str) -> Option<PathBuf> {
    let dev = fs::canonicalize(root.join(source.trim_start_matches('/'))).ok()?;
    let mut block = fs::canonicalize(root.join("sys/class/block").join(name_of(&dev))).ok()?;
    while let Some(under) = dir(&block.join("slaves")).into_iter().next() {
        block = fs::canonicalize(under).ok()?;
    }
    if block.join("partition").exists() {
        block.pop();
    }
    Some(block)
}

// ---------------------------------------------------------------- GPUs

struct Gpu {
    /// Its PCI device in /sys.
    dev: PathBuf,
    name: String,
    nvidia: bool,
    /// Its driver is another one, or its tool is not installed: it can't say
    /// anything, and it is not asked again.
    mute: bool,
    quiet: Quiet,
    last: Reading,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reading {
    pct: Option<f64>,
    temp: Option<f64>,
    watts: Option<f64>,
    used: Option<u64>,
    total: Option<u64>,
}

/// Lets a GPU that can power off do it: after a few idle readings it is not
/// asked for a while. If by then it sleeps, nobody else was using it.
#[derive(Debug, Default)]
struct Quiet {
    idle: u8,
    until: Option<Instant>,
}

impl Quiet {
    const IDLE: u8 = 3;
    const REST: Duration = Duration::from_secs(20);

    fn may_ask(&mut self, now: Instant) -> bool {
        if self.until.is_some_and(|t| now < t) {
            return false;
        }
        self.until = None;
        true
    }

    /// Takes in a reading; true when it is time to let go.
    fn note(&mut self, busy: bool, now: Instant) -> bool {
        self.idle = if busy { 0 } else { self.idle + 1 };
        if self.idle < Self::IDLE {
            return false;
        }
        self.idle = 0;
        self.until = Some(now + Self::REST);
        true
    }
}

impl Gpu {
    /// The kernel may turn it off, and it isn't lighting a screen.
    fn can_sleep(&self) -> bool {
        text(&self.dev.join("power/control")).as_deref() == Some("auto")
            && !dir(&self.dev.join("drm"))
                .iter()
                .flat_map(|card| dir(card))
                .any(|out| text(&out.join("enabled")).as_deref() == Some("enabled"))
    }

    fn read(&mut self, smi: &mut Option<Smi>, now: Instant) -> Value {
        // Reading `power/*` never wakes a device; anything else may.
        let status = text(&self.dev.join("power/runtime_status"));
        let asleep = matches!(status.as_deref(), Some("suspended" | "suspending"));
        if asleep {
            self.last = Reading::default();
            self.quiet = Quiet::default();
            if self.nvidia {
                *smi = None;
            }
        } else if self.quiet.may_ask(now) {
            let new = if self.nvidia {
                if smi.is_none() {
                    *smi = Smi::start(name_of(&self.dev));
                    self.mute = smi.is_none();
                }
                // No tool: nothing to show. No answer yet: what there was.
                match smi {
                    Some(s) => s.read(),
                    None => Some(Reading::default()),
                }
            } else {
                Some(self.sysfs())
            };
            if let Some(r) = new {
                self.last = r;
                if self.can_sleep() && self.quiet.note(r.pct.is_some_and(|p| p > 0.0), now) && self.nvidia {
                    *smi = None;
                }
            }
        }
        let r = self.last;
        json!({"name": self.name, "asleep": asleep, "pct": r.pct, "temp": r.temp,
               "watts": r.watts, "used": r.used, "total": r.total})
    }

    fn sysfs(&self) -> Reading {
        let hwmon = dir(&self.dev.join("hwmon")).into_iter().next();
        let sensor = |n: &str| number(&hwmon.as_ref()?.join(n));
        let mem = |n: &str| number(&self.dev.join(n)).map(|v| v as u64);
        Reading {
            pct: number(&self.dev.join("gpu_busy_percent")),
            temp: sensor("temp1_input").map(|t| (t / 1000.0).round()),
            watts: sensor("power1_average").or_else(|| sensor("power1_input")).map(|w| round1(w / 1e6)),
            used: mem("mem_info_vram_used"),
            total: mem("mem_info_vram_total"),
        }
    }
}

/// The GPUs that say how busy they are: AMD in /sys, NVIDIA through its tool.
fn gpus(root: &Path, igpu: Option<&str>) -> Vec<Gpu> {
    let ids = std::cell::OnceCell::new();
    let mut out: Vec<Gpu> = dir(&root.join("sys/bus/pci/devices"))
        .into_iter()
        .filter(|d| text(&d.join("class")).is_some_and(|c| c.starts_with("0x03")))
        .filter_map(|dev| {
            let id = |n: &str| text(&dev.join(n)).map(|v| v.trim_start_matches("0x").to_owned());
            let vendor = id("vendor")?;
            let nvidia = vendor == "10de";
            if !nvidia && !(vendor == "1002" && dev.join("gpu_busy_percent").exists()) {
                return None;
            }
            // The one inside the processor never powers off.
            let inside = !nvidia && text(&dev.join("power/control")).as_deref() == Some("on");
            let name = igpu.filter(|_| inside).map(str::to_owned).or_else(|| {
                let ids = ids.get_or_init(|| fs::read_to_string(root.join("usr/share/hwdata/pci.ids")).unwrap_or_default());
                gpu_name(ids, &vendor, &id("device")?)
            });
            let name = name.unwrap_or_else(|| if nvidia { "NVIDIA".into() } else { "AMD".into() });
            Some(Gpu { dev, name, nvidia, mute: false, quiet: Quiet::default(), last: Reading::default() })
        })
        .collect();
    out.sort_by_key(|g| g.nvidia);
    out.truncate(2);
    out
}

/// "AD107M [GeForce RTX 4060 Max-Q / Mobile]" → "GeForce RTX 4060".
fn gpu_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let mut lines = ids.lines().skip_while(|l| !l.starts_with(vendor)).skip(1);
    let line = lines.by_ref().take_while(|l| l.starts_with('\t') || l.starts_with('#')).find(|l| {
        l.strip_prefix('\t').is_some_and(|l| l.starts_with(device))
    })?;
    let name = line.trim_start().get(device.len()..)?.trim();
    let name = name.split_once('[').map_or(name, |(_, n)| n.trim_end_matches(']'));
    let end = [" Max-Q", " Mobile", " Laptop", " /"].iter().filter_map(|s| name.find(s)).min().unwrap_or(name.len());
    Some(name[..end].to_owned())
}

// ---------------------------------------------------------------- nvidia-smi

/// NVIDIA's own tool, running only while its GPU is awake. Its library
/// (NVML) would do without a process, but it loads all of CUDA into this
/// one and never lets go: 20 MB and a thread for as long as the shell runs.
struct Smi {
    child: std::process::Child,
    /// A line per reading, and the start of the next one.
    out: std::process::ChildStdout,
    text: String,
    last: Option<Reading>,
    since: Instant,
}

impl Smi {
    const EVERY_MS: &str = "1000";

    fn start(bus: &str) -> Option<Self> {
        use std::os::fd::AsRawFd;
        use std::process::Stdio;
        let mut child = super::util::command("nvidia-smi")
            .arg(format!("--id={bus}"))
            .arg("--query-gpu=utilization.gpu,temperature.gpu,power.draw,memory.used,memory.total")
            .args(["--format=csv,noheader,nounits", "-lms", Self::EVERY_MS])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let out = child.stdout.take()?;
        // SAFETY: plain flag on a descriptor of ours.
        unsafe { libc::fcntl(out.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        Some(Smi { child, out, text: String::new(), last: None, since: Instant::now() })
    }

    /// The newest line so far. Waits (a little) only for the first one, the
    /// second time it is asked: the page is open and has a blank there.
    fn read(&mut self) -> Option<Reading> {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        if self.last.is_none() && self.since.elapsed() > FIRST / 2 {
            let mut fd = libc::pollfd { fd: self.out.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd.
            unsafe { libc::poll(&mut fd, 1, 300) };
        }
        let mut buf = [0u8; 1024];
        while let Ok(n @ 1..) = self.out.read(&mut buf) {
            self.text.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        if let Some((lines, rest)) = self.text.rsplit_once('\n') {
            self.last = Some(Self::parse(lines.lines().last().unwrap_or("")));
            self.text = rest.to_owned();
        }
        self.last
    }

    /// "37, 47, 10.86, 2992, 8151"; what it doesn't know is "[N/A]".
    fn parse(line: &str) -> Reading {
        let mut v = line.split(',').map(|v| v.trim().parse::<f64>().ok());
        let mut next = || v.next().flatten();
        let mib = |v: f64| (v * 1_048_576.0) as u64;
        Reading {
            pct: next(),
            temp: next().map(f64::round),
            watts: next().map(round1),
            used: next().map(mib),
            total: next().map(mib),
        }
    }
}

impl Drop for Smi {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row the page keeps is told of, however little it uses, and so is
    /// that it ended or that another one took its number.
    #[test]
    fn the_kept_processes_are_always_told_of() {
        let me = Proc::read(std::process::id() as i32, page_size()).unwrap();
        let (top, kept) = Machine::new(Path::new("/")).processes(Sort::Mem, &[(me.pid, me.start), (me.pid, me.start + 1)]);
        assert!(top.as_array().unwrap().len() <= PROCS);
        assert_eq!((&kept[0]["pid"], &kept[0]["gone"]), (&json!(me.pid), &Value::Null));
        assert!(kept[0]["mem"].as_u64().unwrap() > 0);
        assert_eq!(kept[1], json!({"pid": me.pid, "start": me.start + 1, "gone": true}));
    }

    #[test]
    fn processor_names_lose_the_filler_and_tell_the_gpu_inside() {
        let n = |s: &str| cpu_names(s);
        assert_eq!(n("AMD Ryzen 7 7840HS w/ Radeon 780M"), ("AMD Ryzen 7 7840HS".into(), Some("Radeon 780M".into())));
        assert_eq!(n("AMD Ryzen 7 5800H with Radeon Graphics"), ("AMD Ryzen 7 5800H".into(), None));
        assert_eq!(n("AMD Ryzen 9 7950X 16-Core Processor"), ("AMD Ryzen 9 7950X".into(), None));
        assert_eq!(n("Intel(R) Core(TM) i7-8650U CPU @ 1.90GHz"), ("Intel Core i7-8650U".into(), None));
    }

    #[test]
    fn gpu_names_come_from_the_pci_table() {
        let ids = "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t1900  HawkPoint1 [Radeon 760M / 780M Graphics]\n\
                   10de  NVIDIA Corporation\n\t28a0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n\t\t1043 0001  Sub\n\
                   \t28e0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n1100  Other\n\t28e1  No\n";
        assert_eq!(gpu_name(ids, "10de", "28e0").as_deref(), Some("GeForce RTX 4060"));
        assert_eq!(gpu_name(ids, "1002", "1900").as_deref(), Some("Radeon 760M"));
        assert_eq!(gpu_name(ids, "10de", "28e1"), None);
    }

    #[test]
    fn stat_lines_parse_even_with_odd_names() {
        let stat = "42 (Web (Co) x) S 1 42 42 0 -1 4194560 5 0 0 0 120 30 0 0 20 0 9 0 7777 1000 256 18446744073709551615";
        let p = Proc::parse(42, stat, 4096).unwrap();
        assert_eq!((p.name.as_str(), p.ticks, p.start, p.mem), ("Web (Co) x", 150, 7777, 256 * 4096));
        assert!(Proc::parse(1, "1 (x) S", 4096).is_none());
        let t = cpu_ticks("cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1 0 1 7 1 0 0 0 0 0\nintr 5\n");
        assert_eq!(t, [(80, 100), (8, 10)]);
        assert_eq!(memory("MemTotal:  1000 kB\nMemFree: 1 kB\nMemAvailable: 400 kB\n"), (600 * 1024, 1000 * 1024));
    }

    #[test]
    fn each_disk_shows_once_by_its_shortest_mount() {
        let info = "36 1 0:32 /@home /home rw - btrfs /dev/mapper/v-root rw\n\
                    22 1 0:32 /@ / rw shared:1 - btrfs /dev/mapper/v-root rw\n\
                    40 22 259:1 / /boot rw - vfat /dev/nvme0n1p1 rw\n\
                    41 22 0:5 / /proc rw - proc proc rw\n\
                    42 22 8:1 / /run/media/me/My\\040USB rw - ext4 /dev/sda1 rw\n";
        let m = mounts(info);
        assert_eq!(m, [("/dev/mapper/v-root".into(), "/".into()), ("/dev/sda1".into(), "/run/media/me/My USB".to_string())]);
    }

    #[test]
    fn readings_of_the_nvidia_tool() {
        let r = Smi::parse("37, 47.53, 10.86, 2992, 8151");
        assert_eq!((r.pct, r.temp, r.watts, r.used), (Some(37.0), Some(48.0), Some(10.9), Some(2992 << 20)));
        assert_eq!(Smi::parse("[N/A], 40, [N/A], 1, 2").pct, None);
        assert_eq!(Smi::parse(""), Reading::default());
    }

    #[test]
    fn an_idle_gpu_that_can_sleep_is_left_alone() {
        let t = Instant::now();
        let mut q = Quiet::default();
        assert!(q.may_ask(t));
        assert!(!q.note(false, t) && !q.note(false, t));
        // Work in between starts the count again.
        assert!(!q.note(true, t) && !q.note(false, t) && !q.note(false, t));
        assert!(q.note(false, t));
        assert!(!q.may_ask(t + Duration::from_secs(19)));
        assert!(q.may_ask(t + Duration::from_secs(21)));
    }

    /// A machine in a folder: a suspended GPU is never asked, not even read
    /// from /sys, and shows as asleep.
    #[test]
    fn a_suspended_gpu_is_not_touched() {
        let root = std::env::temp_dir().join(format!("nosbar-metrics-{}", std::process::id()));
        let dev = root.join("sys/bus/pci/devices/0000:01:00.0");
        fs::create_dir_all(dev.join("power")).unwrap();
        for (f, v) in [("class", "0x030000"), ("vendor", "0x1002"), ("device", "0x7480"), ("gpu_busy_percent", "55"),
            ("power/control", "auto"), ("power/runtime_status", "suspended")]
        {
            fs::write(dev.join(f), v).unwrap();
        }
        let mut list = gpus(&root, Some("Radeon 780M"));
        assert_eq!((list.len(), list[0].name.as_str()), (1, "AMD"));
        let (mut smi, now) = (None, Instant::now());
        let v = list[0].read(&mut smi, now);
        assert_eq!((&v["asleep"], &v["pct"]), (&json!(true), &Value::Null));
        fs::write(dev.join("power/runtime_status"), "active").unwrap();
        let v = list[0].read(&mut smi, now);
        assert_eq!((&v["asleep"], &v["pct"]), (&json!(false), &json!(55.0)));
        fs::remove_dir_all(&root).unwrap();
    }

    /// `NOSBAR_METRICS_BENCH=1 … -- --ignored --nocapture`: this machine.
    #[test]
    #[ignore = "reads this machine and prints it"]
    fn this_machine() {
        let mut m = Machine::new(Path::new("/"));
        for want in [
            Want { ms: 2100, sensors: false, procs: None },
            Want { ms: 2100, sensors: true, procs: None },
            Want { ms: 2100, sensors: false, procs: Some(Sort::Cpu) },
        ] {
            m.publish(&want);
            std::thread::sleep(Duration::from_millis(400));
            let cpu = || unsafe {
                let mut t: libc::timespec = std::mem::zeroed();
                libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t);
                t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
            };
            let (at, before) = (Instant::now(), cpu());
            for _ in 0..10 {
                m.publish(&want);
            }
            println!("{want:?}: {:.2} ms cpu, {:.2} ms wall", (cpu() - before) / 10.0, at.elapsed().as_secs_f64() * 100.0);
            println!("{}", crate::bus::last("metrics").unwrap());
        }
    }

    #[test]
    fn garbage_of_the_kernel() {
        let samples = [
            "cpu  1 2 3 4 5 6 7 8 9 10\ncpu0 1 2 3 4\nintr 1",
            "MemTotal: 32000000 kB\nMemAvailable: 100 kB\n",
            "42 (a (b) c) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24",
            "36 35 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n40 36 0:1 / /a\\040b rw - btrfs /dev/sda1 rw",
            "10de  NVIDIA Corporation\n\t28e0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n",
            "37, 47, 10.86, 2992, 8151",
        ];
        for sample in samples {
            for text in crate::garbage::texts_like(sample, 200) {
                cpu_ticks(&text);
                memory(&text);
                Proc::parse(1, &text, 4096);
                mounts(&text);
                cpu_names(&text);
                gpu_name(&text, "10de", "28e0");
                gpu_name(&text, "é", &text);
                Smi::parse(&text);
            }
        }
    }
}
