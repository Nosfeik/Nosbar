//! Events of the calendars GNOME knows (GNOME Online Accounts, Evolution),
//! through GNOME Shell's own reader of them (gnome/…/modulos/agenda.js),
//! and only while a calendar is on screen. On Hyprland that reader is asked
//! without the shell in between (`server`).
//!
//! Topic `agenda`: `[{title, from, to}]`, Unix seconds, in order.
//!
//! Every calendar takes the first day of its weeks from here (`week_of`).

use super::gnome;
use chrono::{Datelike, Days, NaiveDate};
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

pub(super) mod server;

/// First day of the week, from Sunday. `UNKNOWN` until someone asks.
static WEEK: AtomicU32 = AtomicU32::new(UNKNOWN);
const UNKNOWN: u32 = 7;

pub fn start() {
    gnome::subscribe("agenda", |v| crate::bus::publish("agenda", v));
    // What GNOME's own calendar uses: its setting, or the session's locale.
    gnome::subscribe("semana", |v| {
        if let Some(day) = v.as_u64() {
            WEEK.store(day as u32 % 7, Ordering::Relaxed);
        }
    });
}

/// The first day of the week `day` is in.
pub fn week_of(day: NaiveDate) -> NaiveDate {
    let mut start = WEEK.load(Ordering::Relaxed);
    if start == UNKNOWN {
        start = if cfg!(test) { 0 } else { locale_start() };
        // GNOME's may have come meanwhile.
        let _ = WEEK.compare_exchange(UNKNOWN, start, Ordering::Relaxed, Ordering::Relaxed);
    }
    week_from(day, start)
}
fn week_from(day: NaiveDate, start: u32) -> NaiveDate {
    let back = (day.weekday().num_days_from_sunday() + 7 - start) % 7;
    day.checked_sub_days(Days::new(back.into())).unwrap_or(day)
}

/// The first day of the week in `LC_TIME`; Sunday if it isn't there.
fn locale_start() -> u32 {
    // glibc's, not in the libc crate.
    const WEEK_1STDAY: libc::nl_item = 0x20066;
    const FIRST_WEEKDAY: libc::nl_item = 0x20068;
    unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return 0;
        }
        // The first one is a number in the pointer: the date that day 1 is.
        let monday = libc::nl_langinfo_l(WEEK_1STDAY, locale) as usize as u32 == 19_971_201;
        let day = libc::nl_langinfo_l(FIRST_WEEKDAY, locale);
        let day = if day.is_null() { 1 } else { *day as u32 };
        libc::freelocale(locale);
        (day + 6 + u32::from(monday)) % 7
    }
}

/// The hours of `LC_TIME` go up to 12, with an AM and a PM.
pub fn hours_of_12() -> bool {
    unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return false;
        }
        let said = libc::nl_langinfo_l(libc::T_FMT, locale);
        let format = if said.is_null() { String::new() } else { std::ffi::CStr::from_ptr(said).to_string_lossy().into_owned() };
        libc::freelocale(locale);
        ["%r", "%I", "%l", "%p"].iter().any(|p| format.contains(p))
    }
}

/// The calendar that follows them: one gives way to another, and the one
/// that goes must not stop them for the one that came.
static WHO: Mutex<&str> = Mutex::new("");

/// Follow the events between two moments.
pub fn watch(who: &'static str, from: i64, to: i64) {
    *WHO.lock().unwrap_or_else(|e| e.into_inner()) = who;
    if gnome::serves("agenda.ver") {
        gnome::send("agenda.ver", json!({"desde": from, "hasta": to}));
    }
}
pub fn stop(who: &str) {
    if release(&mut WHO.lock().unwrap_or_else(|e| e.into_inner()), who) && gnome::serves("agenda.fin") {
        gnome::send("agenda.fin", json!({}));
    }
}
fn release(now: &mut &str, who: &str) -> bool {
    let its = *now == who;
    if its {
        *now = "";
    }
    its
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_calendar_stops_the_events() {
        let mut now = "b";
        assert!(!release(&mut now, "a"));
        assert!(release(&mut now, "b") && !release(&mut now, "b"));
    }

    #[test]
    fn weeks_start_where_they_are_told() {
        let d = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        // December 1st, 2026 is a Tuesday.
        assert_eq!(week_from(d(12, 1), 0), d(11, 29));
        assert_eq!(week_from(d(12, 1), 1), d(11, 30));
        assert_eq!(week_from(d(12, 1), 2), d(12, 1));
        assert_eq!(week_from(d(12, 1), 6), d(11, 28));
        assert!(locale_start() < 7);
    }
}
