//! Ajustes → Pantalla: monitors (mode, refresh rate, scale, arrangement).
//!
//! Hyprland reads logical monitor geometry and applies session-only rules
//! through IPC. Keep X11 saved layouts separate from those rules.
//!
//! X11 state is read with RandR (x11rb) on this service's thread; changes go
//! through `xrandr`, which already computes the framebuffer size for scaled
//! and rearranged outputs. The display service forwards RandR events here
//! (`refresh`), so nothing is polled.
//!
//! On GNOME the compositor owns the layout: Mutter's D-Bus interface tells it
//! and takes it whole (`mutter`), keeps the confirmed one itself and applies
//! it on hotplug. Nothing saved here is ever applied there.
//!
//! Scale: X11 has one DPI (`Xft.dpi`, the bar's global scale `D`). A per-output
//! scale `s` is a RandR transform of `D / s`, like GNOME's fractional scaling
//! on X11: at `s == D` (1.6 on the laptop) the output is untouched and crisp;
//! a bigger `s` shows a smaller framebuffer stretched over the panel.
//!
//! Risky changes (mode, rate, scale) keep a snapshot and publish a countdown;
//! without `outputs confirm` within 10 s the snapshot is applied again.
//! Arrangement changes apply directly. Confirmed or arranged layouts are
//! offered for saving (`save_seq`). Several layouts are kept, one per set of
//! connected outputs (`display.outputs`, `|` between them).
//!
//! Hotplug (`hotplug_plan`): at startup and whenever the set of connected
//! outputs changes, the saved layout for that set is applied; an unknown
//! monitor is extended to the right with its preferred mode at scale 1 (at
//! scale D if it is on a PRIME sink, see `clamp_sinks`) and offered for
//! saving. A disconnected output that still holds a CRTC is
//! turned off, and one connected output always stays primary (the laptop's
//! panel unless the layout says otherwise). The bar follows the primary.
//!
//! An external monitor that disappears is given `UNPLUG_WAIT` before any of
//! that happens (`vanished`): some drop their hotplug line for a few seconds
//! while they wake up (one monitor does it ~10 s into the session, for ~9 s),
//! and turning the output off moves its workspaces to the laptop and back.

mod hypr;
mod mutter;

use crate::settings::tr;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};

pub const SCALES: &[f64] = &[1.0, 1.25, 1.5, 1.6, 2.0];
/// A DPI scale or transform this close (relative) to a preset / to 1.0 is
/// taken as exactly that: `Xft.dpi: 154` is 1.6042, not a reason for a
/// blurry 1.0026 transform on the laptop's panel.
const SNAP: f64 = 0.01;
/// How long an external monitor may be gone before it counts as unplugged.
const UNPLUG_WAIT: Duration = Duration::from_secs(15);
pub const CONFIRM_SECS: u64 = 10;
/// How long Hyprland gets to show a monitor rule it answered for, read
/// every `SHOW_POLL`.
const SHOW_WAIT: Duration = Duration::from_millis(1500);
const SHOW_POLL: Duration = Duration::from_millis(50);


#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub id: u32,
    pub name: String,
    pub w: u16,
    pub h: u16,
    pub rate: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Output {
    pub name: String,
    pub primary: bool,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    /// CRTC size (after the transform: what the framebuffer holds).
    pub w: u32,
    pub h: u32,
    pub mode: Option<u32>,
    /// Transform factor (1.0 = none).
    pub transform: f64,
    pub modes: Vec<Mode>,
    pub preferred: Option<u32>,
    /// Rotated a quarter turn (Hyprland's transform 1, 3, 5, 7; a RandR
    /// CRTC at 90° or 270°): its modes are landscape, its place in the
    /// layout is not.
    pub turned: bool,
    /// GNOME and Hyprland: the transform (quarter turns; +4 mirrored).
    pub rotation: u32,
    /// Hyprland: the output it shows the same as.
    pub mirror: String,
    /// GNOME: the scale Mutter would pick and the ones it takes, for each
    /// of `modes`. Empty elsewhere.
    pub scales: Vec<(f64, Vec<f64>)>,
}

impl Output {
    pub fn current(&self) -> Option<&Mode> {
        self.modes.iter().find(|m| Some(m.id) == self.mode)
    }

    fn config(&self, dpi: f64) -> Option<OutCfg> {
        let m = self.current()?;
        Some(OutCfg {
            name: self.name.clone(),
            w: m.w,
            h: m.h,
            rate: m.rate,
            scale: user_scale(dpi, self.transform),
            x: self.x,
            y: self.y,
            primary: self.primary,
            turned: self.turned,
            rotation: self.rotation,
            // By name: two modes of one size and refresh are told apart.
            mode: Some(m.name.clone()),
        })
    }

    /// Mode for a monitor that has none yet: the preferred one, else the
    /// largest (and fastest of those).
    fn best_mode(&self) -> Option<&Mode> {
        self.preferred
            .and_then(|p| self.modes.iter().find(|m| m.id == p))
            .or_else(|| {
                self.modes.iter().max_by(|a, b| {
                    (u32::from(a.w) * u32::from(a.h))
                        .cmp(&(u32::from(b.w) * u32::from(b.h)))
                        .then(a.rate.total_cmp(&b.rate))
                })
            })
    }
}

/// The laptop's own panel (names change with the MUX, the prefix doesn't).
pub fn is_internal(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p))
}

/// What `xrandr` is asked to set for one output.
#[derive(Clone, Debug, PartialEq)]
pub struct OutCfg {
    pub name: String,
    pub w: u16,
    pub h: u16,
    pub rate: f64,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
    /// See `Output::turned` (not kept in layout strings: the compositor
    /// keeps the rotation itself; `current` reads it from the state).
    pub turned: bool,
    /// See `Output::rotation` (`+rN` in layout strings when it isn't 0).
    pub rotation: u32,
    /// RandR name of the mode (the Pantalla menu's row). `None`: the one
    /// named `WxH`, or the output's mode of that size (`name_modes`).
    pub mode: Option<String>,
}

impl OutCfg {
    /// Framebuffer size of this output at `dpi`, as it sits in the layout
    /// (sides swapped when it's rotated a quarter turn), the way the server
    /// sizes it: RandR rounds a fractional CRTC up (`x_size`), Hyprland's
    /// scales give whole sizes.
    fn logical(&self, dpi: f64) -> (u32, u32) {
        let t = transform_for(dpi, self.scale);
        let (w, h) = if self.turned { (self.h, self.w) } else { (self.w, self.h) };
        if crate::session::is_wayland() {
            ((f64::from(w) * t).round() as u32, (f64::from(h) * t).round() as u32)
        } else {
            (x_size(w, t), x_size(h, t))
        }
    }
}

/// A side of `px` under RandR transform `t` as X sizes the CRTC: xrandr
/// sends `scale_arg`'s 4 decimals in 16.16 fixed point (truncated) and the
/// server takes the bounds of the transformed mode, rounded up
/// (`pixman_f_transform_bounds`): 1024 at 0.8 is 820, not 819.
pub fn x_size(px: u16, t: f64) -> u32 {
    if (t - 1.0).abs() < SNAP {
        return u32::from(px);
    }
    let sent: f64 = format!("{t:.4}").parse().unwrap_or(t);
    let fixed = (sent * 65536.0).trunc() / 65536.0;
    (f64::from(px) * fixed).ceil() as u32
}

/// The scale Hyprland takes for a `w`×`h` mode when asked for `s`: `s` if
/// the logical size comes out whole, else the nearest step of 1/120 that
/// gives one, the larger first ("Invalid scale passed to monitor …, using
/// suggested scale": 1024×768 at 1.5 is 1.6, at 1.25 is 1.33).
pub fn hypr_scale(w: u16, h: u16, s: f64) -> f64 {
    let whole = |v: f64| (v - v.round()).abs() < 1e-6;
    if s > 0.0 && whole(f64::from(w) / s) && whole(f64::from(h) / s) {
        return s;
    }
    let (w120, h120) = (i64::from(w) * 120, i64::from(h) * 120);
    let clean = |k: i64| k > 0 && w120 % k == 0 && h120 % k == 0;
    let k = (s * 120.0).round() as i64;
    if clean(k) {
        return k as f64 / 120.0;
    }
    (1..90)
        .flat_map(|i| [k + i, k - i])
        .find(|k| clean(*k))
        .map_or(s, |k| k as f64 / 120.0)
}

/// The scales Ajustes offers for a `w`×`h` mode on Hyprland: each preset as
/// Hyprland would take it, once.
pub fn hypr_scales(w: u16, h: u16) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for s in SCALES.iter().map(|s| hypr_scale(w, h, *s)) {
        if !out.iter().any(|o| (o - s).abs() < 1e-6) {
            out.push(s);
        }
    }
    out
}

// ---------------------------------------------------------------- pure helpers

/// Refresh rate of a RandR mode, like xrandr prints it.
pub fn mode_rate(m: &randr::ModeInfo) -> f64 {
    let mut vtotal = f64::from(m.vtotal);
    if m.mode_flags.contains(randr::ModeFlag::DOUBLE_SCAN) {
        vtotal *= 2.0;
    }
    if m.mode_flags.contains(randr::ModeFlag::INTERLACE) {
        vtotal /= 2.0;
    }
    let total = f64::from(m.htotal) * vtotal;
    if total <= 0.0 {
        return 0.0;
    }
    f64::from(m.dot_clock) / total
}

/// The global scale used for transforms: `Xft.dpi / 96` rounded to the
/// nearest preset when it is within 1 % (154/96 = 1.6042 → 1.6). The bar's
/// own pixel scale (`ui::scale`) is not touched: it must match i3.
pub fn snap_dpi(dpi: f64) -> f64 {
    SCALES
        .iter()
        .copied()
        .find(|p| ((p - dpi) / p).abs() < SNAP)
        .unwrap_or(dpi)
}

/// RandR transform factor for a user scale: `D / s`.
pub fn transform_for(dpi: f64, scale: f64) -> f64 {
    if scale <= 0.0 || !scale.is_finite() {
        return 1.0;
    }
    let t = dpi / scale;
    if (t - 1.0).abs() < SNAP {
        1.0
    } else {
        t
    }
}

/// User scale shown for a transform; snapped to a preset when close.
pub fn user_scale(dpi: f64, transform: f64) -> f64 {
    let t = if transform > 0.0 && transform.is_finite() { transform } else { 1.0 };
    let s = dpi / t;
    // Hyprland's scales are steps of 1/120 (1.3333334 is 160/120): kept
    // exact, or 1.33 would place a neighbour 2 px off.
    let step = (s * 120.0).round();
    SCALES.iter().copied().find(|p| (p - s).abs() < 0.02).unwrap_or(if (s * 120.0 - step).abs() < 0.01 {
        step / 120.0
    } else {
        (s * 100.0).round() / 100.0
    })
}

/// `--scale` value for xrandr.
fn scale_arg(t: f64) -> String {
    if (t - 1.0).abs() < SNAP {
        "1x1".into()
    } else {
        format!("{t:.4}x{t:.4}")
    }
}

pub fn xrandr_args(cfgs: &[OutCfg], dpi: f64) -> Vec<String> {
    let mut args = Vec::new();
    for c in cfgs {
        args.extend([
            "--output".to_string(),
            c.name.clone(),
            "--mode".into(),
            c.mode.clone().unwrap_or_else(|| format!("{}x{}", c.w, c.h)),
            "--rate".into(),
            format!("{:.2}", c.rate),
            "--scale".into(),
            scale_arg(transform_for(dpi, c.scale)),
            "--pos".into(),
            format!("{}x{}", c.x, c.y),
        ]);
        if c.primary {
            args.push("--primary".into());
        }
    }
    // Exactly this primary: none when none of them is (a snapshot of a
    // session without one goes back to that).
    if !cfgs.is_empty() && !cfgs.iter().any(|c| c.primary) {
        args.push("--noprimary".into());
    }
    args
}

/// Give `--mode` a name RandR knows: a size whose mode is not called `WxH`
/// (a custom or driver-named mode) gets the name of the output's mode of
/// that size with the nearest refresh. `WxH` stays as it was, unless two
/// modes share that name and refresh (a laptop panel's EDID mode and the
/// generic one Xorg adds): then the preferred one goes by its id, because
/// the panel can stay black on the other and xrandr may pick either.
pub fn name_modes(cfgs: &mut [OutCfg], outs: &[Output]) {
    for c in cfgs.iter_mut() {
        let Some(o) = outs.iter().find(|o| o.name == c.name) else { continue };
        let name = c.mode.clone().unwrap_or_else(|| format!("{}x{}", c.w, c.h));
        let sized = || o.modes.iter().filter(|m| (m.w, m.h) == (c.w, c.h));
        let twins = || sized().filter(|m| m.name == name && (m.rate - c.rate).abs() < 0.05);
        if twins().count() > 1 {
            if let Some(m) = twins().find(|m| Some(m.id) == o.preferred) {
                c.mode = Some(format!("{:#x}", m.id));
                continue;
            }
        }
        if c.mode.is_some() || sized().any(|m| m.name == name) {
            continue;
        }
        c.mode = sized()
            .min_by(|a, b| (a.rate - c.rate).abs().total_cmp(&(b.rate - c.rate).abs()))
            .map(|m| m.name.clone());
    }
}

/// The outputs show `want` (a read after applying it): the mode (by name
/// when it has one) and refresh, the scale and the position.
pub fn shows(want: &[OutCfg], outs: &[Output], dpi: f64) -> bool {
    want.iter().all(|c| {
        outs.iter().any(|o| {
            o.name == c.name
                && o.enabled
                && o.current().is_some_and(|m| {
                    (m.w, m.h) == (c.w, c.h)
                        && c.mode.as_ref().is_none_or(|n| *n == m.name)
                        && (m.rate - c.rate).abs() < 0.05
                })
                && (user_scale(dpi, o.transform) - c.scale).abs() < 0.02
                && (o.x - c.x).abs() <= 1
                && (o.y - c.y).abs() <= 1
                && (crate::session::is_gnome() || o.rotation == c.rotation)
        })
    })
}

/// RandR's primary is the one `want` marks, or none when it marks none
/// (X11 only: Hyprland has no primary).
pub fn primary_matches(want: &[OutCfg], outs: &[Output]) -> bool {
    want.iter().find(|c| c.primary).map(|c| c.name.as_str()) == outs.iter().find(|o| o.primary).map(|o| o.name.as_str())
}

/// `eDP-1=2560x1600@240.00*1.6+0+0+p;HDMI-A-1=...`, sorted by name. The
/// trailing `+p` marks the primary output (older strings don't have it).
pub fn format_layout(cfgs: &[OutCfg]) -> String {
    let mut v: Vec<_> = cfgs
        .iter()
        .map(|c| {
            format!(
                "{}={}x{}@{:.2}*{}+{}+{}{}{}",
                c.name,
                c.w,
                c.h,
                c.rate,
                c.scale,
                c.x,
                c.y,
                if c.primary { "+p" } else { "" },
                if c.rotation > 0 { format!("+r{}", c.rotation) } else { String::new() }
            )
        })
        .collect();
    v.sort();
    v.join(";")
}

/// The revert snapshot on disk: its layout, then `OUTPUT=MODE` for each
/// output whose RandR mode name is known (`format_layout` has no names).
fn format_pending(cfgs: &[OutCfg]) -> String {
    let mut text = format_layout(cfgs);
    for c in cfgs {
        if let Some(m) = c.mode.as_ref().filter(|m| !m.contains('\n')) {
            text.push_str(&format!("\n{}={m}", c.name));
        }
    }
    text
}

/// `format_pending` read back; a marker from before the names is its
/// layout alone.
fn parse_pending(text: &str) -> Option<Vec<OutCfg>> {
    let mut lines = text.lines();
    let mut cfgs = parse_layout(lines.next()?)?;
    for (name, mode) in lines.filter_map(|l| l.split_once('=')) {
        if let Some(c) = cfgs.iter_mut().find(|c| c.name == name) {
            c.mode = Some(mode.to_string());
        }
    }
    Some(cfgs)
}

/// Every saved layout (`display.outputs`): `layout|layout|...`. A bad one is
/// skipped; an old single-layout string is a store of one.
pub fn parse_store(s: &str) -> Vec<Vec<OutCfg>> {
    s.split('|').filter_map(parse_layout).collect()
}

pub fn format_store(store: &[Vec<OutCfg>]) -> String {
    store.iter().map(|l| format_layout(l)).collect::<Vec<_>>().join("|")
}

/// Most saved layouts kept (the oldest goes first).
const STORE_MAX: usize = 8;

fn names(cfgs: &[OutCfg]) -> Vec<&str> {
    let mut v: Vec<&str> = cfgs.iter().map(|c| c.name.as_str()).collect();
    v.sort_unstable();
    v
}

/// `layout` replaces the saved one for the same outputs, or is added.
pub fn merge_store(store: &[Vec<OutCfg>], layout: &[OutCfg]) -> Vec<Vec<OutCfg>> {
    if layout.is_empty() {
        return store.to_vec();
    }
    let mut out: Vec<Vec<OutCfg>> = store
        .iter()
        .filter(|l| names(l) != names(layout))
        .cloned()
        .collect();
    out.push(layout.to_vec());
    let extra = out.len().saturating_sub(STORE_MAX);
    out.drain(..extra);
    out
}

