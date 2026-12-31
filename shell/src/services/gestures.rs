//! XI 2.4 workspace swipes on a separate, blocking X connection.
//!
//! A passive XI grab (GestureSwipeBegin, async, any modifier) on every root
//! makes the server deliver every touchpad swipe to us, even over apps that
//! select gestures on their own windows (Qt: Telegram). Side effect: swipes
//! with other finger counts no longer reach applications either. If another
//! client already holds that grab we fall back to a plain root selection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _, GestureSwipeEventFlags};
use x11rb::protocol::xproto::{GrabMode, GrabStatus, Window};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

pub const FINGERS: u32 = 3;
// Measured with `libinput debug-events` on a 147.5 mm wide touchpad: a
// 74 mm three-finger swipe adds up to ~745
// unaccelerated units, about 10 units per mm. 300 units is ~30 mm, close to
// Hyprland's default workspace_swipe_distance feel.
pub const SWIPE_THRESHOLD: f64 = 300.0;
/// Highest workspace number reachable by swiping.
pub const MAX_WORKSPACE: i64 = 10;

/// Settings (Workspaces): swipes on/off and sensitivity (1.0 = SWIPE_THRESHOLD;
/// 2.0 needs half the distance). Set by the UI thread, read here.
static ENABLED: AtomicBool = AtomicBool::new(true);
static SENSITIVITY: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32

/// Settings (Workspaces → Cantidad): next/prev and swipes don't go past it.
static LIMIT: AtomicI64 = AtomicI64::new(MAX_WORKSPACE);

/// Settings (Workspaces → Saltar workspaces vacíos): swipes skip empty ones.
static SKIP_EMPTY: AtomicBool = AtomicBool::new(true);

pub fn set_workspace_limit(n: i64) {
    LIMIT.store(n.clamp(1, MAX_WORKSPACE), Ordering::Relaxed);
}

pub fn set_skip_empty(on: bool) {
    SKIP_EMPTY.store(on, Ordering::Relaxed);
    super::input_hypr::set_skip_empty(on);
}

pub fn configure(enabled: bool, sensitivity: f64) {
    // Wayland: Hyprland's own workspace gesture (`input_hypr.rs`).
    super::input::gestures(enabled, sensitivity);
    ENABLED.store(enabled, Ordering::Relaxed);
    let s = if sensitivity.is_finite() { sensitivity.clamp(0.25, 4.0) } else { 1.0 } as f32;
    SENSITIVITY.store(s.to_bits(), Ordering::Relaxed);
}

/// Distance a swipe needs for a given sensitivity.
pub fn threshold_for(sensitivity: f64) -> f64 {
    SWIPE_THRESHOLD / sensitivity.clamp(0.25, 4.0)
}

fn threshold() -> f64 {
    threshold_for(f64::from(f32::from_bits(SENSITIVITY.load(Ordering::Relaxed))))
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Direction {
    Next,
    Previous,
}

impl Direction {
    /// Adjacent workspace number, like Hyprland's workspace swipe (current ± 1,
    /// i3 creates it if empty), clamped to 1..=MAX_WORKSPACE. None at the
    /// edges and on named workspaces (i3 num -1).
    pub fn target(self, current: i64) -> Option<i64> {
        self.target_within(current, LIMIT.load(Ordering::Relaxed))
    }

    /// `target` with the workspace count setting: never up past `limit`
    /// (going down from above it still works).
    pub fn target_within(self, current: i64, limit: i64) -> Option<i64> {
        if !(1..=MAX_WORKSPACE).contains(&current) {
            return None;
        }
        let next = match self {
            Self::Next => current + 1,
            Self::Previous => current - 1,
        };
        let limit = limit.clamp(1, MAX_WORKSPACE);
        ((1..=MAX_WORKSPACE).contains(&next) && (next <= limit || next < current)).then_some(next)
    }

    /// Where a swipe goes, with the current settings. `occupied` = numbers
    /// of the workspaces that have windows.
    pub fn swipe(self, current: i64, occupied: &[i64]) -> Option<i64> {
        self.swipe_within(
            current,
            occupied,
            LIMIT.load(Ordering::Relaxed),
            SKIP_EMPTY.load(Ordering::Relaxed),
        )
    }

    /// Swipe target. Without `skip_empty`: `target_within` (current ± 1).
    /// With it, like GNOME: next goes to the next workspace with windows;
    /// past the last one, to the empty one right after it (one fresh
    /// workspace, never further, never a new one past `limit`). Prev goes to
    /// the previous workspace with windows, or nowhere. Occupied workspaces
    /// above `limit` count (the bar still shows them).
    pub fn swipe_within(self, current: i64, occupied: &[i64], limit: i64, skip_empty: bool) -> Option<i64> {
        if !skip_empty {
            return self.target_within(current, limit);
        }
        if !(1..=MAX_WORKSPACE).contains(&current) {
            return None;
        }
        let occupied = occupied.iter().copied().filter(|n| (1..=MAX_WORKSPACE).contains(n));
        match self {
            Self::Previous => occupied.filter(|&n| n < current).max(),
            Self::Next => {
                if let Some(n) = occupied.clone().filter(|&n| n > current).min() {
                    return Some(n);
                }
                // On the last occupied one: the fresh workspace after it. Already
                // on an empty one past it: nowhere.
                let fresh = occupied.max().unwrap_or(0) + 1;
                (fresh > current && fresh <= limit.clamp(1, MAX_WORKSPACE)).then_some(fresh)
            }
        }
    }

    /// i3 command for this swipe; asks i3 for the workspaces. Only
    /// gesture_probe prints it: the service goes through workspace::switch,
    /// which also tells picom the direction.
    pub fn command(self) -> Result<Option<String>, String> {
        let wss = super::workspace::workspaces(&super::i3::tree()?);
        let current = wss.iter().find(|w| w.focused).map_or(-1, |w| w.num);
        let occupied: Vec<i64> = wss.iter().filter(|w| !w.windows.is_empty()).map(|w| w.num).collect();
        Ok(self.swipe(current, &occupied).map(|n| format!("workspace number {n}")))
    }
}

#[derive(Default)]
struct Swipe {
    dx: f64,
    travel_y: f64,
}

impl Swipe {
    fn update(&mut self, dx: f64, dy: f64) {
        self.dx += dx;
        // Count vertical travel even if it doubles back during the swipe.
        self.travel_y += dy.abs();
    }

    fn finish(self, cancelled: bool) -> Option<Direction> {
        self.finish_at(cancelled, threshold())
    }

    fn finish_at(self, cancelled: bool, threshold: f64) -> Option<Direction> {
        if cancelled || self.dx.abs() < threshold || self.dx.abs() < self.travel_y * 1.5 {
            return None;
        }
        // Hyprland workspace_swipe_invert defaults to true. Natural scrolling
        // only affects scroll events, not libinput gesture deltas.
        Some(if self.dx < 0.0 {
            Direction::Next
        } else {
            Direction::Previous
        })
    }
}

/// Per-device swipe recognizer; feed it every X event.
#[derive(Default)]
pub struct Swipes(HashMap<(u16, u16), Swipe>);

impl Swipes {
    fn begin(&mut self, device: (u16, u16), fingers: u32) {
        self.0.remove(&device);
        if fingers == FINGERS {
            self.0.insert(device, Swipe::default());
        }
    }

    fn update(&mut self, device: (u16, u16), fingers: u32, dx: f64, dy: f64) {
        if fingers != FINGERS {
            self.0.remove(&device);
        } else if let Some(swipe) = self.0.get_mut(&device) {
            swipe.update(dx, dy);
        }
    }

    fn end(&mut self, device: (u16, u16), fingers: u32, cancelled: bool) -> Option<Direction> {
        // Commit only at End, so a cancelled gesture never changes workspace.
        self.0
            .remove(&device)?
            .finish(cancelled || fingers != FINGERS)
    }

    pub fn event(&mut self, event: Event) -> Option<Direction> {
        match event {
            Event::XinputGestureSwipeBegin(e) => self.begin((e.deviceid, e.sourceid), e.detail),
            Event::XinputGestureSwipeUpdate(e) => self.update(
                (e.deviceid, e.sourceid),
                e.detail,
                f64::from(e.delta_unaccel_x) / 65536.0,
                f64::from(e.delta_unaccel_y) / 65536.0,
            ),
            Event::XinputGestureSwipeEnd(e) => {
                return self.end(
                    (e.deviceid, e.sourceid),
                    e.detail,
                    e.flags
                        .contains(GestureSwipeEventFlags::GESTURE_SWIPE_CANCELLED),
                )
            }
            _ => {}
        }
        None
    }
}

/// How swipes reach this client.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Capture {
    /// Passive grab on root: every swipe, whatever window is under the pointer.
    Grab,
    /// Root selection only: apps that select gestures themselves get them first.
    Select,
}