pub fn parse_layout(s: &str) -> Option<Vec<OutCfg>> {
    let mut out = Vec::new();
    for part in s.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, rest) = part.split_once('=')?;
        let (res, rest) = rest.split_once('@')?;
        let (w, h) = res.split_once('x')?;
        let (rate, rest) = rest.split_once('*')?;
        let mut it = rest.split('+');
        let scale = it.next()?;
        let x = it.next()?;
        let y = it.next()?;
        let (mut primary, mut rotation) = (false, 0);
        for flag in it {
            match flag.strip_prefix('r').map(str::parse::<u32>) {
                _ if flag == "p" && !primary => primary = true,
                Some(Ok(r)) if r < 8 => rotation = r,
                _ => return None,
            }
        }
        if name.is_empty() {
            return None;
        }
        let c = OutCfg {
            name: name.to_string(),
            w: w.parse().ok()?,
            h: h.parse().ok()?,
            rate: rate.parse().ok()?,
            scale: scale.parse().ok()?,
            x: x.parse().ok()?,
            y: y.parse().ok()?,
            primary,
            turned: rotation % 2 == 1,
            rotation,
            mode: None,
        };
        if c.w == 0 || c.h == 0 || !(0.5..=4.0).contains(&c.scale) || !c.rate.is_finite() {
            return None;
        }
        out.push(c);
    }
    (!out.is_empty()).then_some(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// Shift everything so the top-left corner is 0,0 (xrandr needs no negatives).
pub fn normalize(rects: &mut [Rect]) {
    let (Some(minx), Some(miny)) = (
        rects.iter().map(|r| r.x).min(),
        rects.iter().map(|r| r.y).min(),
    ) else {
        return;
    };
    for r in rects {
        r.x -= minx;
        r.y -= miny;
    }
}

/// After output `i` changed size from `old` to `rects[i]`, move the outputs
/// that touched its right or bottom edge so they keep touching it, and the
/// ones that touched those in turn (a row A–B–C moves B and C together):
/// the chains come from the layout before the change.
pub fn reflow(rects: &mut [Rect], i: usize, old: Rect) {
    let new = rects[i];
    let mut before = rects.to_vec();
    before[i] = old;
    let dx = (new.x + new.w) - (old.x + old.w);
    let dy = (new.y + new.h) - (old.y + old.h);
    for (j, r) in rects.iter_mut().enumerate() {
        if j == i {
            continue;
        }
        if chained(&before, i, j, true) {
            r.x = before[j].x + dx;
        }
        if chained(&before, i, j, false) {
            r.y = before[j].y + dy;
        }
    }
    normalize(rects);
}

/// `j` is attached to the right of `i` (`across`; else below it),
/// directly or through other outputs that are: it starts where the other
/// one ends and the two share a stretch of that edge. One further down a
/// staggered layout with the same x is not attached.
fn chained(rects: &[Rect], i: usize, j: usize, across: bool) -> bool {
    let attached = |a: &Rect, b: &Rect| {
        if across {
            b.x == a.x + a.w && b.y < a.y + a.h && a.y < b.y + b.h
        } else {
            b.y == a.y + a.h && b.x < a.x + a.w && a.x < b.x + b.w
        }
    };
    let mut seen = vec![false; rects.len()];
    seen[i] = true;
    let mut todo = vec![i];
    while let Some(k) = todo.pop() {
        for (n, r) in rects.iter().enumerate() {
            if !seen[n] && attached(&rects[k], r) {
                if n == j {
                    return true;
                }
                seen[n] = true;
                todo.push(n);
            }
        }
    }
    false
}

/// Place the dragged output `i` (dropped at its current x/y) against the
/// nearest free edge of another output, so no output floats apart or overlaps.
pub fn snap(rects: &mut [Rect], i: usize) {
    if rects.len() < 2 {
        if let Some(r) = rects.get_mut(i) {
            r.x = 0;
            r.y = 0;
        }
        return;
    }
    let me = rects[i];
    let mut best: Option<(i64, i32, i32)> = None;
    for (j, o) in rects.iter().enumerate() {
        if j == i {
            continue;
        }
        let clamp_y = me.y.min(o.y + o.h - 1).max(o.y - me.h + 1);
        let clamp_x = me.x.min(o.x + o.w - 1).max(o.x - me.w + 1);
        // Snap the cross axis to the other output's start edge when near.
        let near = |v: i32, edge: i32, size: i32| if (v - edge).abs() * 10 < size { edge } else { v };
        let cands = [
            (o.x + o.w, near(clamp_y, o.y, o.h)),
            (o.x - me.w, near(clamp_y, o.y, o.h)),
            (near(clamp_x, o.x, o.w), o.y + o.h),
            (near(clamp_x, o.x, o.w), o.y - me.h),
        ];
        for (x, y) in cands {
            let cand = Rect { x, y, ..me };
            if rects
                .iter()
                .enumerate()
                .any(|(k, r)| k != i && cand.overlaps(r))
            {
                continue;
            }
            let d = i64::from(x - me.x).pow(2) + i64::from(y - me.y).pow(2);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, x, y));
            }
        }
    }
    if let Some((_, x, y)) = best {
        rects[i].x = x;
        rects[i].y = y;
    }
    normalize(rects);
}

// ---------------------------------------------------------------- RandR read

pub fn read(conn: &impl Connection, root: u32) -> Option<Vec<Output>> {
    read_all(conn, root).map(|(outs, _)| outs)
}

/// A CRTC turned 90° or 270° (reflections aside) stands on its side.
pub fn quarter_turn(rotation: randr::Rotation) -> bool {
    rotation.intersects(randr::Rotation::ROTATE90 | randr::Rotation::ROTATE270)
}

/// Connected outputs, plus the names of disconnected ones that still hold a
/// CRTC (X leaves an unplugged monitor "on": a ghost screen).
pub fn read_all(conn: &impl Connection, root: u32) -> Option<(Vec<Output>, Vec<String>)> {
    let res = conn
        .randr_get_screen_resources_current(root)
        .ok()?
        .reply()
        .ok()?;
    let primary = conn
        .randr_get_output_primary(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output)
        .unwrap_or(0);
    let mut offset = 0usize;
    let mut all = std::collections::HashMap::new();
    for m in &res.modes {
        let len = usize::from(m.name_len);
        let name = String::from_utf8_lossy(res.names.get(offset..offset + len)?).into_owned();
        offset += len;
        all.insert(
            m.id,
            Mode {
                id: m.id,
                name,
                w: m.width,
                h: m.height,
                rate: mode_rate(m),
            },
        );
    }
    let mut outs = Vec::new();
    let mut ghosts = Vec::new();
    for &id in &res.outputs {
        let Ok(info) = conn
            .randr_get_output_info(id, res.config_timestamp)
            .ok()?
            .reply()
        else {
            continue;
        };
        if info.connection != randr::Connection::CONNECTED {
            if info.crtc != 0 && info.connection == randr::Connection::DISCONNECTED {
                ghosts.push(String::from_utf8_lossy(&info.name).into_owned());
            }
            continue;
        }
        let mut o = Output {
            name: String::from_utf8_lossy(&info.name).into_owned(),
            primary: id == primary,
            transform: 1.0,
            modes: info.modes.iter().filter_map(|m| all.get(m).cloned()).collect(),
            preferred: info
                .modes
                .iter()
                .take(usize::from(info.num_preferred))
                .next()
                .copied(),
            ..Default::default()
        };
        if info.crtc != 0 {
            if let Ok(c) = conn
                .randr_get_crtc_info(info.crtc, res.config_timestamp)
                .ok()?
                .reply()
            {
                if c.mode != 0 {
                    o.enabled = true;
                    o.x = i32::from(c.x);
                    o.y = i32::from(c.y);
                    o.w = u32::from(c.width);
                    o.h = u32::from(c.height);
                    o.mode = Some(c.mode);
                    o.turned = quarter_turn(c.rotation);
                }
            }
            if let Some(t) = conn
                .randr_get_crtc_transform(info.crtc)
                .ok()
                .and_then(|c| c.reply().ok())
            {
                let sx = f64::from(t.current_transform.matrix11) / 65536.0;
                if sx > 0.0 {
                    o.transform = sx;
                }
            }
        }
        outs.push(o);
    }
    Some((outs, ghosts))
}

// ---------------------------------------------------------------- PRIME sinks

/// One RandR provider (a GPU) and the outputs wired to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provider {
    pub name: String,
    /// Can scan out a buffer rendered by another GPU (`SinkOutput`).
    pub sink_output: bool,
    pub outputs: Vec<String>,
}

/// Outputs shown through a PRIME sink (reverse PRIME: the monitor hangs off
/// a GPU that isn't the one X renders on, like an HDMI output on the discrete
/// GPU in hybrid mode). RandR lists the X screen's own provider first and then the
/// secondary GPU screens (`ProcRRGetProviders` in xserver's rrprovider.c).
/// A CRTC transform (`--scale`) on these outputs gets cropped instead of
/// scaled: the shared pixmap is mode-sized and the copy into it only knows
/// rotation (`rrSetupPixmapSharing`, `PixmapStartDirtyTracking`; xserver
/// MR !567 is still open). `clamp_sinks` keeps these outputs at scale D.
pub fn prime_sink_outputs(providers: &[Provider]) -> Vec<String> {
    providers
        .iter()
        .skip(1)
        .filter(|p| p.sink_output)
        .flat_map(|p| p.outputs.iter().cloned())
        .collect()
}

/// RandR providers in protocol order, with output names.
pub fn read_providers(conn: &impl Connection, root: u32) -> Option<Vec<Provider>> {
    let list = conn.randr_get_providers(root).ok()?.reply().ok()?;
    let mut out = Vec::new();
    for &id in &list.providers {
        let Ok(info) = conn.randr_get_provider_info(id, list.timestamp).ok()?.reply() else {
            continue;
        };
        let outputs = info
            .outputs
            .iter()
            .filter_map(|&o| {
                let r = conn.randr_get_output_info(o, 0).ok()?.reply().ok()?;
                Some(String::from_utf8_lossy(&r.name).into_owned())
            })
            .collect();
        out.push(Provider {
            name: String::from_utf8_lossy(&info.name).into_owned(),
            sink_output: info.capabilities.contains(randr::ProviderCapability::SINK_OUTPUT),
            outputs,
        });
    }
    Some(out)
}

// ---------------------------------------------------------------- hotplug

/// What to do after RandR changed (pure, see `hotplug_plan`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Disconnected outputs to turn off (`--off`).
    pub off: Vec<String>,
    /// Layout to apply to the connected outputs.
    pub apply: Option<Vec<OutCfg>>,
    /// Offer the applied layout for saving (an unknown monitor, or a saved
    /// layout that had to be tidied).
    pub save: bool,
}

/// The saved layout for exactly the connected outputs, if its modes exist.
pub fn match_layout(outs: &[Output], store: &[Vec<OutCfg>]) -> Option<Vec<OutCfg>> {
    let mut connected: Vec<&str> = outs.iter().map(|o| o.name.as_str()).collect();
    connected.sort_unstable();
    store
        .iter()
        .rev()
        .find(|l| {
            names(l) == connected
                && l.iter().all(|c| {
                    outs.iter().any(|o| {
                        o.name == c.name
                            && o.modes
                                .iter()
                                .any(|m| (m.w, m.h) == (c.w, c.h) && (m.rate - c.rate).abs() < 0.05)
                    })
                })
        })
        .cloned()
}

/// Exactly one primary: the one already marked, else the laptop's panel,
/// else the first.
pub fn ensure_primary(cfgs: &mut [OutCfg]) {
    let keep = cfgs
        .iter()
        .position(|c| c.primary)
        .or_else(|| cfgs.iter().position(|c| is_internal(&c.name)))
        .unwrap_or(0);
    for (i, c) in cfgs.iter_mut().enumerate() {
        c.primary = i == keep;
    }
}

/// Close seams of up to 1 % between outputs (left from a framebuffer that
/// was a few px too big, like 2567 for a 2560 panel) and move the whole
/// layout to 0,0. Bigger gaps are the user's arrangement and stay.
pub fn tidy(cfgs: &mut [OutCfg], dpi: f64) {
    let mut r = rects(cfgs, dpi);
    let close = |gap: i32, size: i32| gap != 0 && gap.abs() * 100 <= size;
    for i in 0..r.len() {
        for j in 0..r.len() {
            if i == j {
                continue;
            }
            let (a, b) = (r[i], r[j]);
            let side = a.y < b.y + b.h && b.y < a.y + a.h;
            let stacked = a.x < b.x + b.w && b.x < a.x + a.w;
            if side && b.x > a.x && close(b.x - (a.x + a.w), a.w) {
                r[j].x = a.x + a.w;
            } else if stacked && b.y > a.y && close(b.y - (a.y + a.h), a.h) {
                r[j].y = a.y + a.h;
            }
        }
    }
    normalize(&mut r);
    for (c, r) in cfgs.iter_mut().zip(&r) {
        c.x = r.x;
        c.y = r.y;
    }
}

/// An enabled output whose transform is near, but not exactly, what its
/// scale asks for (1.0025 instead of 1 after an unrounded DPI).
pub fn needs_fix(outs: &[Output], dpi: f64) -> bool {
    outs.iter().filter(|o| o.enabled).any(|o| {
        let want = transform_for(dpi, user_scale(dpi, o.transform));
        (o.transform - want).abs() > 5e-4
    })
}

/// Unknown monitors (connected, not enabled) go right of the rightmost
/// output, top-aligned with it, at their preferred mode and scale 1
/// (`hotplug_plan` then puts PRIME sinks at D).
pub fn extend(outs: &[Output], mut cfgs: Vec<OutCfg>, dpi: f64) -> Vec<OutCfg> {
    let r = rects(&cfgs, dpi);
    let (mut x, y) = r
        .iter()
        .max_by_key(|r| r.x + r.w)
        .map_or((0, 0), |r| (r.x + r.w, r.y));
    for o in outs.iter().filter(|o| !o.enabled) {
        let Some(m) = o.best_mode() else { continue };
        let c = OutCfg {
            name: o.name.clone(),
            w: m.w,
            h: m.h,
            rate: m.rate,
            scale: 1.0,
            x,
            y,
            primary: false,
            turned: false,
            rotation: 0,
            mode: None,
        };
        x += c.logical(dpi).0 as i32;
        cfgs.push(c);
    }
    cfgs
}

/// Outputs on a PRIME sink only take the global scale D (no transform):
/// any other scale is cropped by the X server (`prime_sink_outputs`). Their
/// neighbours on the right/below stay attached (`reflow`). True if
/// something changed.
pub fn clamp_sinks(cfgs: &mut [OutCfg], sinks: &[String], dpi: f64) -> bool {
    let mut changed = false;
    for i in 0..cfgs.len() {
        if !sinks.contains(&cfgs[i].name) || (cfgs[i].scale - dpi).abs() < 1e-9 {
            continue;
        }
        let old = rects(cfgs, dpi)[i];
        cfgs[i].scale = dpi;
        let mut r = rects(cfgs, dpi);
        reflow(&mut r, i, old);
        for (c, r) in cfgs.iter_mut().zip(&r) {
            c.x = r.x;
            c.y = r.y;
        }
        changed = true;
    }
    changed
}

/// External outputs connected at the last hotplug check that aren't now
/// (`prev` None: the first check, nothing vanished).
pub fn vanished(prev: Option<&[String]>, now: &[String]) -> Vec<String> {
    prev.unwrap_or_default()
        .iter()
        .filter(|n| !is_internal(n) && !now.contains(n))
        .cloned()
        .collect()
}

/// Decide what follows a RandR change. `changed`: the set of connected
/// outputs is new (or this is the first look at startup); otherwise only
/// ghosts are turned off, a lost primary is replaced and a PRIME sink with
/// another scale is put back at D (`sinks`, see `clamp_sinks`).
pub fn hotplug_plan(
    outs: &[Output],
    ghosts: &[String],
    store: &[Vec<OutCfg>],
    sinks: &[String],
    dpi: f64,
    changed: bool,
) -> Plan {
    let mut plan = Plan { off: ghosts.to_vec(), ..Plan::default() };
    let current: Vec<OutCfg> = outs.iter().filter(|o| o.enabled).filter_map(|o| o.config(dpi)).collect();
    if !changed {
        let mut cfgs = current.clone();
        let sink_fixed = clamp_sinks(&mut cfgs, sinks, dpi);
        if !cfgs.is_empty() && (sink_fixed || !cfgs.iter().any(|c| c.primary)) {
            ensure_primary(&mut cfgs);
            plan.apply = Some(cfgs);
        }
        return plan;
    }
    let saved = match_layout(outs, store);
    let mut target = match &saved {
        Some(l) => l.clone(),
        None => extend(outs, current.clone(), dpi),
    };
    if target.is_empty() {
        return plan;
    }
    ensure_primary(&mut target);
    clamp_sinks(&mut target, sinks, dpi);
    tidy(&mut target, dpi);
    // A saved layout with another scale on a sink is saved again with D.
    let fmt = format_layout(&target);
    if fmt != format_layout(&current) || needs_fix(outs, dpi) {
        plan.apply = Some(target.clone());
    }
    plan.save = match &saved {
        Some(l) => format_layout(l) != fmt,
        None => target.len() > current.len(),
    };
    plan
}

// ---------------------------------------------------------------- service

/// Where `Cmd::Apply` reports whether the change took (read back after
/// `xrandr`/IPC said yes).
type Reply = Sender<Result<(), String>>;

enum Cmd {
    Refresh,
    Apply(Vec<OutCfg>, bool, Option<Reply>),
    Disable(String),
    /// GNOME: a change planned from the monitors as they are now.
    Plan(mutter::Ask),
    /// Hyprland: turn one on, or all of them the same (or not any more).
    /// Nothing that is on goes off, so there is no countdown.
    On(String),
    Mirror(bool),
    Confirm,
    Revert,
    Saved(String),
    /// Exit hook: revert an unconfirmed change, then stop.
    Shutdown(Sender<()>),
}

static TX: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();
static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

fn send(c: Cmd) -> Result<(), String> {
    let tx = TX.get().ok_or("outputs: service not running")?;
    tx.lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(c)
        .map_err(|_| "outputs: service stopped".to_string())
}

/// The service runs (i3 and Hyprland): changes go through it.
pub fn running() -> bool {
    TX.get().is_some()
}

/// Called by the display service on RandR events.
pub fn refresh() {
    let _ = send(Cmd::Refresh);
}

/// The saved layouts (`display.outputs`); from then on the one for the
/// connected outputs is applied at startup and on hotplug (not in a VM:
/// vm-resolution owns the mode).
pub fn set_saved(layout: String) {
    if !crate::session::is_wayland() {
        let _ = send(Cmd::Saved(layout));
    }
}