const ALL_MASTER_DEVICES: u16 = 1; // XIAllMasterDevices
const ANY_MODIFIER: u32 = 1 << 31; // XIAnyModifier

// x11rb 0.14 has the event structs, but lacks the gesture mask constants.
// Masks are arrays of 32-bit words; SwipeEnd (32) is in the SECOND word.
fn swipe_mask() -> [u32; 2] {
    [
        (1u32 << xinput::GESTURE_SWIPE_BEGIN_EVENT) | (1u32 << xinput::GESTURE_SWIPE_UPDATE_EVENT),
        1u32 << (xinput::GESTURE_SWIPE_END_EVENT - 32),
    ]
}

fn grab_swipes(conn: &RustConnection, root: Window) -> Result<(), Box<dyn std::error::Error>> {
    let reply = conn
        .xinput_xi_passive_grab_device(
            x11rb::CURRENT_TIME,
            root,
            x11rb::NONE,
            0, // detail must be 0 for gesture grabs
            ALL_MASTER_DEVICES,
            xinput::GrabType::GESTURE_SWIPE_BEGIN,
            // Async on both sides: nothing is frozen, so no XIAllowEvents.
            xinput::GrabMode22::ASYNC,
            GrabMode::ASYNC,
            xinput::GrabOwner::NO_OWNER,
            &swipe_mask(),
            &[ANY_MODIFIER],
        )?
        .reply()?;
    // The reply lists only the modifier combinations that failed.
    match reply.modifiers.first() {
        None => Ok(()),
        Some(m) if m.status == GrabStatus::ALREADY_GRABBED => {
            Err("swipe grab held by another client".into())
        }
        Some(m) => Err(format!("swipe grab failed: {:?}", m.status).into()),
    }
}

fn select_root(conn: &RustConnection, root: Window) -> Result<(), Box<dyn std::error::Error>> {
    let masks = [xinput::EventMask {
        deviceid: ALL_MASTER_DEVICES,
        mask: swipe_mask().map(Into::into).to_vec(),
    }];
    conn.xinput_xi_select_events(root, &masks)?.check()?;
    Ok(())
}

/// Negotiate XI 2.4, then grab swipes on every root, falling back to a root
/// selection (logged once). Shared with the gesture_probe example.
pub fn listen(conn: &RustConnection) -> Result<Capture, Box<dyn std::error::Error>> {
    let version = conn.xinput_xi_query_version(2, 4)?.reply()?;
    if (version.major_version, version.minor_version) < (2, 4) {
        return Err("XInput 2.4 unavailable".into());
    }
    let mut capture = Capture::Grab;
    for screen in &conn.setup().roots {
        if let Err(error) = grab_swipes(conn, screen.root) {
            if capture == Capture::Grab {
                eprintln!("nosbar: gestures: {error}; falling back to root selection");
            }
            capture = Capture::Select;
            select_root(conn, screen.root)?;
        }
    }
    conn.flush()?;
    Ok(capture)
}