/// Exit hook (SIGTERM...): an unconfirmed mode/scale doesn't outlive the bar.
pub fn revert_now() {
    let (tx, rx) = channel();
    if send(Cmd::Shutdown(tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

/// The snapshot of an unconfirmed change, kept on disk while the countdown
/// runs so a crash or SIGKILL still reverts it on the next start. It goes
/// only once a read shows the snapshot back (or the change is confirmed).
/// One per display server (`session`): the next session of the same user
/// (another X server, a new Hyprland) never reverts to, or deletes, the
/// layout of one that is gone.
fn pending_marker(session: &str) -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    marker_in(&dir, session)
}

fn marker_in(dir: &std::path::Path, session: &str) -> std::path::PathBuf {
    let safe: String = session
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    dir.join(format!("nosbar-outputs-pending-{safe}"))
}

/// Root window property with a token the first bar of an X server leaves
/// there: it lives as long as that server, a new one starts without it.
const SERVER_TOKEN: &[u8] = b"_NOSBAR_SERVER";

/// This display server: Hyprland's instance signature (new on every
/// start); on X11 the display and the server's token (made on the first
/// call). Without a connection, the display and the login session.
fn session_id(conn: Option<&(x11rb::rust_connection::RustConnection, u32)>) -> String {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    if crate::session::is_gnome() {
        return format!("gnome-{}", mutter::session());
    }
    if crate::session::is_wayland() {
        let sig = var("HYPRLAND_INSTANCE_SIGNATURE");
        return format!("hypr-{}", if sig.is_empty() { var("WAYLAND_DISPLAY") } else { sig });
    }
    let token = conn.and_then(|(c, root)| server_token(c, *root));
    format!("x{}-{}", var("DISPLAY"), token.unwrap_or_else(|| format!("s{}", var("XDG_SESSION_ID"))))
}

fn server_token(c: &impl Connection, root: u32) -> Option<String> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let atom = c.intern_atom(false, SERVER_TOKEN).ok()?.reply().ok()?.atom;
    let read = || -> Option<String> {
        let p = c.get_property(false, root, atom, AtomEnum::STRING, 0, 16).ok()?.reply().ok()?;
        (!p.value.is_empty()).then(|| String::from_utf8_lossy(&p.value).into_owned())
    };
    if let Some(t) = read() {
        return Some(t);
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let token = format!("{:x}{:x}", std::process::id(), nanos);
    c.change_property8(PropMode::REPLACE, root, atom, AtomEnum::STRING, token.as_bytes()).ok()?;
    c.flush().ok()?;
    read()
}

/// Wait before trying a failed revert again: a few quick retries (an IPC
/// hiccup), then every 30 s. The snapshot stays on disk meanwhile.
fn retry_delay(tries: u8) -> Duration {
    Duration::from_secs(if tries <= 5 { 2 } else { 30 })
}

/// The global DPI scale (Xft.dpi / 96, to 0.001) for transforms, snapped
/// to a preset (`snap_dpi`).
fn dpi() -> f64 {
    if crate::session::is_wayland() {
        return 1.0; // Coordinates are already logical pixels.
    }
    snap_dpi(f64::from(crate::ui::scale::global().px(1000.0)) / 1000.0)
}

struct Svc {
    conn: Option<(x11rb::rust_connection::RustConnection, u32)>,
    outs: Vec<Output>,
    ghosts: Vec<String>,
    /// Outputs on a PRIME sink (`prime_sink_outputs`): scale D only.
    sinks: Vec<String>,
    pending: Option<(Vec<OutCfg>, Instant)>,
    /// Failed attempts at putting the pending snapshot back.
    revert_tries: u8,
    /// `pending_marker()` in a session, none in tests.
    marker: Option<std::path::PathBuf>,
    error: Option<String>,
    /// Saved layouts; `None` until the UI sends them (nothing is applied before).
    store: Option<Vec<Vec<OutCfg>>>,
    /// `SAVE_SEQ` already merged into `store`.
    store_seq: u64,
    /// Connected outputs at the last hotplug check (`None`: not checked yet).
    connected: Option<Vec<String>>,
    /// An external monitor vanished: nothing is done about it until then.
    unplug: Option<Instant>,
    /// GNOME: the change being applied is one to keep (no countdown).
    lasting: bool,
    #[cfg(test)]
    fake: Option<tests::Fake>,
}

impl Svc {
    fn write_pending(&self, snap: &[OutCfg]) -> Result<(), String> {
        match &self.marker {
            Some(path) => crate::settings::write_atomic(path, format_pending(snap)).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn clear_pending(&self) {
        if let Some(path) = &self.marker {
            let _ = std::fs::remove_file(path);
        }
    }

    fn read(&mut self) {
        #[cfg(test)]
        if let Some(f) = &mut self.fake {
            self.outs = f.read();
            return;
        }
        if crate::session::is_gnome() {
            match mutter::read() {
                Ok(outs) => {
                    let primary = outs.iter().find(|o| o.primary).map(|o| o.name.clone());
                    super::display::from_monitors(&outs, primary.as_deref());
                    self.outs = outs;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.outs.clear();
                }
            }
            return;
        }
        if crate::session::is_wayland() {
            match hypr::read() {
                Ok((outs, focused)) => {
                    self.outs = outs;
                    super::display::from_monitors(&self.outs, focused.as_deref());
                }
                Err(e) => {
                    self.error = Some(e);
                    self.outs.clear();
                }
            }
            return;
        }
        if self.conn.is_none() {
            if let Ok((c, screen)) = x11rb::connect(None) {
                let root = c.setup().roots[screen].root;
                if c.randr_query_version(1, 5).ok().and_then(|r| r.reply().ok()).is_some() {
                    self.conn = Some((c, root));
                }
            }
        }
        match self.conn.as_ref().and_then(|(c, root)| read_all(c, *root)) {
            Some((o, g)) => {
                self.outs = o;
                self.ghosts = g;
                self.sinks = self
                    .conn
                    .as_ref()
                    .and_then(|(c, root)| read_providers(c, *root))
                    .map(|p| prime_sink_outputs(&p))
                    .unwrap_or_default();
            }
            None => {
                self.conn = None;
                self.outs.clear();
                self.ghosts.clear();
                self.sinks.clear();
            }
        }
    }

    fn configs(&self) -> Vec<OutCfg> {
        let d = dpi();
        // One that mirrors another has no place of its own.
        self.outs.iter().filter(|o| o.enabled && o.mirror.is_empty()).filter_map(|o| o.config(d)).collect()
    }

    fn publish(&mut self) {
        let d = dpi();
        // A layout offered for saving joins the store under its outputs.
        let seq = SAVE_SEQ.load(Ordering::Relaxed);
        if seq != self.store_seq {
            self.store_seq = seq;
            let now = self.configs();
            self.store = Some(merge_store(self.store.as_deref().unwrap_or(&[]), &now));
        }
        let outputs: Vec<_> = self
            .outs
            .iter()
            .map(|o| {
                let cur = o.current();
                let mirrored = mutter::partners(&self.outs, o);
                let mut res: Vec<(u16, u16, Vec<f64>)> = Vec::new();
                // Mirrored monitors can only change to a size they all have.
                let common = |m: &&Mode| mirrored.iter().all(|p| p.modes.iter().any(|a| (a.w, a.h) == (m.w, m.h)));
                for m in o.modes.iter().filter(common) {
                    let r = (m.rate * 100.0).round() / 100.0;
                    match res.iter_mut().find(|(w, h, _)| (*w, *h) == (m.w, m.h)) {
                        Some((_, _, rates)) => {
                            if !rates.iter().any(|x| (x - r).abs() < 0.05) {
                                rates.push(r);
                            }
                        }
                        None => res.push((m.w, m.h, vec![r])),
                    }
                }
                res.sort_by_key(|(w, h, _)| std::cmp::Reverse(u32::from(*w) * u32::from(*h)));
                for (_, _, rates) in &mut res {
                    rates.sort_by(|a, b| b.total_cmp(a));
                }
                let preferred = o
                    .preferred
                    .and_then(|p| o.modes.iter().find(|m| m.id == p))
                    .map(|m| format!("{}x{}", m.w, m.h));
                json!({
                    "name": o.name,
                    "primary": o.primary,
                    "enabled": o.enabled,
                    "turned": o.turned,
                    "rotation": o.rotation,
                    "mirrored": !mirrored.is_empty() || !o.mirror.is_empty() || self.outs.iter().any(|p| p.mirror == o.name),
                    // Hyprland: whose it is.
                    "mirror": o.mirror,
                    "x": o.x, "y": o.y, "w": o.w, "h": o.h,
                    "mode": cur.map(|m| format!("{}x{}", m.w, m.h)),
                    // RandR's name for it: a neighbour keeps its own modeline.
                    "mode_name": cur.map(|m| m.name.as_str()),
                    "rate": cur.map(|m| (m.rate * 100.0).round() / 100.0),
                    "scale": user_scale(d, o.transform),
                    // What Ajustes offers: on Hyprland only scales it takes
                    // for this mode as they are.
                    "scales": match cur {
                        Some(m) if !o.scales.is_empty() => mutter::scales(o, m.w, m.h).to_vec(),
                        Some(m) if crate::session::is_wayland() => hypr_scales(m.w, m.h),
                        _ => SCALES.to_vec(),
                    },
                    "sink": self.sinks.contains(&o.name),
                    "preferred": preferred,
                    "resolutions": res.iter().map(|(w, h, rates)| json!({
                        "res": format!("{w}x{h}"),
                        "rates": rates,
                        "scales": mutter::scales(o, *w, *h),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let pending = self.pending.as_ref().map(|(_, deadline)| {
            json!({
                "seconds": deadline.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64,
                // The countdown ended but going back failed: it is retrying.
                "failed": self.revert_tries > 0,
            })
        });
        crate::bus::publish(
            "outputs",
            &json!({
                "dpi": d,
                // Mutter's say: there is a primary.
                "gnome": crate::session::is_gnome(),
                // Rotation, mirroring and turning monitors on and off.
                "full": crate::session::full(),
                "outputs": outputs,
                "layout": format_layout(&self.configs()),
                "store": self.store.as_deref().map(format_store),
                "pending": pending,
                "error": self.error,
                "save_seq": SAVE_SEQ.load(Ordering::Relaxed),
            }),
        );
    }

    /// Every change goes through here, so no path puts a cropped scale on
    /// a PRIME sink (arrange, mode, primary, revert...).
    fn set_outputs(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
        if self.one_by_one() {
            // One output at a time, each shown before the next, in an order
            // where none lands on another (`apply_order`): Hyprland warns
            // about overlapping monitors and moves them itself otherwise.
            let now = self.configs();
            let order = apply_order(&self.outs, cfgs, dpi());
            for (n, &i) in order.iter().enumerate() {
                let one = std::slice::from_ref(&cfgs[i]);
                self.send_rule(one)?;
                if n + 1 < order.len() {
                    self.wait_shown(one, &now);
                }
            }
            return Ok(());
        }
        #[cfg(test)]
        if let Some(f) = &mut self.fake {
            return f.apply(cfgs);
        }
        if crate::session::is_gnome() {
            return mutter::apply(cfgs, if self.lasting { mutter::PERSISTENT } else { mutter::TEMPORARY });
        }
        let d = dpi();
        let mut cfgs = cfgs.to_vec();
        clamp_sinks(&mut cfgs, &self.sinks, d);
        name_modes(&mut cfgs, &self.outs);
        run_xrandr(&xrandr_args(&cfgs, d))
    }

    /// The last read shows `want`, the primary included where there is one,
    /// and on GNOME (a layout names every monitor that is on) nothing else.
    fn has(&self, want: &[OutCfg]) -> bool {
        let gnome = crate::session::is_gnome();
        shows(want, &self.outs, dpi())
            && (crate::session::is_wayland() && !gnome || primary_matches(want, &self.outs))
            && (!gnome || self.outs.iter().filter(|o| o.enabled).count() == want.len())
    }

    /// Read until the outputs show `want` (Hyprland applies monitor rules a
    /// moment after the IPC answer; RandR has them once xrandr returns).
    fn verify(&mut self, want: &[OutCfg]) -> Result<(), String> {
        let d = dpi();
        let mut want = want.to_vec();
        if !crate::session::is_wayland() {
            clamp_sinks(&mut want, &self.sinks, d);
        }
        let reads = if crate::session::is_wayland() { 10 } else { 1 };
        for i in 0..reads {
            if i > 0 {
                thread::sleep(Duration::from_millis(100));
            }
            self.read();
            if self.has(&want) {
                return Ok(());
            }
        }
        Err(format!("outputs: {} did not take", format_layout(&want)))
    }

    fn apply(&mut self, mut cfgs: Vec<OutCfg>, risky: bool, disable: Option<String>) -> Result<(), String> {
        self.read();
        if crate::session::is_gnome() {
            mutter::exact(&mut cfgs, &self.outs);
        }
        let before = self.configs();
        if before.is_empty() {
            let e = tr("No hay monitores", "No displays").to_string();
            self.error = Some(e.clone());
            return Err(e);
        }
        if disable.as_ref().is_some_and(|name| before.len() < 2 || !before.iter().any(|c| c.name == *name)) {
            let e = tr("No se puede apagar el monitor", "This display can't be turned off").to_string();
            self.error = Some(e.clone());
            return Err(e);
        }
        // An earlier unconfirmed change keeps the oldest snapshot (also while
        // going back to it keeps failing); its marker already holds it.
        // Otherwise `before` is on disk before anything changes: a crash or
        // a partial failure from here on can still go back to it. Without
        // it nothing is changed.
        if self.pending.is_none() {
            if let Err(e) = self.write_pending(&before) {
                let e = format!(
                    "{}: {e}",
                    tr("No se pudo guardar la configuración actual", "Couldn't save the current layout")
                );
                eprintln!("nosbar: outputs: {e}");
                self.error = Some(e.clone());
                return Err(e);
            }
        }
        let earlier = self.pending.take();
        let hyprland = self.one_by_one();
        self.lasting = !risky && earlier.is_none();
        // Without a countdown the read is the confirmation: every output
        // must show its part before the snapshot goes.
        let result = match disable {
            Some(name) => hypr::disable(&name),
            None => self.set_outputs(&cfgs),
        }
        .and_then(|()| self.follow_scales(&mut cfgs, &before, hyprland))
        .and_then(|()| if risky { Ok(()) } else { self.verify(&cfgs) });
        self.lasting = false;
        if let Err(e) = result {
            eprintln!("nosbar: outputs: {e}");
            // A rule may have taken before another failed (Hyprland applies
            // one output at a time): back to `before`, counted only once a
            // read shows it. An earlier countdown keeps going if that works;
            // if not, its snapshot is put back the same way (and retried).
            match earlier {
                Some(p) if self.put_back(&before).is_ok() => self.pending = Some(p),
                Some((snap, _)) => self.restore(snap),
                None => self.restore(before),
            }
            if self.pending.is_none() {
                self.clear_pending();
            }
            self.error = Some(e.clone());
            return Err(e);
        }
        self.error = None;
        match earlier {
            Some((snap, _)) if risky => {
                self.revert_tries = 0;
                self.pending = Some((snap, Instant::now() + Duration::from_secs(CONFIRM_SECS)));
            }
            Some(p) => self.pending = Some(p),
            None if risky => {
                self.revert_tries = 0;
                self.pending = Some((before, Instant::now() + Duration::from_secs(CONFIRM_SECS)));
            }
            None => {
                self.clear_pending();
                if !crate::session::is_wayland() {
                    SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        self.read();
        Ok(())
    }

    /// Hyprland takes monitor rules one at a time, a moment after it
    /// answers each.
    fn one_by_one(&self) -> bool {
        #[cfg(test)]
        if let Some(f) = &self.fake {
            return f.hyprland;
        }
        crate::session::is_wayland() && !crate::session::is_gnome()
    }

    /// Hyprland answers before it does it: read until every output is so.
    fn settled(&mut self, so: impl Fn(&Output) -> bool) {
        let until = Instant::now() + SHOW_WAIT;
        loop {
            self.read();
            if self.outs.iter().all(&so) || Instant::now() > until {
                return;
            }
            thread::sleep(SHOW_POLL);
        }
    }

    /// Hyprland: every monitor that is on shows what the laptop's does (or
    /// the first one), or each its own again.
    fn mirror(&mut self, on: bool) {
        self.read();
        let own = |o: &&Output| o.enabled && o.mirror.is_empty();
        let of = self.outs.iter().filter(own).find(|o| is_internal(&o.name)).or_else(|| self.outs.iter().find(own)).map(|o| o.name.clone());
        let Some(of) = of else { return };
        let others: Vec<String> = self.outs.iter().filter(|o| o.enabled && o.name != of && o.mirror.is_empty() == on).map(|o| o.name.clone()).collect();
        let done = others.iter().try_for_each(|name| if on { hypr::mirror(name, &of) } else { hypr::enable(name) });
        self.error = done.err();
        self.settled(|o| !others.contains(&o.name) || o.mirror.is_empty() != on);
    }

    /// GNOME: what is on screen becomes the layout Mutter saves.
    fn keep(&mut self) {
        if !crate::session::is_gnome() {
            return;
        }
        if let Err(e) = mutter::apply(&self.configs(), mutter::PERSISTENT) {
            eprintln!("nosbar: outputs: {e}");
            self.error = Some(e);
        }
    }

    fn send_rule(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
        #[cfg(test)]
        if let Some(f) = &mut self.fake {
            return f.apply(cfgs);
        }
        hypr::apply(cfgs)
    }

    /// Read until the outputs show `want`, or until one took a scale of its
    /// own (neither sent nor the one in `before`), up to `SHOW_WAIT`.
    fn wait_shown(&mut self, want: &[OutCfg], before: &[OutCfg]) -> bool {
        let d = dpi();
        let deadline = Instant::now() + SHOW_WAIT;
        loop {
            self.read();
            if shows(want, &self.outs, d) {
                return true;
            }
            if around_real(&mut want.to_vec(), before, &self.outs, d) {
                return false;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(SHOW_POLL);
        }
    }

    /// Hyprland answers a monitor rule before it applies it, and may take
    /// another scale than the one sent (`changed` predicts its choice with
    /// `hypr_scale`). Read until the outputs show `cfgs`; an output whose
    /// scale is neither the one sent nor the one it had (`before`) took a
    /// scale of its own, and the others go around that one (`around_real`)
    /// and are sent again (twice at most). The old scale is never taken for
    /// Hyprland's choice: that is a rule not applied yet. Not shown by
    /// `SHOW_WAIT`: an error (the caller puts `before` back).
    fn follow_scales(&mut self, cfgs: &mut [OutCfg], before: &[OutCfg], wayland: bool) -> Result<(), String> {
        if !wayland || cfgs.is_empty() {
            return Ok(());
        }
        let d = dpi();
        let mut deadline = Instant::now() + SHOW_WAIT;
        let mut follows = 0;
        loop {
            self.read();
            if shows(cfgs, &self.outs, d) {
                return Ok(());
            }
            let mut moved = cfgs.to_vec();
            if follows < 2 && around_real(&mut moved, before, &self.outs, d) {
                eprintln!("nosbar: outputs: Hyprland took another scale: {}", format_layout(&moved));
                cfgs.clone_from_slice(&moved);
                self.set_outputs(cfgs)?;
                follows += 1;
                deadline = Instant::now() + SHOW_WAIT;
                continue;
            }
            if Instant::now() >= deadline {
                return Err(format!("outputs: Hyprland did not show {}", format_layout(cfgs)));
            }
            thread::sleep(SHOW_POLL);
        }
    }

    /// Send `cfgs` and check a read shows them. A refused request that
    /// changed nothing still counts when the outputs already show them
    /// (Xvfb refuses any `--scale`, even 1x1).
    fn put_back(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
        let sent = self.set_outputs(cfgs);
        self.verify(cfgs).map_err(|e| sent.err().unwrap_or(e))
    }

    fn revert(&mut self) {
        if let Some((snap, _)) = self.pending.take() {
            self.restore(snap);
            if self.pending.is_none() {
                self.clear_pending();
            }
        }
        self.read();
    }

    /// Put `snap` back on the outputs that are still connected (xrandr
    /// fails as a whole when one of them is gone). Until a read shows it
    /// back, it stays pending (and on disk) and is tried again.
    fn restore(&mut self, snap: Vec<OutCfg>) {
        self.read();
        let mut here = snap.clone();
        here.retain(|c| self.outs.iter().any(|o| o.name == c.name));
        let result = if self.outs.is_empty() {
            // The command socket (or RandR) is down: not an unplug.
            Err("outputs: cannot read the outputs".to_string())
        } else if here.is_empty() {
            // None of its outputs is connected any more: nothing to put back.
            Ok(())
        } else if crate::session::is_gnome() && self.has(&here) {
            // Mutter refused the change whole: nothing to undo.
            Ok(())
        } else {
            self.put_back(&here)
        };
        match result {
            Ok(()) => self.revert_tries = 0,
            Err(e) => {
                eprintln!("nosbar: outputs: revert: {e}");
                self.error = Some(e);
                self.revert_tries = self.revert_tries.saturating_add(1);
                self.pending = Some((snap, Instant::now() + retry_delay(self.revert_tries)));
            }
        }
    }

    /// A countdown that never ended (crash, SIGKILL): revert it now. The
    /// marker stays until that worked (`revert` clears it then).
    fn revert_leftover(&mut self) {
        let Some(text) = self.marker.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return;
        };
        let Some(snap) = parse_pending(&text) else {
            self.clear_pending();
            return;
        };
        eprintln!("nosbar: outputs: reverting an unconfirmed change");
        self.restore(snap);
        if self.pending.is_none() {
            self.clear_pending();
        }
        self.read();
    }

    fn confirm(&mut self) {
        let Some((snap, _)) = self.pending.take() else {
            return;
        };
        self.revert_tries = 0;
        self.clear_pending();
        self.read();
        if crate::session::is_wayland() {
            self.keep();
            return;
        }
        SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
        if super::display::in_vm() {
            // vm-resolution keeps the VM's fixed mode across sessions: the
            // mode RandR now has on the output whose size changed.
            let changed = self.outs.iter().filter(|o| o.enabled).find_map(|o| {
                let m = o.current()?;
                let was = snap.iter().find(|s| s.name == o.name)?;
                ((was.w, was.h) != (m.w, m.h)).then(|| (o.name.clone(), m.name.clone()))
            });
            if let Some((output, mode)) = changed {
                thread::spawn(move || {
                    if let Err(e) = super::display::persist_vm_mode(&output, &mode) {
                        eprintln!("nosbar: outputs: {e}");
                    }
                });
            }
        }
    }

    /// After a read: turn ghosts off and, when the connected outputs
    /// changed (or at startup), apply their saved layout or extend.
    fn hotplug(&mut self) {
        // Hyprland and GNOME own hotplug rules. Never replay an X11 layout over them.
        if crate::session::is_wayland() {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.outs.is_empty() || super::display::in_vm() {
            return;
        }
        let mut now: Vec<String> = self.outs.iter().map(|o| o.name.clone()).collect();
        now.sort();
        let gone = vanished(self.connected.as_deref(), &now);
        if gone.is_empty() {
            if self.unplug.take().is_some() {
                eprintln!("nosbar: outputs: back before {}s, nothing to do", UNPLUG_WAIT.as_secs());
            }
        } else {
            match self.unplug {
                None => {
                    self.unplug = Some(Instant::now() + UNPLUG_WAIT);
                    eprintln!("nosbar: outputs: {} gone, waiting {}s", gone.join(" "), UNPLUG_WAIT.as_secs());
                    return;
                }
                Some(d) if Instant::now() < d => return,
                Some(_) => self.unplug = None,
            }
        }
        // An unconfirmed change owns the outputs until it ends; look again then.
        let changed = self.pending.is_none() && self.connected.as_ref() != Some(&now);
        let mut plan = hotplug_plan(&self.outs, &self.ghosts, &store, &self.sinks, dpi(), changed);
        if self.pending.is_some() {
            plan.apply = None;
        } else {
            self.connected = Some(now);
        }
        if plan.off.is_empty() && plan.apply.is_none() {
            return;
        }
        if !plan.off.is_empty() {
            let mut args = Vec::new();
            for name in &plan.off {
                args.extend(["--output".to_string(), name.clone(), "--off".into()]);
            }
            eprintln!("nosbar: outputs: off {}", plan.off.join(" "));
            if let Err(e) = run_xrandr(&args) {
                eprintln!("nosbar: outputs: off: {e}");
            }
        }
        if let Some(cfgs) = plan.apply {
            eprintln!("nosbar: outputs: hotplug {}", format_layout(&cfgs));
            match self.set_outputs(&cfgs) {
                Ok(()) if plan.save => {
                    SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
                }
                Ok(()) => {}
                Err(e) => eprintln!("nosbar: outputs: hotplug: {e}"),
            }
        }
        self.read();
    }
}

fn run_xrandr(args: &[String]) -> Result<(), String> {
    let out = crate::services::util::command("xrandr")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("xrandr: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("xrandr: {}", out.status) } else { err })
    }
}

pub fn start() {
    let (tx, rx) = channel::<Cmd>();
    if TX.set(Mutex::new(tx)).is_err() {
        return;
    }
    if crate::session::is_gnome() {
        mutter::watch();
    }
    thread::spawn(move || {
        let mut svc = Svc {
            conn: None,
            outs: Vec::new(),
            ghosts: Vec::new(),
            sinks: Vec::new(),
            pending: None,
            revert_tries: 0,
            // Once the server is known (`session_id`): after the first read.
            marker: None,
            error: None,
            store: None,
            store_seq: SAVE_SEQ.load(Ordering::Relaxed),
            connected: None,
            unplug: None,
            lasting: false,
            #[cfg(test)]
            fake: None,
        };
        svc.read();
        if crate::settings::live() {
            svc.marker = Some(pending_marker(&session_id(svc.conn.as_ref())));
        }
        svc.revert_leftover();
        svc.publish();
        loop {
            let timeout = svc
                .pending
                .as_ref()
                .map(|(_, d)| {
                    let left = d.saturating_duration_since(Instant::now());
                    // Tick on whole seconds for the countdown.
                    let frac = left.subsec_millis();
                    Duration::from_millis(u64::from(if frac == 0 { 1000 } else { frac }))
                })
                .unwrap_or(Duration::from_secs(3600))
                .min(
                    svc.unplug
                        .map(|d| d.saturating_duration_since(Instant::now()))
                        .unwrap_or(Duration::MAX),
                );
            match rx.recv_timeout(timeout) {
                Ok(Cmd::Refresh) => {
                    svc.read();
                    svc.hotplug();
                }
                Ok(Cmd::Apply(cfgs, risky, reply)) => {
                    // Without a countdown `apply` has read it back already.
                    let result = svc.apply(cfgs, risky, None);
                    if let Some(tx) = reply {
                        let _ = tx.send(result);
                    }
                }
                Ok(Cmd::Disable(name)) => {
                    let _ = svc.apply(Vec::new(), true, Some(name));
                }
                Ok(Cmd::Plan(ask)) => {
                    svc.read();
                    match mutter::plan(&svc.outs, svc.configs(), &ask) {
                        Ok(cfgs) if cfgs != svc.configs() => {
                            let _ = svc.apply(cfgs, true, None);
                        }
                        Ok(_) => {}
                        Err(e) => svc.error = Some(e),
                    }
                }
                Ok(Cmd::On(name)) => {
                    svc.error = hypr::enable(&name).err();
                    svc.settled(|o| o.name != name || o.enabled);
                }
                Ok(Cmd::Mirror(on)) => svc.mirror(on),
                Ok(Cmd::Confirm) => {
                    svc.confirm();
                    svc.hotplug();
                }
                Ok(Cmd::Revert) => {
                    svc.revert();
                    svc.hotplug();
                }
                Ok(Cmd::Shutdown(done)) => {
                    svc.revert();
                    let _ = done.send(());
                    return;
                }
                Ok(Cmd::Saved(layout)) => {
                    svc.store = Some(parse_store(&layout));
                    svc.connected = None;
                    svc.read();
                    svc.hotplug();
                }
                Err(RecvTimeoutError::Timeout) => {
                    if svc.unplug.is_some_and(|d| Instant::now() >= d) {
                        svc.read();
                        svc.hotplug();
                    }
                    if svc
                        .pending
                        .as_ref()
                        .is_some_and(|(_, d)| Instant::now() >= *d)
                    {
                        svc.revert();
                        svc.hotplug();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            svc.publish();
        }
    });
}

// ---------------------------------------------------------------- commands

/// Current config of all enabled outputs, from the last published state.
fn current() -> Result<(Vec<OutCfg>, f64), String> {
    let raw = crate::bus::last("outputs").ok_or("outputs: no data yet")?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    state_configs(&v).ok_or_else(|| "outputs: no outputs".into())
}

/// Whether there is an output with that name, turned off or not.
fn known(name: &str) -> Result<(), String> {
    let v: serde_json::Value = crate::bus::last("outputs").and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
    let found = v["outputs"].as_array().is_some_and(|l| l.iter().any(|o| o["name"] == name));
    found.then_some(()).ok_or_else(|| format!("outputs: no output {name}"))
}

/// The configs in a published state: its layout, plus what layout strings
/// leave out (a quarter-turned output sits on its side in the reflow; each
/// output keeps the RandR name of its mode, two of one size and refresh
/// apart). A change of mode or rate drops the name of that output only.
fn state_configs(v: &serde_json::Value) -> Option<(Vec<OutCfg>, f64)> {
    let mut cfgs = parse_layout(v["layout"].as_str().unwrap_or(""))?;
    let outs = v["outputs"].as_array().map(Vec::as_slice).unwrap_or_default();
    for c in &mut cfgs {
        let o = outs.iter().find(|o| o["name"] == c.name.as_str());
        c.turned = o.is_some_and(|o| o["turned"] == true);
        c.mode = o.and_then(|o| o["mode_name"].as_str()).map(str::to_owned);
    }
    Some((cfgs, v["dpi"].as_f64().unwrap_or(1.0)))
}

fn rects(cfgs: &[OutCfg], dpi: f64) -> Vec<Rect> {
    cfgs.iter()
        .map(|c| {
            let (w, h) = c.logical(dpi);
            Rect { x: c.x, y: c.y, w: w as i32, h: h as i32 }
        })
        .collect()
}

/// Change one output's mode/rate/scale and keep its neighbours attached,
/// with the Keep/Revert countdown of Ajustes.
fn change(name: &str, f: impl FnOnce(&mut OutCfg)) -> Result<(), String> {
    let (cfgs, dpi) = current()?;
    send(Cmd::Apply(changed(cfgs, dpi, name, f)?, true, None))
}

/// `cfgs` with `name` changed by `f` and its neighbours moved along.
fn changed(mut cfgs: Vec<OutCfg>, dpi: f64, name: &str, f: impl FnOnce(&mut OutCfg)) -> Result<Vec<OutCfg>, String> {
    let i = cfgs
        .iter()
        .position(|c| c.name == name)
        .ok_or_else(|| format!("outputs: no output {name}"))?;
    let old = rects(&cfgs, dpi)[i];
    let was = cfgs[i].clone();
    f(&mut cfgs[i]);
    if crate::session::is_gnome() {
        let c = &mut cfgs[i];
        c.scale = scale_for(name, c.w, c.h, c.scale).unwrap_or(c.scale);
        // The monitors that mirror this one change with it.
        let c = c.clone();
        for m in cfgs.iter_mut().filter(|m| m.name != name && mutter::same_place(m, &was)) {
            m.rate = rate_for(&m.name, c.w, c.h, m.rate).unwrap_or(m.rate);
            (m.w, m.h, m.scale, m.rotation, m.turned, m.mode) = (c.w, c.h, c.scale, c.rotation, c.turned, None);
        }
    } else if crate::session::is_wayland() {
        // The neighbours go around the scale Hyprland will really take.
        let c = &mut cfgs[i];
        c.scale = hypr_scale(c.w, c.h, c.scale);
    }
    let mut r = rects(&cfgs, dpi);
    reflow(&mut r, i, old);
    for (c, r) in cfgs.iter_mut().zip(&r) {
        c.x = r.x;
        c.y = r.y;
    }
    Ok(cfgs)
}

/// The layout with output `name` on the modeline `mode` (`rate`: its own
/// refresh, sent and checked with the name), the others moved along.
fn mode_change(
    cfgs: Vec<OutCfg>,
    dpi: f64,
    name: &str,
    mode: &str,
    w: u16,
    h: u16,
    rate: Option<f64>,
) -> Result<Vec<OutCfg>, String> {
    changed(cfgs, dpi, name, |c| {
        resize(c, name, w, h);
        if let Some(r) = rate.filter(|r| r.is_finite() && *r > 0.0) {
            c.rate = r;
        }
        c.mode = Some(mode.to_string());
    })
}

fn resize(c: &mut OutCfg, name: &str, w: u16, h: u16) {
    c.rate = rate_for(name, w, h, c.rate).unwrap_or(c.rate);
    c.w = w;
    c.h = h;
    c.mode = None;
}

/// The Pantalla menu's mode change: the same reflow as Ajustes, without
/// the countdown (the menu has no Keep/Revert dialog), and the mode by its
/// RandR name (`mode`, the row's), like `xrandr --mode` before. Returns
/// once a read shows the output in that mode, so the caller can keep it.
/// `rate`: the refresh of that very modeline (RandR names are not unique
/// per refresh: a custom `1920x1080_75.00` beside a plain `1920x1080` at
/// 60); without it the output keeps its rate when the size has it.
pub fn set_mode(name: &str, mode: &str, w: u16, h: u16, rate: Option<f64>) -> Result<(), String> {
    let (cfgs, dpi) = current()?;
    let cfgs = mode_change(cfgs, dpi, name, mode, w, h, rate)?;
    let (tx, rx) = channel();
    send(Cmd::Apply(cfgs, false, Some(tx)))?;
    rx.recv_timeout(Duration::from_secs(15)).map_err(|_| "outputs: no answer".to_string())?
}

/// The order to send `cfgs` in, one output at a time from the layout in
/// `outs`, so that no output lands on another one's current place: one
/// that shrinks goes before the neighbour that moves into the space, one
/// that grows after the neighbour has moved away. With no such order
/// (outputs swapping places) the rest go as listed.
pub fn apply_order(outs: &[Output], cfgs: &[OutCfg], dpi: f64) -> Vec<usize> {
    let target = rects(cfgs, dpi);
    let mut now: Vec<(&str, Rect)> = outs
        .iter()
        .filter(|o| o.enabled)
        .map(|o| (o.name.as_str(), Rect { x: o.x, y: o.y, w: o.w as i32, h: o.h as i32 }))
        .collect();
    let overlap = |a: &Rect, b: &Rect| a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
    let mut left: Vec<usize> = (0..cfgs.len()).collect();
    let mut order = Vec::new();
    while !left.is_empty() {
        let fits = |i: usize| now.iter().all(|(n, r)| *n == cfgs[i].name || !overlap(&target[i], r));
        let k = left.iter().position(|&i| fits(i)).unwrap_or(0);
        let i = left.remove(k);
        match now.iter_mut().find(|(n, _)| *n == cfgs[i].name) {
            Some((_, r)) => *r = target[i],
            None => now.push((cfgs[i].name.as_str(), target[i])),
        }
        order.push(i);
    }
    order
}

/// Where an output in `outs` shows its mode with a scale that is neither
/// the one in `cfgs` nor the one it had (`before`), the compositor took a
/// scale of its own: the output takes it and the others are placed around
/// its real size, as `changed` does. The scale from `before` is a rule not
/// applied yet, not a choice. True when one moved.
pub fn around_real(cfgs: &mut [OutCfg], before: &[OutCfg], outs: &[Output], dpi: f64) -> bool {
    let mut moved = false;
    for i in 0..cfgs.len() {
        let Some(o) = outs.iter().find(|o| o.name == cfgs[i].name && o.enabled) else {
            continue;
        };
        if !o.current().is_some_and(|m| (m.w, m.h) == (cfgs[i].w, cfgs[i].h)) {
            continue;
        }
        let real = user_scale(dpi, o.transform);
        let old = before.iter().find(|b| b.name == cfgs[i].name).map(|b| b.scale);
        if (real - cfgs[i].scale).abs() < 1e-3 || old.is_some_and(|s| (real - s).abs() < 1e-3) {
            continue;
        }
        let old = rects(cfgs, dpi)[i];
        cfgs[i].scale = real;
        let mut r = rects(cfgs, dpi);
        reflow(&mut r, i, old);
        for (c, r) in cfgs.iter_mut().zip(&r) {
            c.x = r.x;
            c.y = r.y;
        }
        moved = true;
    }
    moved
}

/// The output is a PRIME sink, from the last published state.
fn is_sink(name: &str) -> bool {
    crate::bus::last("outputs")
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| {
            v["outputs"]
                .as_array()?
                .iter()
                .find(|o| o["name"] == name)
                .map(|o| o["sink"] == true)
        })
        .unwrap_or(false)
}

/// GNOME: the scale nearest to `s` that Mutter takes for that resolution.
fn scale_for(name: &str, w: u16, h: u16, s: f64) -> Option<f64> {
    let v: serde_json::Value = serde_json::from_str(&crate::bus::last("outputs")?).ok()?;
    let o = v["outputs"].as_array()?.iter().find(|o| o["name"] == name)?;
    let res = format!("{w}x{h}");
    let r = o["resolutions"].as_array()?.iter().find(|r| r["res"] == res.as_str())?;
    let scales: Vec<f64> = r["scales"].as_array()?.iter().filter_map(|v| v.as_f64()).collect();
    mutter::nearest(&scales, s)
}

/// Best rate for a resolution: the current one if it exists, else the highest.
fn rate_for(name: &str, w: u16, h: u16, current: f64) -> Option<f64> {
    let raw = crate::bus::last("outputs")?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let o = v["outputs"].as_array()?.iter().find(|o| o["name"] == name)?;
    let res = format!("{w}x{h}");
    let rates: Vec<f64> = o["resolutions"]
        .as_array()?
        .iter()
        .find(|r| r["res"] == res.as_str())?["rates"]
        .as_array()?
        .iter()
        .filter_map(|r| r.as_f64())
        .collect();
    rates
        .iter()
        .copied()
        .find(|r| (r - current).abs() < 0.05)
        .or_else(|| rates.iter().copied().reduce(f64::max))
}

fn parse_res(s: &str) -> Option<(u16, u16)> {
    let (w, h) = s.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// `outputs refresh | mode NAME WxH | rate NAME HZ | scale NAME S |
/// arrange NAME=X,Y... | primary NAME | confirm | revert`, and on GNOME and
/// Hyprland `rotate NAME 0|90|180|270 | on NAME | off NAME | mirror on|off`.
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["refresh"] => send(Cmd::Refresh),
        ["confirm"] => send(Cmd::Confirm),
        ["revert"] => send(Cmd::Revert),
        ["off" | "disable", name] if crate::session::is_gnome() => known(name).and_then(|()| send(Cmd::Plan(mutter::Ask::Off(name.to_string())))),
        ["on", name] if crate::session::is_gnome() => known(name).and_then(|()| send(Cmd::Plan(mutter::Ask::On(name.to_string())))),
        ["mirror", on @ ("on" | "off")] if crate::session::is_gnome() => send(Cmd::Plan(mutter::Ask::Mirror(*on == "on"))),
        ["on", name] if crate::session::is_hyprland() => known(name).and_then(|()| send(Cmd::On(name.to_string()))),
        ["mirror", on @ ("on" | "off")] if crate::session::is_hyprland() => send(Cmd::Mirror(*on == "on")),
        ["rotate", name, deg] if crate::session::full() => {
            let quarter = ["0", "90", "180", "270"].iter().position(|d| d == deg).ok_or("outputs: rotate NAME 0|90|180|270")?;
            change(name, |c| {
                c.rotation = quarter as u32;
                c.turned = quarter % 2 == 1;
            })
        }
        ["off" | "disable", name] if crate::session::wm() == crate::session::Wm::Hyprland => {
            send(Cmd::Disable(name.to_string()))
        }
        ["mode", name, res] => {
            let (w, h) = parse_res(res).ok_or("outputs: mode expects WxH")?;
            change(name, |c| resize(c, name, w, h))
        }
        ["rate", name, hz] => {
            let hz: f64 = hz.parse().map_err(|_| "outputs: rate expects a number")?;
            change(name, |c| {
                c.rate = hz;
                c.mode = None;
            })
        }
        ["scale", name, s] => {
            let s: f64 = s.parse().map_err(|_| "outputs: scale expects a number")?;
            if !(0.5..=4.0).contains(&s) {
                return Err("outputs: scale out of range".into());
            }
            if is_sink(name) && (s - current()?.1).abs() > 0.005 {
                return Err(format!("outputs: {name} is a PRIME sink: only scale {}", current()?.1));
            }
            change(name, |c| c.scale = s)
        }
        ["arrange", rest @ ..] if !rest.is_empty() => {
            let (mut cfgs, _) = current()?;
            for p in rest {
                let (name, pos) = p.split_once('=').ok_or("outputs: arrange NAME=X,Y")?;
                let (x, y) = pos.split_once(',').ok_or("outputs: arrange NAME=X,Y")?;
                let c = cfgs
                    .iter_mut()
                    .find(|c| c.name == name)
                    .ok_or_else(|| format!("outputs: no output {name}"))?;
                c.x = x.parse().map_err(|_| "outputs: bad x")?;
                c.y = y.parse().map_err(|_| "outputs: bad y")?;
            }
            send(Cmd::Apply(cfgs, false, None))
        }
        // Hyprland has none: it is a setting of the bar (`places`).
        ["primary", name] if crate::session::is_hyprland() => known(name).map(|()| {
            let (tx, _) = channel();
            crate::bus::command(["settings", "set", "display.main", name].map(str::to_owned).to_vec(), tx);
        }),
        ["primary", _] if crate::session::is_wayland() && !crate::session::is_gnome() => Err("no primary output here".into()),
        ["primary", name] => {
            let (mut cfgs, _) = current()?;
            if !cfgs.iter().any(|c| c.name == *name) {
                return Err(format!("outputs: no output {name}"));
            }
            for c in &mut cfgs {
                c.primary = c.name == *name;
            }
            send(Cmd::Apply(cfgs, false, None))
        }
        _ => Err(
            "outputs: expected refresh|mode NAME WxH|rate NAME HZ|scale NAME S|arrange NAME=X,Y...|primary NAME|on NAME|off NAME|rotate NAME DEG|mirror on|off|confirm|revert"
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(name: &str, w: u16, h: u16, scale: f64, x: i32, y: i32) -> OutCfg {
        OutCfg { name: name.into(), w, h, rate: 60.0, scale, x, y, primary: false, turned: false, rotation: 0, mode: None }
    }

    fn mode(id: u32, w: u16, h: u16, rate: f64) -> Mode {
        Mode { id, name: format!("{w}x{h}"), w, h, rate }
    }

    /// A connected output; `at`: enabled at (x, y, framebuffer w, h, transform).
    fn out(name: &str, modes: Vec<Mode>, at: Option<(i32, i32, u32, u32, f64)>, primary: bool) -> Output {
        let mut o = Output {
            name: name.into(),
            primary,
            transform: 1.0,
            preferred: modes.first().map(|m| m.id),
            modes,
            ..Default::default()
        };
        if let Some((x, y, w, h, t)) = at {
            o.enabled = true;
            o.mode = o.preferred;
            (o.x, o.y, o.w, o.h, o.transform) = (x, y, w, h, t);
        }
        o
    }

    fn edp(at: Option<(i32, i32, u32, u32, f64)>, primary: bool) -> Output {
        out("eDP-1", vec![mode(1, 2560, 1600, 240.0), mode(2, 1920, 1200, 60.0)], at, primary)
    }

    fn hdmi(at: Option<(i32, i32, u32, u32, f64)>, primary: bool) -> Output {
        out("HDMI-1-0", vec![mode(10, 2560, 1440, 144.0), mode(11, 1920, 1080, 60.0)], at, primary)
    }

    #[test]
    fn rate_matches_xrandr() {
        let m = randr::ModeInfo {
            id: 1,
            width: 2560,
            height: 1600,
            dot_clock: 1_131_120_000,
            hsync_start: 2608,
            hsync_end: 2640,
            htotal: 2720,
            hskew: 0,
            vsync_start: 1603,
            vsync_end: 1609,
            vtotal: 1733,
            name_len: 9,
            mode_flags: randr::ModeFlag::from(0u32),
        };
        assert!((mode_rate(&m) - 239.96).abs() < 0.01, "{}", mode_rate(&m));
    }

    #[test]
    fn scale_is_dpi_over_transform() {
        assert_eq!(transform_for(1.6, 1.6), 1.0);
        assert!((transform_for(1.6, 2.0) - 0.8).abs() < 1e-9);
        assert!((transform_for(1.0, 1.25) - 0.8).abs() < 1e-9);
        assert_eq!(user_scale(1.6, 1.0), 1.6);
        assert_eq!(user_scale(1.6, 0.8), 2.0);
        assert_eq!(user_scale(1.0, 0.8), 1.25);
        assert_eq!(user_scale(1.0, 1.0), 1.0);
        assert_eq!(user_scale(1.0, 0.0), 1.0);
        assert_eq!(scale_arg(1.0), "1x1");
        assert_eq!(scale_arg(0.8), "0.8000x0.8000");
    }

    #[test]
    fn xrandr_args_cover_every_output() {
        let mut cfgs = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 0), cfg("HDMI-1", 1920, 1080, 1.0, 2560, 0)];
        cfgs[0].primary = true;
        assert_eq!(
            xrandr_args(&cfgs, 1.6).join(" "),
            "--output eDP-1 --mode 2560x1600 --rate 60.00 --scale 1x1 --pos 0x0 --primary \
             --output HDMI-1 --mode 1920x1080 --rate 60.00 --scale 1.6000x1.6000 --pos 2560x0"
        );
        // None of them primary: none is (a snapshot taken without one).
        cfgs[0].primary = false;
        assert!(xrandr_args(&cfgs, 1.6).join(" ").ends_with("--pos 2560x0 --noprimary"));
    }

    #[test]
    fn layout_round_trips_and_rejects_garbage() {
        let cfgs = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 0), cfg("DP-2", 1920, 1080, 1.0, 2560, 100)];
        let s = format_layout(&cfgs);
        assert_eq!(s, "DP-2=1920x1080@60.00*1+2560+100;eDP-1=2560x1600@60.00*1.6+0+0");
        let back = parse_layout(&s).unwrap();
        assert_eq!(back.len(), 2);
        assert!(back.contains(&cfgs[0]) && back.contains(&cfgs[1]));
        for bad in ["", "x", "a=1x1@60*1+0", "a=0x1@60*1+0+0", "a=1x1@60*9+0+0", "=1x1@60*1+0+0"] {
            assert!(parse_layout(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn reflow_keeps_neighbours_attached() {
        let mut r = vec![
            Rect { x: 0, y: 0, w: 1600, h: 1000 },
            Rect { x: 1600, y: 0, w: 1920, h: 1080 },
        ];
        let old = r[0];
        r[0].w = 2048;
        r[0].h = 1280;
        reflow(&mut r, 0, old);
        assert_eq!(r[1].x, 2048);
        // Below instead of right.
        let mut r = vec![Rect { x: 0, y: 0, w: 100, h: 50 }, Rect { x: 0, y: 50, w: 100, h: 50 }];
        let old = r[0];
        r[0].h = 80;
        reflow(&mut r, 0, old);
        assert_eq!(r[1].y, 80);
    }

    /// In a staggered layout the monitor whose x is A's right
    /// edge but that sits rows further down stays with its own neighbour.
    #[test]
    fn reflow_leaves_a_staggered_monitor_with_its_own_neighbour() {
        let mut r = vec![
            Rect { x: 0, y: 0, w: 1000, h: 500 },      // A
            Rect { x: 1000, y: 0, w: 800, h: 500 },    // B, right of A
            Rect { x: 0, y: 500, w: 1000, h: 1000 },   // M, below A
            Rect { x: 0, y: 1500, w: 1000, h: 500 },   // C, below M
            Rect { x: 1000, y: 1500, w: 800, h: 500 }, // D, right of C
        ];
        let old = r[0];
        r[0].w = 800;
        reflow(&mut r, 0, old);
        assert_eq!(r[1].x, 800);
        assert_eq!(r[4].x, 1000, "D left C for A");
        // Same below: E's y is A's bottom edge but it is far to the right.
        let mut r = vec![
            Rect { x: 0, y: 0, w: 500, h: 1000 },     // A
            Rect { x: 500, y: 0, w: 1000, h: 1000 },  // M, right of A
            Rect { x: 1500, y: 0, w: 500, h: 1000 },  // C, right of M
            Rect { x: 1500, y: 1000, w: 500, h: 800 }, // E, below C
        ];
        let old = r[0];
        r[0].h = 800;
        reflow(&mut r, 0, old);
        assert_eq!(r[3].y, 1000, "E left C for A");
    }

    /// The leftover snapshot of a bar that died mid-countdown
    /// is reverted by the next bar of the same display server only. One
    /// of another server (the next login, another compositor) is neither
    /// applied nor deleted, even with the same output names.
    #[test]
    fn a_leftover_snapshot_belongs_to_its_server() {
        let dir = std::env::temp_dir().join(format!("nosbar-outputs-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = marker_in(&dir, "x:0-1a2b");
        let second = marker_in(&dir, "x:0-9f8e");
        let snapshot = vec![cfg("HDMI-1", 1280, 720, 1.0, 0, 0)];
        std::fs::write(&first, format_pending(&snapshot)).unwrap();
        let hdmi = || out("HDMI-1", vec![mode(1, 1920, 1080, 60.0), mode(2, 1280, 720, 60.0)], Some((0, 0, 1920, 1080, 1.0)), true);
        // The next X server: its own marker, nothing to revert.
        let (mut svc, _m) = on_fake(vec![hdmi()]);
        svc.marker = Some(second.clone());
        svc.revert_leftover();
        assert_eq!(mode_of(&svc, "HDMI-1"), "1920x1080");
        assert!(first.exists(), "another server's snapshot was deleted");
        assert_ne!(first, second);
        // The same server (the bar restarted): reverted, then gone.
        let (mut svc, _m) = on_fake(vec![hdmi()]);
        svc.marker = Some(first.clone());
        svc.revert_leftover();
        assert_eq!(mode_of(&svc, "HDMI-1"), "1280x720");
        assert!(!first.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A row A–B–C (and a column) moves as a whole when A
    /// changes size; an output apart from the chain stays.
    #[test]
    fn reflow_moves_the_whole_chain() {
        let mut r = vec![
            Rect { x: 0, y: 0, w: 1920, h: 1080 },
            Rect { x: 1920, y: 0, w: 1280, h: 1024 },
            Rect { x: 3200, y: 0, w: 1024, h: 768 },
        ];
        let old = r[0];
        r[0].w = 1536;
        r[0].h = 864;
        reflow(&mut r, 0, old);
        assert_eq!((r[1].x, r[2].x), (1536, 2816), "C kept its place");
        // And back.
        let old = r[0];
        r[0].w = 1920;
        r[0].h = 1080;
        reflow(&mut r, 0, old);
        assert_eq!((r[1].x, r[2].x), (1920, 3200));
        // A column, and B (the middle one) growing: only C moves.
        let mut r = vec![
            Rect { x: 0, y: 0, w: 100, h: 50 },
            Rect { x: 0, y: 50, w: 100, h: 50 },
            Rect { x: 0, y: 100, w: 100, h: 50 },
        ];
        let old = r[0];
        r[0].h = 80;
        reflow(&mut r, 0, old);
        assert_eq!((r[1].y, r[2].y), (80, 130));
        let old = r[1];
        r[1].h = 20;
        reflow(&mut r, 1, old);
        assert_eq!((r[0].y, r[1].y, r[2].y), (0, 80, 100));
    }

    /// A custom modeline beside a plain one of the same size
    /// and another refresh. The menu's row goes with its own refresh and
    /// the read checks that pair; with the output's current rate the name
    /// and the refresh belong to two modes and the change is refused.
    #[test]
    fn a_modeline_goes_with_its_own_rate() {
        let d = dpi();
        let modes = vec![
            mode(1, 1920, 1080, 60.0),
            Mode { id: 2, name: "1920x1080_75.00".into(), w: 1920, h: 1080, rate: 74.97 },
            mode(3, 1280, 720, 60.0),
        ];
        let (mut svc, _marker) = on_fake(vec![out("HDMI-1", modes, Some((0, 0, 1920, 1080, 1.0)), true)]);
        let before = svc.configs();
        let want = mode_change(before.clone(), d, "HDMI-1", "1920x1080_75.00", 1920, 1080, Some(74.97)).unwrap();
        assert_eq!((want[0].mode.as_deref(), want[0].rate), (Some("1920x1080_75.00"), 74.97));
        assert!(xrandr_args(&want, d).windows(2).any(|a| a == ["--rate", "74.97"]));
        svc.apply(want, false, None).unwrap();
        let o = &svc.fake.as_ref().unwrap().outs[0];
        assert_eq!(o.current().map(|m| m.name.as_str()), Some("1920x1080_75.00"));
        // Without the row's refresh (the code before): the 60 of the plain
        // mode with the custom name, which the read never shows.
        let (mut svc, _marker) = on_fake(vec![out(
            "HDMI-1",
            vec![mode(1, 1920, 1080, 60.0), Mode { id: 2, name: "1920x1080_75.00".into(), w: 1920, h: 1080, rate: 74.97 }],
            Some((0, 0, 1920, 1080, 1.0)),
            true,
        )]);
        let old = mode_change(svc.configs(), d, "HDMI-1", "1920x1080_75.00", 1920, 1080, None).unwrap();
        assert_eq!(old[0].rate, 60.0);
        assert!(svc.apply(old, false, None).is_err());
    }

    #[test]
    fn a_wider_mode_moves_the_monitor_on_its_right() {
        // A VM with two heads: Virtual-1 1280x800 at 0,0, Virtual-2 1024x768
        // at its right; the menu picks 1400x1050 for Virtual-1.
        let cfgs = parse_layout("Virtual-1=1280x800@60*1+0+0+p;Virtual-2=1024x768@60*1+1280+0").unwrap();
        let out = changed(cfgs, 1.0, "Virtual-1", |c| resize(c, "Virtual-1", 1400, 1050)).unwrap();
        assert_eq!((out[0].w, out[0].h, out[0].x, out[0].y), (1400, 1050, 0, 0));
        assert_eq!((out[1].x, out[1].y), (1400, 0));
        // Narrower: no gap left either.
        let out = changed(out, 1.0, "Virtual-1", |c| resize(c, "Virtual-1", 1024, 768)).unwrap();
        assert_eq!(out[1].x, 1024);
        assert!(changed(out, 1.0, "HDMI-9", |_| {}).is_err());
    }

    #[test]
    fn snap_attaches_without_overlap() {
        // Dropped a bit right of and below the first one: goes to its right edge.
        let mut r = vec![Rect { x: 0, y: 0, w: 100, h: 60 }, Rect { x: 130, y: 5, w: 80, h: 50 }];
        snap(&mut r, 1);
        assert_eq!(r[1], Rect { x: 100, y: 0, w: 80, h: 50 });
        // Dropped over it: pushed to the closest free side.
        let mut r = vec![Rect { x: 0, y: 0, w: 100, h: 60 }, Rect { x: 10, y: 40, w: 80, h: 50 }];
        snap(&mut r, 1);
        assert_eq!((r[1].x, r[1].y), (10, 60));
        assert!(!r[0].overlaps(&r[1]));
        // To the left: everything shifts to stay at 0,0.
        let mut r = vec![Rect { x: 0, y: 0, w: 100, h: 60 }, Rect { x: -90, y: 0, w: 80, h: 50 }];
        snap(&mut r, 1);
        assert_eq!(r[1], Rect { x: 0, y: 0, w: 80, h: 50 });
        assert_eq!(r[0].x, 80);
        // A single output goes home.
        let mut r = vec![Rect { x: 50, y: 7, w: 100, h: 60 }];
        snap(&mut r, 0);
        assert_eq!((r[0].x, r[0].y), (0, 0));
    }

    #[test]
    fn dpi_snaps_to_a_preset_within_one_percent() {
        // Xft.dpi 154 → 1.6042 (the bar rounds it to 1.604).
        assert_eq!(snap_dpi(154.0 / 96.0), 1.6);
        assert_eq!(snap_dpi(1.604), 1.6);
        assert_eq!(snap_dpi(1.0), 1.0);
        assert_eq!(snap_dpi(1.255), 1.25);
        // Too far from any preset: kept.
        assert_eq!(snap_dpi(1.75), 1.75);
        assert_eq!(snap_dpi(1.4), 1.4);
        // With the snapped DPI the panel is untouched and the external is D/1.
        let d = snap_dpi(1.604);
        assert_eq!(transform_for(d, 1.6), 1.0);
        assert_eq!(transform_for(d, 1.0), 1.6);
        // Anything within 1 % of 1 is exactly 1 (no transform, no filter).
        assert_eq!(transform_for(1.604, 1.6), 1.0);
        assert_eq!(transform_for(1.0, 1.009), 1.0);
        assert!((transform_for(1.0, 1.02) - 1.0 / 1.02).abs() < 1e-9);
        assert_eq!(scale_arg(1.0025), "1x1");
        assert_eq!(scale_arg(1.6), "1.6000x1.6000");
        // The transform the old DPI left on the panel reads as scale 1.6.
        assert_eq!(user_scale(1.6, 1.002487), 1.6);
        assert_eq!(user_scale(1.6, 1.603989), 1.0);
    }

    #[test]
    fn near_miss_transforms_need_a_fix() {
        let ok = vec![edp(Some((0, 321, 2560, 1600, 1.0)), true), hdmi(Some((2560, 0, 4096, 2304, 1.600006)), false)];
        assert!(!needs_fix(&ok, 1.6));
        let blurry = vec![edp(Some((0, 321, 2567, 1604, 1.002487)), true)];
        assert!(needs_fix(&blurry, 1.6));
        let off = vec![hdmi(Some((2567, 0, 4106, 2310, 1.603989)), false)];
        assert!(needs_fix(&off, 1.6));
        // A disabled output doesn't count.
        assert!(!needs_fix(&[edp(None, false)], 1.6));
    }

    #[test]
    fn layout_keeps_the_primary_and_reads_old_strings() {
        let mut a = cfg("eDP-1", 2560, 1600, 1.6, 0, 321);
        a.primary = true;
        let b = cfg("HDMI-1-0", 2560, 1440, 1.0, 2560, 0);
        let s = format_layout(&[a.clone(), b.clone()]);
        assert_eq!(s, "HDMI-1-0=2560x1440@60.00*1+2560+0;eDP-1=2560x1600@60.00*1.6+0+321+p");
        let back = parse_layout(&s).unwrap();
        assert!(back.contains(&a) && back.contains(&b));
        // The string saved before this change: no primary anywhere.
        let old = parse_layout("HDMI-1-0=2560x1440@144.00*1+2567+0;eDP-1=2560x1600@240.00*1.6+0+321").unwrap();
        assert_eq!(old.len(), 2);
        assert!(old.iter().all(|c| !c.primary));
        assert_eq!((old[0].x, old[1].y), (2567, 321));
        for bad in ["a=1x1@60*1+0+0+q", "a=1x1@60*1+0+0+p+p"] {
            assert!(parse_layout(bad).is_none(), "{bad}");
        }
        // xrandr gets --primary on the marked one.
        let args = xrandr_args(&[a, b], 1.6).join(" ");
        assert!(args.contains("--pos 0x321 --primary"), "{args}");
        assert_eq!(args.matches("--primary").count(), 1);
    }

    #[test]
    fn store_keeps_one_layout_per_set_of_outputs() {
        let old = "HDMI-1-0=2560x1440@144.00*1+2567+0;eDP-1=2560x1600@240.00*1.6+0+321";
        let store = parse_store(old);
        assert_eq!(store.len(), 1);
        assert_eq!(format_store(&store), old);
        // Laptop alone: added next to it.
        let alone = vec![cfg("eDP-1", 1920, 1200, 1.25, 0, 0)];
        let store = merge_store(&store, &alone);
        assert_eq!(store.len(), 2);
        // Same outputs again: replaced, and it moves to the end.
        let mut both = parse_layout(old).unwrap();
        both[0].x = 2560;
        let store = merge_store(&store, &both);
        assert_eq!(store.len(), 2);
        assert_eq!(store[0], alone);
        assert_eq!(store[1][0].x, 2560);
        let s = format_store(&store);
        assert_eq!(parse_store(&s), store);
        // A broken layout is skipped, the rest still read.
        assert_eq!(parse_store(&format!("garbage|{old}")).len(), 1);
        assert!(parse_store("").is_empty());
        // Bounded.
        let mut st = Vec::new();
        for i in 0..20 {
            st = merge_store(&st, &[cfg(&format!("DP-{i}"), 800, 600, 1.0, 0, 0)]);
        }
        assert_eq!(st.len(), STORE_MAX);
        assert_eq!(st.last().unwrap()[0].name, "DP-19");
    }

    #[test]
    fn saved_layout_must_match_connected_outputs() {
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2560+0;eDP-1=2560x1600@240.00*1.6+0+321+p|eDP-1=1920x1200@60.00*1.25+0+0");
        let both = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true), hdmi(None, false)];
        assert_eq!(match_layout(&both, &store).unwrap().len(), 2);
        let alone = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true)];
        assert_eq!(match_layout(&alone, &store).unwrap()[0].w, 1920);
        // Mode the monitor doesn't have: no match.
        let store = parse_store("eDP-1=1280x720@60.00*1+0+0");
        assert!(match_layout(&alone, &store).is_none());
    }

    #[test]
    fn only_a_vanished_external_waits() {
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let both = v(&["HDMI-1-0", "eDP-1"]);
        assert_eq!(vanished(Some(&both), &v(&["eDP-1"])), v(&["HDMI-1-0"]));
        assert!(vanished(Some(&both), &both).is_empty());
        // Plugging in, the first look and the panel going away don't wait.
        assert!(vanished(Some(&v(&["eDP-1"])), &both).is_empty());
        assert!(vanished(None, &v(&["eDP-1"])).is_empty());
        assert!(vanished(Some(&both), &v(&["HDMI-1-0"])).is_empty());
    }

    #[test]
    fn startup_fixes_the_blurry_layout_and_closes_the_seam() {
        // One layout: panel 2567x1604 (t 1.0025), HDMI 4106x2310.
        let outs = vec![
            edp(Some((0, 321, 2567, 1604, 1.002487)), true),
            hdmi(Some((2567, 0, 4106, 2310, 1.603989)), false),
        ];
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2567+0;eDP-1=2560x1600@240.00*1.6+0+321");
        let plan = hotplug_plan(&outs, &[], &store, &[], snap_dpi(1.604), true);
        let cfgs = plan.apply.expect("applies");
        let e = cfgs.iter().find(|c| c.name == "eDP-1").unwrap();
        let h = cfgs.iter().find(|c| c.name == "HDMI-1-0").unwrap();
        assert_eq!((e.scale, e.x, e.y, e.primary), (1.6, 0, 321, true));
        // The 7 px seam from the 2567 px framebuffer is closed.
        assert_eq!((h.scale, h.x, h.y, h.primary), (1.0, 2560, 0, false));
        let args = xrandr_args(&cfgs, 1.6).join(" ");
        assert!(args.contains("--output eDP-1 --mode 2560x1600 --rate 240.00 --scale 1x1 --pos 0x321 --primary"), "{args}");
        assert!(args.contains("--output HDMI-1-0 --mode 2560x1440 --rate 144.00 --scale 1.6000x1.6000 --pos 2560x0"), "{args}");
        // Tidied and with a primary: the store gets the corrected one.
        assert!(plan.save);
        // Same layout already right: nothing to do.
        let fixed = vec![
            edp(Some((0, 321, 2560, 1600, 1.0)), true),
            hdmi(Some((2560, 0, 4096, 2304, 1.600006)), false),
        ];
        let store = parse_store(&format_layout(&cfgs));
        assert_eq!(hotplug_plan(&fixed, &[], &store, &[], 1.6, true), Plan::default());
    }

    #[test]
    fn hotplug_applies_the_saved_layout_for_the_new_set() {
        // HDMI plugged in with the session open: the laptop alone was enabled.
        let outs = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true), hdmi(None, false)];
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2560+0+p;eDP-1=2560x1600@240.00*1.6+0+321");
        let plan = hotplug_plan(&outs, &[], &store, &[], 1.6, true);
        let cfgs = plan.apply.unwrap();
        assert_eq!(format_layout(&cfgs), format_layout(&store[0]));
        // The saved primary wins over the panel.
        assert!(cfgs.iter().find(|c| c.name == "HDMI-1-0").unwrap().primary);
        assert!(!plan.save);
        // Nothing changed in the set: no re-apply (a fresh arrangement isn't undone).
        let plan = hotplug_plan(&outs, &[], &store, &[], 1.6, false);
        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn unknown_monitor_extends_right_at_scale_one() {
        let projector = out("DP-3", vec![mode(20, 1920, 1080, 60.0), mode(21, 3840, 2160, 30.0)], None, false);
        let outs = vec![
            edp(Some((0, 321, 2560, 1600, 1.0)), true),
            hdmi(Some((2560, 0, 4096, 2304, 1.6)), false),
            projector,
        ];
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2560+0;eDP-1=2560x1600@240.00*1.6+0+321+p");
        let plan = hotplug_plan(&outs, &[], &store, &[], 1.6, true);
        let cfgs = plan.apply.unwrap();
        let p = cfgs.iter().find(|c| c.name == "DP-3").unwrap();
        // Preferred mode (not the largest), right of the HDMI, top-aligned with it.
        assert_eq!((p.w, p.h, p.scale, p.x, p.y, p.primary), (1920, 1080, 1.0, 2560 + 4096, 0, false));
        assert!(cfgs.iter().find(|c| c.name == "eDP-1").unwrap().primary);
        assert!(plan.save);
        assert_eq!(transform_for(1.6, p.scale), 1.6);
    }

    #[test]
    fn unplugging_turns_the_ghost_off_and_keeps_a_primary() {
        // HDMI was primary and is gone; X still has its CRTC.
        let outs = vec![edp(Some((0, 321, 2560, 1600, 1.0)), false)];
        let ghosts = vec!["HDMI-1-0".to_string()];
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2560+0+p;eDP-1=2560x1600@240.00*1.6+0+321");
        let plan = hotplug_plan(&outs, &ghosts, &store, &[], 1.6, true);
        assert_eq!(plan.off, ghosts);
        let cfgs = plan.apply.unwrap();
        // The panel becomes primary and goes back to 0,0.
        assert_eq!((cfgs[0].x, cfgs[0].y, cfgs[0].primary), (0, 0, true));
        assert!(!plan.save);
        // Later events with the same set: the ghost (if still there) and nothing else.
        let ok = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true)];
        assert_eq!(hotplug_plan(&ok, &[], &store, &[], 1.6, false), Plan::default());
        assert_eq!(hotplug_plan(&ok, &ghosts, &store, &[], 1.6, false).off, ghosts);
        // Same set but no primary any more: only that gets fixed.
        let lost = vec![edp(Some((0, 0, 2560, 1600, 1.0)), false)];
        assert!(hotplug_plan(&lost, &[], &store, &[], 1.6, false).apply.unwrap()[0].primary);
    }

    #[test]
    fn a_rotated_output_sits_in_the_layout_on_its_side() {
        let mut tall = cfg("HDMI-A-1", 1920, 1080, 1.0, 1600, 0);
        tall.turned = true;
        let c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 0), tall];
        assert_eq!(rects(&c, 1.0)[1], Rect { x: 1600, y: 0, w: 1080, h: 1920 });
        // The panel at 2x: the rotated neighbour follows its new edge.
        let old = rects(&c, 1.0)[0];
        let mut c = c;
        c[0].scale = 2.0;
        let mut r = rects(&c, 1.0);
        reflow(&mut r, 0, old);
        assert_eq!((r[1].x, r[1].w, r[1].h), (1280, 1080, 1920));
    }

    #[test]
    fn sinks_only_take_scale_d() {
        let sinks = vec!["HDMI-1-0".to_string()];
        // HDMI right of the panel at scale 1: D, same spot, still touching.
        let mut c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 321), cfg("HDMI-1-0", 2560, 1440, 1.0, 2560, 0)];
        assert!(clamp_sinks(&mut c, &sinks, 1.6));
        assert_eq!((c[1].scale, c[1].x, c[1].y), (1.6, 2560, 0));
        assert_eq!(rects(&c, 1.6)[1], Rect { x: 2560, y: 0, w: 2560, h: 1440 });
        assert!(xrandr_args(&c, 1.6).join(" ").contains("--output HDMI-1-0 --mode 2560x1440 --rate 60.00 --scale 1x1"));
        // Already D: nothing.
        assert!(!clamp_sinks(&mut c, &sinks, 1.6));
        // HDMI left of the panel: it shrinks and the panel follows its edge.
        let mut c = vec![cfg("HDMI-1-0", 2560, 1440, 1.0, 0, 0), cfg("eDP-1", 2560, 1600, 1.6, 4096, 0)];
        clamp_sinks(&mut c, &sinks, 1.6);
        assert_eq!((c[0].x, c[1].x), (0, 2560));
        // Not a sink: any scale stays.
        let mut c = vec![cfg("DP-1", 1920, 1080, 1.25, 0, 0)];
        assert!(!clamp_sinks(&mut c, &sinks, 1.6));
        assert_eq!(c[0].scale, 1.25);
    }

    #[test]
    fn hotplug_puts_sinks_at_scale_d() {
        let sinks = vec!["HDMI-1-0".to_string()];
        // Another layout: HDMI at scale 1 (transform 1.6), saved like that.
        let outs = vec![
            edp(Some((0, 321, 2560, 1600, 1.0)), true),
            hdmi(Some((2560, 0, 4096, 2304, 1.600006)), false),
        ];
        let store = parse_store("HDMI-1-0=2560x1440@144.00*1+2560+0;eDP-1=2560x1600@240.00*1.6+0+321+p");
        let plan = hotplug_plan(&outs, &[], &store, &sinks, 1.6, true);
        let cfgs = plan.apply.expect("fixes the cropped HDMI");
        let h = cfgs.iter().find(|c| c.name == "HDMI-1-0").unwrap();
        assert_eq!((h.scale, h.x, h.y), (1.6, 2560, 0));
        assert!(xrandr_args(&cfgs, 1.6).join(" ").contains("--output HDMI-1-0 --mode 2560x1440 --rate 144.00 --scale 1x1 --pos 2560x0"));
        // The saved layout is rewritten with D.
        assert!(plan.save);
        // Once applied and saved: nothing more.
        let fixed = vec![
            edp(Some((0, 321, 2560, 1600, 1.0)), true),
            hdmi(Some((2560, 0, 2560, 1440, 1.0)), false),
        ];
        let store = parse_store(&format_layout(&cfgs));
        assert_eq!(hotplug_plan(&fixed, &[], &store, &sinks, 1.6, true), Plan::default());
        assert_eq!(hotplug_plan(&fixed, &[], &store, &sinks, 1.6, false), Plan::default());
        // Same set of outputs but a sink got a transform anyway: put back, not saved.
        let plan = hotplug_plan(&outs, &[], &store, &sinks, 1.6, false);
        assert_eq!(plan.apply.unwrap().iter().find(|c| c.name == "HDMI-1-0").unwrap().scale, 1.6);
        assert!(!plan.save);
        // An unknown monitor on a sink extends with D, not 1.
        let new = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true), hdmi(None, false)];
        let plan = hotplug_plan(&new, &[], &[], &sinks, 1.6, true);
        let h = plan.apply.unwrap().into_iter().find(|c| c.name == "HDMI-1-0").unwrap();
        assert_eq!((h.scale, h.x, h.y), (1.6, 2560, 0));
        assert!(plan.save);
        // No sinks (dGPU mode): scale 1 as before.
        let plan = hotplug_plan(&new, &[], &[], &[], 1.6, true);
        assert_eq!(plan.apply.unwrap().iter().find(|c| c.name == "HDMI-1-0").unwrap().scale, 1.0);
    }

    #[test]
    fn tidy_closes_only_small_seams() {
        let mut c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 321), cfg("HDMI-1-0", 2560, 1440, 1.0, 2567, 0)];
        tidy(&mut c, 1.6);
        assert_eq!((c[1].x, c[1].y, c[0].y), (2560, 0, 321));
        // A real gap (the user's arrangement) stays.
        let mut c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 0), cfg("HDMI-1-0", 1920, 1080, 1.0, 2900, 0)];
        tidy(&mut c, 1.6);
        assert_eq!(c[1].x, 2900);
        // Below, with a seam.
        let mut c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 0), cfg("DP-1", 1600, 1000, 1.6, 0, 1604)];
        tidy(&mut c, 1.6);
        assert_eq!(c[1].y, 1600);
        // Alone, moved home.
        let mut c = vec![cfg("eDP-1", 2560, 1600, 1.6, 0, 321)];
        tidy(&mut c, 1.6);
        assert_eq!((c[0].x, c[0].y), (0, 0));
    }

    #[test]
    fn prime_sinks_are_the_secondary_providers_outputs() {
        let p = |name: &str, sink: bool, outs: &[&str]| Provider {
            name: name.into(),
            sink_output: sink,
            outputs: outs.iter().map(|s| s.to_string()).collect(),
        };
        // Hybrid MUX: X on the Radeon (modesetting), the discrete GPU's HDMI is a sink.
        let hybrid = vec![
            p("modesetting", true, &["eDP-1", "DP-1", "DP-2"]),
            p("NVIDIA-G0", true, &["HDMI-1-0", "DP-1-0"]),
        ];
        assert_eq!(prime_sink_outputs(&hybrid), vec!["HDMI-1-0", "DP-1-0"]);
        // dGPU MUX: X on the NVIDIA, nothing goes through PRIME.
        assert!(prime_sink_outputs(&[p("NVIDIA-0", false, &["eDP-1-1", "HDMI-1-1"])]).is_empty());
        // A secondary GPU that can only offload doesn't show anything.
        assert!(prime_sink_outputs(&[p("modesetting", true, &["eDP-1"]), p("offload", false, &["X-1"])]).is_empty());
        assert!(prime_sink_outputs(&[]).is_empty());
    }

    /// `scripts/dev/cargo-prueba test --lib prime_sinks_live -- --ignored --nocapture` on the session.
    #[test]
    #[ignore]
    fn prime_sinks_live() {
        let (c, screen) = x11rb::connect(None).unwrap();
        let root = c.setup().roots[screen].root;
        let providers = read_providers(&c, root).unwrap();
        println!("{providers:?}\nsinks: {:?}", prime_sink_outputs(&providers));
    }

    #[test]
    fn internal_by_prefix() {
        for n in ["eDP-1", "eDP-1-1", "eDP1", "LVDS-1", "DSI-1"] {
            assert!(is_internal(n), "{n}");
        }
        for n in ["HDMI-1-0", "HDMI-A-1", "DP-1", "DP-1-1", "DisplayPort-0", "xroot-0"] {
            assert!(!is_internal(n), "{n}");
        }
    }

    /// Outputs that take what `set_outputs` sends, after `fails` refusals;
    /// `stuck`: the compositor says yes and changes nothing; `partial`: the
    /// next request takes that many outputs and then fails. `seen`: what
    /// the `watch` file held at each request. `ignores`: an output that
    /// says yes to its rule and keeps what it had; `keeps_primary`: a
    /// request without a primary leaves the old one (no `--noprimary`).
    #[derive(Default)]
    pub(super) struct Fake {
        pub outs: Vec<Output>,
        pub fails: u32,
        pub stuck: bool,
        pub partial: Option<usize>,
        pub watch: Option<std::path::PathBuf>,
        pub seen: Vec<Option<String>>,
        pub ignores: Option<String>,
        pub keeps_primary: bool,
        /// Like Hyprland, which answers a rule before it applies it: this
        /// many reads after a request still show the outputs from before.
        pub lag: u32,
        /// Reads left before `staged` shows.
        late: u32,
        staged: Option<Vec<Output>>,
        /// Sent one output at a time, like Hyprland.
        pub hyprland: bool,
        /// Two enabled outputs were ever shown on top of each other.
        pub overlapped: bool,
    }

    impl Fake {
        pub fn read(&mut self) -> Vec<Output> {
            if self.late > 0 {
                self.late -= 1;
            } else if let Some(s) = self.staged.take() {
                self.outs = s;
            }
            self.check_overlap();
            self.outs.clone()
        }

        fn check_overlap(&mut self) {
            let on: Vec<&Output> = self.outs.iter().filter(|o| o.enabled).collect();
            for (n, a) in on.iter().enumerate() {
                for b in &on[n + 1..] {
                    if a.x < b.x + b.w as i32 && b.x < a.x + a.w as i32 && a.y < b.y + b.h as i32 && b.y < a.y + a.h as i32 {
                        self.overlapped = true;
                    }
                }
            }
        }

        pub fn apply(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
            if self.lag == 0 {
                let result = self.request(cfgs);
                self.check_overlap();
                return result;
            }
            // Taken on top of what is already on its way, shown later.
            let next = self.staged.take().unwrap_or_else(|| self.outs.clone());
            let shown = std::mem::replace(&mut self.outs, next);
            let result = self.request(cfgs);
            self.staged = Some(std::mem::replace(&mut self.outs, shown));
            self.late = self.lag;
            result
        }

        fn request(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
            if let Some(p) = &self.watch {
                self.seen.push(std::fs::read_to_string(p).ok());
            }
            if let Some(n) = self.partial.take() {
                self.take(&cfgs[..n.min(cfgs.len())])?;
                return Err("fake: the next rule failed".into());
            }
            if self.fails > 0 {
                self.fails -= 1;
                return Err("fake: busy".into());
            }
            if self.stuck {
                return Ok(());
            }
            self.take(cfgs)
        }

        fn take(&mut self, cfgs: &[OutCfg]) -> Result<(), String> {
            for c in cfgs.iter().filter(|c| self.ignores.as_ref() != Some(&c.name)) {
                let o = self.outs.iter_mut().find(|o| o.name == c.name).ok_or("fake: no output")?;
                let m = o
                    .modes
                    .iter()
                    .filter(|m| (m.w, m.h) == (c.w, c.h) && c.mode.as_ref().is_none_or(|n| *n == m.name))
                    .min_by(|a, b| (a.rate - c.rate).abs().total_cmp(&(b.rate - c.rate).abs()))
                    .ok_or("fake: no such mode")?;
                o.mode = Some(m.id);
                o.enabled = true;
                (o.x, o.y) = (c.x, c.y);
                o.transform = transform_for(dpi(), c.scale);
                (o.w, o.h) = c.logical(dpi());
            }
            // Like xrandr with `--primary` / `--noprimary` (Hyprland has no
            // primary).
            if !self.hyprland && !cfgs.is_empty() && !(self.keeps_primary && !cfgs.iter().any(|c| c.primary)) {
                for o in &mut self.outs {
                    o.primary = cfgs.iter().any(|c| c.name == o.name && c.primary);
                }
            }
            Ok(())
        }
    }

    struct Marker(std::path::PathBuf);

    impl Drop for Marker {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// The service on fake outputs: the panel at 1920x1200 after a change
    /// whose snapshot (2560x1600) is pending and on disk.
    fn reverting(fails: u32) -> (Svc, Marker, Vec<OutCfg>) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "nosbar-outputs-pending-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let d = dpi();
        let mut panel = edp(Some((0, 0, 1920, 1200, 1.0)), true);
        panel.mode = Some(2);
        let mut snap = vec![cfg("eDP-1", 2560, 1600, d, 0, 0)];
        snap[0].rate = 240.0;
        snap[0].primary = true;
        let svc = Svc {
            conn: None,
            outs: Vec::new(),
            ghosts: Vec::new(),
            sinks: Vec::new(),
            pending: Some((snap.clone(), Instant::now())),
            revert_tries: 0,
            marker: Some(path.clone()),
            error: None,
            store: None,
            store_seq: 0,
            connected: None,
            unplug: None,
            lasting: false,
            fake: Some(Fake { outs: vec![panel], fails, ..Fake::default() }),
        };
        svc.write_pending(&snap).unwrap();
        (svc, Marker(path), snap)
    }

    fn panel_mode(svc: &Svc) -> (u16, u16) {
        let m = svc.fake.as_ref().unwrap().outs[0].current().unwrap();
        (m.w, m.h)
    }

    #[test]
    fn a_failing_revert_keeps_the_snapshot_on_disk_and_retries() {
        let (mut svc, marker, snap) = reverting(u32::MAX);
        // Past the quick retries too: never dropped, only spaced out.
        for tries in 1..=8u8 {
            svc.revert();
            let (kept, due) = svc.pending.clone().expect("still pending");
            assert_eq!(kept, snap);
            assert!(marker.0.exists(), "try {tries}: the marker must stay");
            assert_eq!(svc.revert_tries, tries);
            let wait = due.saturating_duration_since(Instant::now());
            assert!(wait > retry_delay(tries) - Duration::from_secs(1) && wait <= retry_delay(tries));
        }
        assert!(retry_delay(8) >= Duration::from_secs(30));
        assert_eq!(panel_mode(&svc), (1920, 1200));
        // The output takes it at last: back, verified, marker gone.
        svc.fake.as_mut().unwrap().fails = 0;
        svc.revert();
        assert!(svc.pending.is_none());
        assert!(!marker.0.exists());
        assert_eq!(panel_mode(&svc), (2560, 1600));
        assert_eq!(svc.revert_tries, 0);
    }

    #[test]
    fn a_revert_counts_only_once_a_read_shows_it() {
        let (mut svc, marker, _) = reverting(0);
        svc.fake.as_mut().unwrap().stuck = true;
        svc.revert();
        assert!(svc.pending.is_some() && marker.0.exists());
        svc.fake.as_mut().unwrap().stuck = false;
        svc.revert();
        assert!(svc.pending.is_none() && !marker.0.exists());
    }

    #[test]
    fn a_leftover_marker_stays_until_its_snapshot_is_back() {
        let (mut svc, marker, snap) = reverting(1);
        // As after a restart: no countdown in memory, only the marker.
        svc.pending = None;
        svc.revert_leftover();
        assert!(marker.0.exists(), "cleared before the snapshot was back");
        assert_eq!(svc.pending.as_ref().map(|p| &p.0), Some(&snap));
        svc.revert();
        assert!(!marker.0.exists());
        assert_eq!(panel_mode(&svc), (2560, 1600));
        // Nothing to put back (none of its outputs left): no marker kept.
        let (mut svc, marker, _) = reverting(0);
        svc.pending = None;
        svc.fake.as_mut().unwrap().outs[0].name = "eDP-2".into();
        svc.revert_leftover();
        assert!(svc.pending.is_none() && !marker.0.exists());
        // Unreadable outputs are not an unplug: kept for a retry.
        let (mut svc, marker, _) = reverting(0);
        svc.pending = None;
        svc.fake.as_mut().unwrap().outs.clear();
        svc.revert_leftover();
        assert!(svc.pending.is_some() && marker.0.exists());
    }

    #[test]
    fn a_rotated_output_keeps_its_side_in_the_published_state() {
        let state = json!({
            "dpi": 1.0,
            "layout": "DP-1=2560x1440@60.00*1+0+0+p;HDMI-A-1=1920x1080@60.00*1+1440+0",
            "outputs": [{"name": "DP-1", "turned": true}, {"name": "HDMI-A-1", "turned": false}],
        });
        let (cfgs, dpi) = state_configs(&state).unwrap();
        assert!(cfgs[0].turned && !cfgs[1].turned);
        // DP-1 stands on its side (1440 wide): at 2x it is 720 wide and
        // HDMI-A-1, which touched its right edge, moves along.
        let moved = changed(cfgs, dpi, "DP-1", |c| c.scale = 2.0).unwrap();
        assert_eq!((moved[1].x, moved[1].y), (720, 0));
        // An older state without `turned`: as before, not rotated.
        let old = json!({"dpi": 1.0, "layout": "DP-1=2560x1440@60.00*1+0+0"});
        assert!(!state_configs(&old).unwrap().0[0].turned);
    }

    #[test]
    fn a_custom_named_mode_keeps_its_randr_name() {
        let mut o = hdmi(Some((0, 0, 1920, 1080, 1.0)), true);
        o.modes.push(Mode { id: 12, name: "1600x900_60.00".into(), w: 1600, h: 900, rate: 59.95 });
        o.modes.push(Mode { id: 13, name: "1280x720@50".into(), w: 1280, h: 720, rate: 50.0 });
        o.modes.push(Mode { id: 14, name: "1280x720@60".into(), w: 1280, h: 720, rate: 60.0 });
        let outs = vec![o];
        // The menu's row: its name goes to xrandr whatever the size says.
        let mut c = vec![cfg("HDMI-1-0", 1600, 900, 1.0, 0, 0)];
        c[0].mode = Some("1600x900_60.00".into());
        assert!(xrandr_args(&c, 1.0).join(" ").contains("--mode 1600x900_60.00 --rate 60.00"));
        // Any other path: a size not called WxH gets the output's name for
        // it, nearest refresh first; WxH stays WxH.
        let mut c = vec![cfg("HDMI-1-0", 1280, 720, 1.0, 0, 0), cfg("HDMI-1-0", 1920, 1080, 1.0, 0, 0), cfg("DP-9", 800, 600, 1.0, 0, 0)];
        name_modes(&mut c, &outs);
        assert_eq!(c[0].mode.as_deref(), Some("1280x720@60"));
        assert_eq!(c[1].mode, None);
        assert_eq!(c[2].mode, None);
        // And what a read shows is checked by that name.
        let mut fake = Fake { outs: outs.clone(), ..Fake::default() };
        let mut want = vec![cfg("HDMI-1-0", 1600, 900, dpi(), 0, 0)];
        want[0].mode = Some("1600x900_60.00".into());
        want[0].rate = 59.95;
        assert!(!shows(&want, &fake.outs, dpi()));
        fake.apply(&want).unwrap();
        assert!(shows(&want, &fake.outs, dpi()));
        want[0].mode = Some("1600x900".into());
        assert!(!shows(&want, &fake.outs, dpi()));
    }

    /// The service on fake `outs`, nothing pending, its marker in a file of
    /// its own (gone with the `Marker`).
    fn on_fake(outs: Vec<Output>) -> (Svc, Marker) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "nosbar-outputs-fake-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut svc = Svc {
            conn: None,
            outs: Vec::new(),
            ghosts: Vec::new(),
            sinks: Vec::new(),
            pending: None,
            revert_tries: 0,
            marker: Some(path.clone()),
            error: None,
            store: None,
            store_seq: 0,
            connected: None,
            unplug: None,
            lasting: false,
            fake: Some(Fake { outs, watch: Some(path.clone()), ..Fake::default() }),
        };
        svc.read();
        (svc, Marker(path))
    }

    fn mode_of(svc: &Svc, name: &str) -> String {
        let o = svc.fake.as_ref().unwrap().outs.iter().find(|o| o.name == name).unwrap();
        o.current().unwrap().name.clone()
    }

    /// Panel 2560x1600 left of a 2560x1440 HDMI, and a change of both.
    fn two_outputs() -> (Svc, Marker, Vec<OutCfg>, Vec<OutCfg>) {
        let (svc, marker) = on_fake(vec![
            edp(Some((0, 0, 2560, 1600, 1.0)), true),
            hdmi(Some((2560, 0, 2560, 1440, 1.0)), false),
        ]);
        let before = svc.configs();
        let d = dpi();
        let mut want = vec![cfg("eDP-1", 1920, 1200, d, 0, 0), cfg("HDMI-1-0", 1920, 1080, d, 1920, 0)];
        want[0].primary = true;
        (svc, marker, before, want)
    }

    #[test]
    fn the_snapshot_is_on_disk_before_the_first_change() {
        let (mut svc, marker, before, want) = two_outputs();
        svc.apply(want.clone(), true, None).unwrap();
        let seen = &svc.fake.as_ref().unwrap().seen;
        assert_eq!(seen[0].as_deref(), Some(format_pending(&before).as_str()));
        assert!(svc.pending.is_some() && marker.0.exists());
        // Without a countdown the marker only covers the change itself.
        let (mut svc, marker, before, want) = two_outputs();
        svc.apply(want, false, None).unwrap();
        assert_eq!(svc.fake.as_ref().unwrap().seen[0].as_deref(), Some(format_pending(&before).as_str()));
        assert!(svc.pending.is_none() && !marker.0.exists());
    }

    #[test]
    fn a_partial_failure_goes_back_through_the_checked_revert() {
        // The panel took its rule, the HDMI's failed: both back, checked.
        let (mut svc, marker, _, want) = two_outputs();
        svc.fake.as_mut().unwrap().partial = Some(1);
        assert!(svc.apply(want.clone(), true, None).is_err());
        assert_eq!(mode_of(&svc, "eDP-1"), "2560x1600");
        assert!(svc.pending.is_none() && !marker.0.exists());
        // Going back fails too: kept pending and on disk, and retried.
        let (mut svc, marker, before, want) = two_outputs();
        let fake = svc.fake.as_mut().unwrap();
        fake.partial = Some(1);
        fake.fails = 1;
        assert!(svc.apply(want.clone(), true, None).is_err());
        assert_eq!(mode_of(&svc, "eDP-1"), "1920x1200");
        assert_eq!(svc.pending.as_ref().map(|p| &p.0), Some(&before));
        assert_eq!(std::fs::read_to_string(&marker.0).unwrap(), format_pending(&before));
        assert_eq!(svc.revert_tries, 1);
        svc.revert();
        assert_eq!(mode_of(&svc, "eDP-1"), "2560x1600");
        assert!(svc.pending.is_none() && !marker.0.exists());
        // During an earlier countdown: back to the state it left, and the
        // countdown (with the oldest snapshot) goes on.
        let (mut svc, marker, before, want) = two_outputs();
        let mut first = before.clone();
        first[1].x = 2600;
        svc.apply(first.clone(), true, None).unwrap();
        let countdown = svc.pending.clone();
        svc.fake.as_mut().unwrap().partial = Some(1);
        assert!(svc.apply(want, true, None).is_err());
        assert_eq!(svc.pending, countdown);
        assert!(shows(&first, &svc.fake.as_ref().unwrap().outs, dpi()));
        assert_eq!(std::fs::read_to_string(&marker.0).unwrap(), format_pending(&before));
    }

    #[test]
    fn a_snapshot_keeps_the_randr_name_of_its_mode() {
        // Two modelines of one size and refresh: the output is on the custom one.
        let mut o = hdmi(Some((0, 0, 1920, 1080, 1.0)), true);
        o.modes.push(Mode { id: 15, name: "1920x1080_60.00".into(), w: 1920, h: 1080, rate: 60.0 });
        o.mode = Some(15);
        let (mut svc, marker) = on_fake(vec![o]);
        let before = svc.configs();
        assert_eq!(before[0].mode.as_deref(), Some("1920x1080_60.00"));
        let mut want = before.clone();
        (want[0].w, want[0].h, want[0].rate, want[0].mode) = (2560, 1440, 144.0, None);
        svc.apply(want, true, None).unwrap();
        let text = std::fs::read_to_string(&marker.0).unwrap();
        assert!(text.ends_with("\nHDMI-1-0=1920x1080_60.00"), "{text}");
        assert_eq!(parse_pending(&text), Some(before.clone()));
        // A twin of the same size and refresh is not the snapshot.
        let mut twin = svc.fake.as_ref().unwrap().outs.clone();
        twin[0].mode = Some(11);
        assert!(!shows(&before, &twin, dpi()));
        // Back after a restart (from disk): the custom one, not 1920x1080.
        svc.pending = None;
        svc.revert_leftover();
        assert_eq!(mode_of(&svc, "HDMI-1-0"), "1920x1080_60.00");
        assert!(!marker.0.exists());
        // A marker from before the names still reads.
        assert_eq!(parse_pending(&format_layout(&before)).unwrap()[0].mode, None);
    }

    #[test]
    fn a_quarter_turned_crtc_stands_on_its_side() {
        use randr::Rotation as R;
        assert!(quarter_turn(R::ROTATE90) && quarter_turn(R::ROTATE270));
        assert!(quarter_turn(R::ROTATE90 | R::REFLECT_X));
        assert!(!quarter_turn(R::ROTATE0) && !quarter_turn(R::ROTATE180) && !quarter_turn(R::ROTATE0 | R::REFLECT_Y));
        // Read turned: the config knows, and the layout counts it portrait.
        let mut o = hdmi(Some((0, 0, 1440, 2560, 1.0)), true);
        o.mode = Some(10);
        o.turned = true;
        let c = o.config(1.0).unwrap();
        assert!(c.turned);
        assert_eq!(c.logical(1.0), (1440, 2560));
    }

    #[test]
    fn a_snapshot_that_cannot_be_written_changes_nothing() {
        let (mut svc, _marker, before, want) = two_outputs();
        // Its folder is a file: the snapshot can't go to disk.
        let file = svc.marker.clone().unwrap().with_extension("file");
        std::fs::write(&file, "").unwrap();
        svc.marker = Some(file.join("pending"));
        let result = svc.apply(want, true, None);
        let _ = std::fs::remove_file(&file);
        assert!(result.is_err());
        assert!(svc.fake.as_ref().unwrap().seen.is_empty(), "the outputs were asked to change");
        assert!(svc.pending.is_none() && svc.error.is_some());
        assert!(shows(&before, &svc.fake.as_ref().unwrap().outs, dpi()));
    }

    #[test]
    fn without_a_countdown_the_snapshot_stays_until_a_read_shows_every_output() {
        // The HDMI says yes and keeps its mode: the menu's change is not
        // done, and both go back while the snapshot is still on disk.
        let (mut svc, marker, before, want) = two_outputs();
        svc.fake.as_mut().unwrap().ignores = Some("HDMI-1-0".into());
        assert!(svc.apply(want, false, None).is_err());
        let seen = &svc.fake.as_ref().unwrap().seen;
        assert_eq!(seen.len(), 2, "the change, then putting it back");
        assert_eq!(seen[1].as_deref(), Some(format_pending(&before).as_str()));
        assert_eq!(mode_of(&svc, "eDP-1"), "2560x1600");
        assert!(svc.pending.is_none() && !marker.0.exists());
        // Every output took it: done, and only then the marker goes.
        let (mut svc, marker, _, want) = two_outputs();
        svc.apply(want.clone(), false, None).unwrap();
        assert!(shows(&want, &svc.fake.as_ref().unwrap().outs, dpi()));
        assert!(!marker.0.exists());
    }

    /// A 240 Hz panel on a Radeon: the EDID's mode (1125.28 MHz) and a generic one
    /// Xorg adds (1074.51 MHz) are both "2560x1600" at 240 Hz. By name and
    /// rate xrandr took the generic one and the panel stayed black.
    #[test]
    fn the_panels_own_mode_wins_over_a_generic_twin() {
        let modes = vec![
            mode(0x4e, 2560, 1600, 240.000268),
            mode(0x4d, 2560, 1600, 60.0),
            mode(0x4c, 2560, 1600, 240.000298),
        ];
        let mut o = out("eDP-1", modes, Some((0, 0, 2560, 1600, 1.0)), true);
        o.preferred = Some(0x4c);
        let sent = |mut c: OutCfg, rate: f64| {
            c.rate = rate;
            let mut c = vec![c];
            name_modes(&mut c, std::slice::from_ref(&o));
            xrandr_args(&c, 1.6).join(" ")
        };
        // A saved layout has no mode name; a snapshot of the session does.
        let saved = sent(cfg("eDP-1", 2560, 1600, 1.6, 0, 0), 240.0);
        assert!(saved.contains("--output eDP-1 --mode 0x4c "), "{saved}");
        let snapshot = sent(o.config(1.6).unwrap(), 240.0);
        assert!(snapshot.contains("--output eDP-1 --mode 0x4c "), "{snapshot}");
        // Another refresh of that size is still asked for by name.
        let slow = sent(cfg("eDP-1", 2560, 1600, 1.6, 0, 0), 60.0);
        assert!(slow.contains("--mode 2560x1600 --rate 60.00"), "{slow}");
    }

    #[test]
    fn a_neighbour_keeps_its_modeline_when_another_output_changes() {
        let state = json!({
            "dpi": 1.0,
            "layout": "DP-1=1920x1080@60.00*1+1920+0;eDP-1=1920x1080@60.00*1+0+0+p",
            "outputs": [{"name": "eDP-1", "mode_name": "1920x1080"}, {"name": "DP-1", "mode_name": "1920x1080_60.00"}],
        });
        let (cfgs, dpi) = state_configs(&state).unwrap();
        let moved = changed(cfgs, dpi, "eDP-1", |c| c.scale = 1.25).unwrap();
        let mut dp = hdmi(Some((1920, 0, 1920, 1080, 1.0)), false);
        dp.name = "DP-1".into();
        dp.modes.push(Mode { id: 15, name: "1920x1080_60.00".into(), w: 1920, h: 1080, rate: 60.0 });
        let mut sent = moved.clone();
        name_modes(&mut sent, &[dp]);
        let args = xrandr_args(&sent, dpi).join(" ");
        assert!(args.contains("--output DP-1 --mode 1920x1080_60.00 "), "{args}");
        // A state from before `mode_name`: no name, as before.
        let old = json!({"dpi": 1.0, "layout": "DP-1=1920x1080@60.00*1+0+0"});
        assert_eq!(state_configs(&old).unwrap().0[0].mode, None);
    }

    #[test]
    fn a_revert_puts_back_no_primary_and_checks_it() {
        let mut want = vec![cfg("eDP-1", 2560, 1600, 1.0, 0, 0)];
        let outs = vec![edp(Some((0, 0, 2560, 1600, 1.0)), true)];
        assert!(!primary_matches(&want, &outs));
        want[0].primary = true;
        assert!(primary_matches(&want, &outs));
        // Hyprland has no primary: only RandR reads are held to it.
        if crate::session::is_wayland() {
            return;
        }
        // No primary when the countdown started, one picked during it.
        let (mut svc, marker, _, _) = two_outputs();
        for o in &mut svc.fake.as_mut().unwrap().outs {
            o.primary = false;
        }
        svc.read();
        let before = svc.configs();
        let mut moved = before.clone();
        moved[1].x = 2600;
        svc.apply(moved.clone(), true, None).unwrap();
        moved[1].primary = true;
        svc.apply(moved, false, None).unwrap();
        // An X server that kept the primary: not counted as back.
        svc.fake.as_mut().unwrap().keeps_primary = true;
        svc.revert();
        assert!(svc.pending.is_some() && marker.0.exists());
        // `--noprimary` goes with it: back, and checked.
        svc.fake.as_mut().unwrap().keeps_primary = false;
        svc.revert();
        assert!(svc.pending.is_none() && !marker.0.exists());
        assert!(svc.fake.as_ref().unwrap().outs.iter().all(|o| !o.primary));
    }

    /// X makes a 1024 px CRTC at scale 1.25 820 wide
    /// (819.2 up), so the neighbour starts at 820, not 819.
    #[test]
    fn randr_sizes_a_fractional_crtc_up() {
        assert_eq!((x_size(1024, 0.8), x_size(768, 0.8)), (820, 615));
        assert_eq!(x_size(2560, 0.8), 2048);
        assert_eq!(x_size(1920, 1.0), 1920);
        assert_eq!(x_size(2560, 1.28), 3277);
        if crate::session::is_wayland() {
            return;
        }
        let mut cfgs = vec![cfg("Virtual-2", 1024, 768, 1.0, 0, 0), cfg("Virtual-1", 1280, 800, 1.0, 1024, 0)];
        let moved = changed(cfgs.clone(), 1.0, "Virtual-2", |c| c.scale = 1.25).unwrap();
        assert_eq!(moved[1].x, 820);
        // Turned: 615 wide.
        cfgs[0].turned = true;
        cfgs[1].x = 768;
        let moved = changed(cfgs, 1.0, "Virtual-2", |c| c.scale = 1.25).unwrap();
        assert_eq!(moved[1].x, 615);
    }

    /// Hyprland takes the nearest scale that gives a
    /// whole logical size (1024×768 at 1.5 is 1.6, at 1.25 is 1.33).
    #[test]
    fn hyprland_scales_are_the_ones_it_takes() {
        assert_eq!(hypr_scale(1024, 768, 1.5), 1.6);
        assert_eq!(hypr_scale(1024, 768, 1.25), 160.0 / 120.0);
        assert_eq!(hypr_scale(1024, 768, 160.0 / 120.0), 160.0 / 120.0);
        assert_eq!(hypr_scale(1024, 768, 1.0), 1.0);
        assert_eq!(hypr_scale(1600, 1000, 1.5), 1.6);
        assert_eq!(hypr_scale(2560, 1440, 1.25), 1.25);
        assert_eq!(hypr_scale(2560, 1440, 1.5), 1.6);
        assert_eq!(hypr_scales(1024, 768), vec![1.0, 160.0 / 120.0, 1.6, 2.0]);
        assert_eq!(hypr_scales(2560, 1600), vec![1.0, 1.25, 1.6, 2.0]);
        assert_eq!(hypr_scales(1920, 1080), SCALES.to_vec());
        // Its 1.3333334 reads back exact, 1.28 (an X11 transform) as before.
        assert_eq!(user_scale(1.0, 1.0 / 1.333_333_4), 160.0 / 120.0);
        assert_eq!(user_scale(1.6, 1.25), 1.28);
    }

    /// If Hyprland still took another scale, the neighbour goes against
    /// the size it really has: 1.5 asked, 1.6 taken, 640 not 683; and
    /// back at 1 the neighbour (touching again) returns to 1024.
    #[test]
    fn neighbours_follow_the_scale_hyprland_took() {
        let mut cfgs = vec![cfg("Virtual-2", 1024, 768, 1.5, 0, 0), cfg("Virtual-1", 1280, 800, 1.0, 683, 0)];
        let mut outs = vec![
            out("Virtual-2", vec![mode(1, 1024, 768, 60.0)], Some((0, 0, 640, 480, 1.0 / 1.6)), false),
            out("Virtual-1", vec![mode(2, 1280, 800, 60.0)], Some((683, 0, 1280, 800, 1.0)), false),
        ];
        let before = vec![cfg("Virtual-2", 1024, 768, 1.0, 0, 0), cfg("Virtual-1", 1280, 800, 1.0, 1024, 0)];
        // Still at 1 (the rule not applied yet): nothing to follow.
        let mut early = cfgs.clone();
        let mut late = outs.clone();
        late[0].transform = 1.0;
        assert!(!around_real(&mut early, &before, &late, 1.0));
        assert_eq!(early, cfgs);
        // At 1.6: Hyprland's own choice, the neighbour goes against it.
        assert!(around_real(&mut cfgs, &before, &outs, 1.0));
        assert_eq!((cfgs[0].scale, cfgs[1].x), (1.6, 640));
        // Nothing else to follow once they agree.
        outs[1].x = 640;
        assert!(!around_real(&mut cfgs, &before, &outs, 1.0));
        let back = changed(cfgs, 1.0, "Virtual-2", |c| c.scale = 1.0).unwrap();
        assert_eq!(back[1].x, 1024);
    }

    /// Hyprland answers a scale rule before it applies
    /// it. The first reads still show the old scale; that is not another
    /// scale Hyprland took, and is never sent back: the change stays.
    #[test]
    fn a_late_scale_is_waited_for_not_sent_back() {
        // Twice the session's scale: 512 px wide whatever `dpi()` is here.
        let d = dpi();
        let (mut svc, _marker) = on_fake(vec![
            out("Virtual-2", vec![mode(1, 1024, 768, 60.0)], Some((0, 0, 1024, 768, 1.0)), true),
            out("Virtual-1", vec![mode(2, 1280, 800, 60.0)], Some((1024, 0, 1280, 800, 1.0)), false),
        ]);
        {
            let f = svc.fake.as_mut().unwrap();
            f.lag = 2;
            f.hyprland = true;
        }
        let before = svc.configs();
        let want = changed(before.clone(), d, "Virtual-2", |c| c.scale = 2.0 * d).unwrap();
        assert_eq!(want[1].x, 512);
        svc.apply(want.clone(), true, None).unwrap();
        for _ in 0..4 {
            svc.read();
        }
        let outs = svc.fake.as_ref().unwrap().outs.clone();
        assert_eq!(user_scale(d, outs[0].transform), 2.0 * d, "the old scale went back");
        assert_eq!(outs[1].x, 512);
        assert!(svc.pending.is_some());
        // And back to 1: Virtual-1 moves out of the way first.
        svc.apply(before.clone(), false, None).unwrap();
        assert!(shows(&before, &svc.fake.as_ref().unwrap().outs, d));
        assert!(!svc.fake.as_ref().unwrap().overlapped, "two monitors on top of each other");
    }

    /// Sent one output at a time, no step lands one monitor on
    /// another: the one that shrinks first, the one that grows last.
    #[test]
    fn rules_go_in_an_order_where_no_monitor_lands_on_another() {
        let d = 1.0;
        let outs = |v2: (u32, u32), v1x: i32| {
            vec![
                out("Virtual-1", vec![mode(2, 1280, 800, 60.0)], Some((v1x, 0, 1280, 800, 1.0)), true),
                out("Virtual-2", vec![mode(1, 1024, 768, 60.0)], Some((0, 0, v2.0, v2.1, 1.0)), false),
            ]
        };
        // Virtual-2 to 1.6 (640 wide) and Virtual-1 from 1024 to 640.
        let smaller = vec![cfg("Virtual-1", 1280, 800, 1.0, 640, 0), cfg("Virtual-2", 1024, 768, 1.6, 0, 0)];
        assert_eq!(apply_order(&outs((1024, 768), 1024), &smaller, d), vec![1, 0]);
        // And back: Virtual-1 out of the way first.
        let back = vec![cfg("Virtual-1", 1280, 800, 1.0, 1024, 0), cfg("Virtual-2", 1024, 768, 1.0, 0, 0)];
        assert_eq!(apply_order(&outs((640, 480), 640), &back, d), vec![0, 1]);
        // Two that swap places: no clean order, as listed.
        let swap = vec![cfg("Virtual-1", 1280, 800, 1.0, 0, 0), cfg("Virtual-2", 1024, 768, 1.0, 1280, 0)];
        assert_eq!(apply_order(&outs((1024, 768), 1024), &swap, d), vec![0, 1]);
    }
}