pub fn start() {
    if std::env::var("NOSBAR_GESTURES").is_ok_and(|v| v == "0") {
        return;
    }
    std::thread::spawn(|| {
        let Ok((conn, _)) = x11rb::connect(None) else {
            return;
        };
        if listen(&conn).is_err() {
            return; // VM, older XI, or no gesture support: silently disabled.
        }
        let mut swipes = Swipes::default();
        while let Ok(event) = conn.wait_for_event() {
            let Some(direction) = swipes.event(event) else {
                continue;
            };
            if !ENABLED.load(Ordering::Relaxed) {
                continue;
            }
            let target = match direction {
                Direction::Next => super::workspace::Target::SwipeNext,
                Direction::Previous => super::workspace::Target::SwipePrev,
            };
            let request = super::workspace::Request {
                target,
                mode: super::workspace::Mode::Switch,
                dry_run: false,
            };
            if let Err(error) = super::workspace::switch(request) {
                eprintln!("nosbar: gestures: {error}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const DEVICE: (u16, u16) = (2, 10);

    #[test]
    fn swipe_mask_covers_begin_update_end() {
        // Same words the server reported back for the old root selection.
        assert_eq!(swipe_mask(), [0xc000_0000, 0x0000_0001]);
    }

    #[test]
    fn targets_adjacent_workspace_number_clamped() {
        assert_eq!(Direction::Next.target(1), Some(2));
        assert_eq!(Direction::Next.target(7), Some(8));
        assert_eq!(Direction::Previous.target(7), Some(6));
        assert_eq!(Direction::Previous.target(1), None);
        assert_eq!(Direction::Next.target(MAX_WORKSPACE), None);
        assert_eq!(Direction::Next.target(-1), None); // named workspace
        assert_eq!(Direction::Previous.target(MAX_WORKSPACE + 1), None);
    }

    #[test]
    fn wire_events_use_signed_unaccelerated_fixed_point_and_cancel_flag() {
        let mut s = Swipes::default();
        let mut e = xinput::GestureSwipeBeginEvent {
            deviceid: DEVICE.0,
            sourceid: DEVICE.1,
            detail: FINGERS,
            ..Default::default()
        };
        assert_eq!(s.event(Event::XinputGestureSwipeBegin(e)), None);
        e.delta_x = 1; // Accelerated motion must not determine the direction.
        e.delta_unaccel_x = -(SWIPE_THRESHOLD as i32) * 65536;
        assert_eq!(s.event(Event::XinputGestureSwipeUpdate(e)), None);
        assert_eq!(
            s.event(Event::XinputGestureSwipeEnd(e)),
            Some(Direction::Next)
        );
        s.event(Event::XinputGestureSwipeBegin(e));
        s.event(Event::XinputGestureSwipeUpdate(e));
        e.flags = GestureSwipeEventFlags::GESTURE_SWIPE_CANCELLED;
        assert_eq!(s.event(Event::XinputGestureSwipeEnd(e)), None);
        assert_eq!(
            s.event(Event::XinputGesturePinchBegin(Default::default())),
            None
        );
        assert_eq!(
            s.event(Event::XinputGesturePinchUpdate(Default::default())),
            None
        );
        assert_eq!(
            s.event(Event::XinputGesturePinchEnd(Default::default())),
            None
        );
    }

    #[test]
    fn accumulates_unaccelerated_deltas_and_matches_directions() {
        for (sign, expected) in [(-1.0, Direction::Next), (1.0, Direction::Previous)] {
            let mut s = Swipes::default();
            s.begin(DEVICE, 3);
            for _ in 0..4 {
                s.update(DEVICE, 3, sign * SWIPE_THRESHOLD / 4.0, 2.0);
            }
            assert_eq!(s.end(DEVICE, 3, false), Some(expected));
        }
    }

    #[test]
    fn workspace_limit_caps_next_only() {
        assert_eq!(Direction::Next.target_within(4, 5), Some(5));
        assert_eq!(Direction::Next.target_within(5, 5), None);
        assert_eq!(Direction::Previous.target_within(5, 5), Some(4));
        // Above the count (e.g. `workspace 8` by number): only down.
        assert_eq!(Direction::Next.target_within(8, 5), None);
        assert_eq!(Direction::Previous.target_within(8, 5), Some(7));
        assert_eq!(Direction::Next.target_within(9, 10), Some(10));
        assert_eq!(Direction::Previous.target_within(1, 1), None);
    }

    #[test]
    fn skip_empty_goes_to_occupied_workspaces() {
        let next = |cur, occ: &[i64]| Direction::Next.swipe_within(cur, occ, 10, true);
        let prev = |cur, occ: &[i64]| Direction::Previous.swipe_within(cur, occ, 10, true);
        // Gaps are skipped both ways.
        assert_eq!(next(1, &[1, 3, 7]), Some(3));
        assert_eq!(next(3, &[1, 3, 7]), Some(7));
        assert_eq!(prev(7, &[1, 3, 7]), Some(3));
        assert_eq!(prev(3, &[1, 3, 7]), Some(1));
        // From an empty workspace in between: the occupied neighbours.
        assert_eq!(next(2, &[1, 3]), Some(3));
        assert_eq!(prev(2, &[1, 3]), Some(1));
        // Order and duplicates in the list don't matter.
        assert_eq!(next(1, &[7, 3, 3, 1]), Some(3));
    }

    #[test]
    fn skip_empty_ends_like_gnome() {
        let next = |cur, occ: &[i64]| Direction::Next.swipe_within(cur, occ, 10, true);
        let prev = |cur, occ: &[i64]| Direction::Previous.swipe_within(cur, occ, 10, true);
        // On the last occupied one: the fresh workspace right after it.
        assert_eq!(next(3, &[1, 3]), Some(4));
        assert_eq!(next(1, &[1]), Some(2));
        // Already on that fresh one (or further out): nowhere.
        assert_eq!(next(4, &[1, 3]), None);
        assert_eq!(next(8, &[1, 3]), None);
        // Prev from an empty workspace past the end: the last occupied one.
        assert_eq!(prev(4, &[1, 3]), Some(3));
        assert_eq!(prev(8, &[1, 3]), Some(3));
        // Nothing occupied below: stay.
        assert_eq!(prev(3, &[3, 5]), None);
        assert_eq!(prev(1, &[1, 2]), None);
        // No windows anywhere: nothing to go to.
        assert_eq!(next(1, &[]), None);
        assert_eq!(prev(1, &[]), None);
        assert_eq!(next(3, &[]), None);
        assert_eq!(prev(3, &[]), None);
        // Edges of 1..=10 and named workspaces.
        assert_eq!(next(MAX_WORKSPACE, &[1, MAX_WORKSPACE]), None);
        assert_eq!(prev(-1, &[1, 2]), None);
        assert_eq!(next(-1, &[1, 2]), None);
        assert_eq!(next(2, &[-1, 2]), Some(3)); // a named one isn't a target
        assert_eq!(prev(MAX_WORKSPACE + 1, &[1]), None);
    }

    #[test]
    fn skip_empty_respects_the_workspace_count() {
        let next = |cur, occ: &[i64], limit| Direction::Next.swipe_within(cur, occ, limit, true);
        let prev = |cur, occ: &[i64], limit| Direction::Previous.swipe_within(cur, occ, limit, true);
        // No fresh workspace past the count.
        assert_eq!(next(5, &[1, 5], 5), None);
        assert_eq!(next(4, &[1, 4], 5), Some(5));
        // Occupied ones above the count still show in the bar: reachable.
        assert_eq!(next(2, &[1, 2, 8], 5), Some(8));
        assert_eq!(next(8, &[1, 2, 8], 5), None);
        assert_eq!(prev(8, &[1, 2, 8], 5), Some(2));
        // Above the count on an empty one (`workspace 8` by number): back down.
        assert_eq!(next(8, &[1, 2], 5), None);
        assert_eq!(prev(8, &[1, 2], 5), Some(2));
        assert_eq!(next(1, &[1], 1), None);
    }

    #[test]
    fn skip_empty_off_keeps_adjacent_numbers() {
        let occ = [1, 3, 7];
        for cur in [-1, 1, 2, 3, 5, 7, 9, 10, 11] {
            for limit in [1, 5, 10] {
                for d in [Direction::Next, Direction::Previous] {
                    assert_eq!(d.swipe_within(cur, &occ, limit, false), d.target_within(cur, limit), "{d:?} {cur} {limit}");
                }
            }
        }
        assert_eq!(Direction::Next.swipe_within(1, &occ, 10, false), Some(2));
        assert_eq!(Direction::Previous.swipe_within(7, &occ, 10, false), Some(6));
        assert_eq!(Direction::Next.swipe_within(5, &occ, 5, false), None);
    }

    #[test]
    fn sensitivity_scales_the_threshold() {
        assert_eq!(threshold_for(1.0), SWIPE_THRESHOLD);
        assert_eq!(threshold_for(2.0), SWIPE_THRESHOLD / 2.0);
        assert_eq!(threshold_for(0.5), SWIPE_THRESHOLD * 2.0);
        let swipe = |dx: f64| Swipe { dx, travel_y: 0.0 };
        assert_eq!(swipe(-200.0).finish_at(false, threshold_for(1.0)), None);
        assert_eq!(swipe(-200.0).finish_at(false, threshold_for(2.0)), Some(Direction::Next));
        assert_eq!(swipe(400.0).finish_at(false, threshold_for(0.5)), None);
    }

    #[test]
    fn threshold_and_new_begin_reset() {
        let mut s = Swipes::default();
        s.begin(DEVICE, 3);
        s.update(DEVICE, 3, SWIPE_THRESHOLD - 0.01, 0.0);
        assert_eq!(s.end(DEVICE, 3, false), None);
        s.begin(DEVICE, 3);
        s.update(DEVICE, 3, SWIPE_THRESHOLD, 0.0);
        s.begin(DEVICE, 3);
        assert_eq!(s.end(DEVICE, 3, false), None);
    }

    #[test]
    fn rejects_vertical_diagonal_and_vertical_backtracking() {
        for dys in [
            [SWIPE_THRESHOLD, 0.0],
            [SWIPE_THRESHOLD / 2.0, -SWIPE_THRESHOLD / 2.0],
        ] {
            let mut s = Swipes::default();
            s.begin(DEVICE, 3);
            for dy in dys {
                s.update(DEVICE, 3, SWIPE_THRESHOLD / 2.0, dy);
            }
            assert_eq!(s.end(DEVICE, 3, false), None);
        }
    }

    #[test]
    fn one_switch_per_swipe_even_after_repeated_end_or_update() {
        let mut s = Swipes::default();
        s.begin(DEVICE, 3);
        s.update(DEVICE, 3, -SWIPE_THRESHOLD * 10.0, 0.0);
        assert_eq!(s.end(DEVICE, 3, false), Some(Direction::Next));
        s.update(DEVICE, 3, -SWIPE_THRESHOLD * 10.0, 0.0);
        assert_eq!(s.end(DEVICE, 3, false), None);
    }

    #[test]
    fn cancellation_discards_even_a_complete_swipe() {
        let mut s = Swipes::default();
        s.begin(DEVICE, 3);
        s.update(DEVICE, 3, SWIPE_THRESHOLD * 2.0, 0.0);
        assert_eq!(s.end(DEVICE, 3, true), None);
        assert_eq!(s.end(DEVICE, 3, false), None);
    }

    #[test]
    fn ignores_other_fingers_unstarted_events_and_other_devices() {
        let mut s = Swipes::default();
        s.begin(DEVICE, 4);
        s.update(DEVICE, 4, SWIPE_THRESHOLD * 2.0, 0.0);
        assert_eq!(s.end(DEVICE, 4, false), None);
        s.begin(DEVICE, 3);
        s.update((2, 11), 3, SWIPE_THRESHOLD, 0.0);
        assert_eq!(s.end((2, 11), 3, false), None);
        assert_eq!(s.end(DEVICE, 3, false), None);
        s.begin(DEVICE, 3);
        s.update(DEVICE, 4, SWIPE_THRESHOLD, 0.0);
        assert_eq!(s.end(DEVICE, 3, false), None);
    }
}
