//! Pure lockscreen logic: the password buffer, failed attempts and their
//! backoff, the wrong-password animation, the status lines under the field
//! and when the clock has to tick. No X11, no PAM: everything here is tested.

use std::time::{Duration, Instant};

/// Longest password kept, in bytes. Input past it is ignored.
pub const MAX_PASSWORD: usize = 512;
/// Failures that don't make you wait.
pub const FREE_TRIES: u32 = 2;
/// Longest wait between attempts.
pub const MAX_WAIT: Duration = Duration::from_secs(60);
/// The field shakes this long after a wrong password...
pub const SHAKE: Duration = Duration::from_millis(450);
/// ...stays red this long, then clears.
pub const WRONG: Duration = Duration::from_millis(1000);
/// Shake amplitude, logical px.
pub const SHAKE_PX: f32 = 12.0;
/// Animation frame while the field shakes.
pub const FRAME: Duration = Duration::from_millis(16);

// ---------------------------------------------------------------- secret

/// Password bytes in one allocation that never grows (a reallocation would
/// leave a copy behind in freed memory), locked in RAM when the system lets
/// us and zeroed when bytes are removed and on drop. Never printed.
///
/// Never munlock'd: mlock isn't counted per range, and a 512-byte buffer
/// shares its page with others, so unlocking one Secret (the one PAM just
/// checked) could unlock the page of the one being typed and let it reach
/// swap (zram). The pages stay locked until the process exits.
pub struct Secret {
    buf: Vec<u8>,
}

fn wipe(ptr: *mut u8, len: usize) {
    for i in 0..len {
        // SAFETY: callers pass a pointer to `len` bytes they own.
        unsafe { std::ptr::write_volatile(ptr.add(i), 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

impl Secret {
    pub fn new() -> Self {
        let buf: Vec<u8> = Vec::with_capacity(MAX_PASSWORD);
        // SAFETY: the range is the allocation we just made. Best effort: a
        // failure (RLIMIT_MEMLOCK) only means it could be swapped.
        unsafe { libc::mlock(buf.as_ptr() as *const libc::c_void, buf.capacity()) };
        Self { buf }
    }

    /// Append typed text. False (and nothing added) when it wouldn't fit.
    pub fn push_str(&mut self, s: &str) -> bool {
        if self.buf.len() + s.len() > self.buf.capacity() {
            return false;
        }
        // Within capacity: extend never reallocates.
        self.buf.extend_from_slice(s.as_bytes());
        true
    }

    /// Remove the last character (UTF-8 aware), zeroing its bytes.
    pub fn pop_char(&mut self) {
        while let Some(b) = self.buf.pop() {
            let len = self.buf.len();
            // SAFETY: `len` is inside the allocation (we just popped it).
            wipe(unsafe { self.buf.as_mut_ptr().add(len) }, 1);
            if b & 0xC0 != 0x80 {
                break;
            }
        }
    }

    pub fn clear(&mut self) {
        let cap = self.buf.capacity();
        // SAFETY: the whole allocation is ours; len goes to 0 right after.
        wipe(self.buf.as_mut_ptr(), cap);
        unsafe { self.buf.set_len(0) };
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Characters typed (what the dots show).
    pub fn chars(&self) -> usize {
        self.buf.iter().filter(|b| **b & 0xC0 != 0x80).count()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

// ---------------------------------------------------------------- attempts

/// Wait before the next attempt after `failures` wrong passwords in a row:
/// none for the first two, then 1, 2, 4... s from the third on, capped.
pub fn backoff(failures: u32) -> Duration {
    if failures <= FREE_TRIES {
        return Duration::ZERO;
    }
    let exp = (failures - FREE_TRIES - 1).min(16);
    Duration::from_secs(1u64 << exp).min(MAX_WAIT)
}

/// Horizontal offset of the shaking field, `elapsed` after a failure.
pub fn shake_offset(elapsed: Duration) -> f32 {
    if elapsed >= SHAKE {
        return 0.0;
    }
    let t = elapsed.as_secs_f32();
    // Quadratic decay: the swing dies out smoothly instead of stopping on a
    // straight ramp, so the field settles without a last jolt.
    let decay = (1.0 - t / SHAKE.as_secs_f32()).powi(2);
    SHAKE_PX * decay * (t * std::f32::consts::TAU * 6.0).sin()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Typing (or waiting to).
    Input,
    /// PAM is checking the submitted password.
    Verifying,
    /// Wrong password at this instant: shake, red, then back to Input.
    Wrong(Instant),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Warn,
    Error,
}

/// The lock's state. The UI thread owns it; the auth thread only gets the
/// `Secret` handed over by `submit`.
pub struct Lock {
    pub secret: Secret,
    pub phase: Phase,
    pub failures: u32,
    pub wait_until: Option<Instant>,
    /// PAM's own messages from the last attempt (faillock: "The account is locked...").
    pub pam_message: Option<String>,
    /// Dots shown while the submitted password is checked / marked wrong.
    shown: usize,
}

impl Default for Lock {
    fn default() -> Self {
        Self::new()
    }
}

impl Lock {
    pub fn new() -> Self {
        Self {
            secret: Secret::new(),
            phase: Phase::Input,
            failures: 0,
            wait_until: None,
            pam_message: None,
            shown: 0,
        }
    }

    /// Dots in the field.
    pub fn dots(&self) -> usize {
        match self.phase {
            Phase::Input => self.secret.chars(),
            _ => self.shown,
        }
    }

    /// Typed text. Ignored while PAM checks; ends the red state.
    pub fn type_text(&mut self, s: &str) -> bool {
        match self.phase {
            Phase::Verifying => false,
            _ => {
                self.phase = Phase::Input;
                self.secret.push_str(s)
            }
        }
    }

    pub fn backspace(&mut self) -> bool {
        match self.phase {
            Phase::Verifying => false,
            Phase::Wrong(_) => {
                self.phase = Phase::Input;
                true
            }
            Phase::Input => {
                let had = !self.secret.is_empty();
                self.secret.pop_char();
                had
            }
        }
    }

    /// Escape / Ctrl+U: empty the field.
    pub fn clear(&mut self) -> bool {
        if self.phase == Phase::Verifying {
            return false;
        }
        let changed = !self.secret.is_empty() || self.phase != Phase::Input;
        self.secret.clear();
        self.phase = Phase::Input;
        changed
    }

    /// Seconds left before another attempt is accepted (rounded up).
    pub fn wait_left(&self, now: Instant) -> Option<u64> {
        let until = self.wait_until?;
        let left = until.checked_duration_since(now)?;
        if left.is_zero() {
            return None;
        }
        Some(left.as_millis().div_ceil(1000) as u64)
    }

    /// Enter: hand the password to the auth thread, or None when there is
    /// nothing to check, a check is running or the backoff isn't over.
    pub fn submit(&mut self, now: Instant) -> Option<Secret> {
        if self.phase == Phase::Verifying || self.wait_left(now).is_some() {
            return None;
        }
        if self.secret.is_empty() {
            return None;
        }
        self.shown = self.secret.chars();
        self.phase = Phase::Verifying;
        self.pam_message = None;
        Some(std::mem::take(&mut self.secret))
    }

    /// PAM said yes, but a sleep came while it checked (`lock::Sleeps`):
    /// back to typing, nothing counted against the user.
    pub fn slept(&mut self) {
        if self.phase == Phase::Verifying {
            self.phase = Phase::Input;
            self.shown = 0;
        }
    }

    /// PAM said no. `messages` are its conversation texts, if any.
    pub fn failed(&mut self, now: Instant, messages: &[String]) {
        self.failures = self.failures.saturating_add(1);
        self.phase = Phase::Wrong(now);
        let wait = backoff(self.failures);
        self.wait_until = (!wait.is_zero()).then(|| now + wait);
        let text = messages
            .iter()
            .map(|m| m.trim())
            .filter(|m| !m.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        self.pam_message = (!text.is_empty()).then(|| text.chars().take(160).collect());
    }

    /// Advance timers. True when something visible changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Phase::Wrong(at) = self.phase {
            if now.saturating_duration_since(at) >= WRONG {
                self.phase = Phase::Input;
                changed = true;
            } else if now.saturating_duration_since(at) < SHAKE + FRAME {
                changed = true;
            }
        }
        if self.wait_until.is_some_and(|u| now >= u) {
            self.wait_until = None;
            changed = true;
        }
        changed
    }

    /// Field offset for the shake animation, logical px.
    pub fn shake(&self, now: Instant) -> f32 {
        match self.phase {
            Phase::Wrong(at) => shake_offset(now.saturating_duration_since(at)),
            _ => 0.0,
        }
    }

    pub fn is_wrong(&self) -> bool {
        matches!(self.phase, Phase::Wrong(_))
    }

    /// Next instant `tick` has something to do.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut take = |t: Instant| next = Some(next.map_or(t, |n: Instant| n.min(t)));
        if let Phase::Wrong(at) = self.phase {
            let since = now.saturating_duration_since(at);
            if since < SHAKE {
                take(now + FRAME);
            } else {
                take(at + WRONG);
            }
        }
        if let Some(until) = self.wait_until {
            // The countdown changes every whole second before `until`.
            let left = until.saturating_duration_since(now);
            let frac = Duration::from_nanos((left.as_nanos() % 1_000_000_000) as u64);
            take(if frac.is_zero() { now + Duration::from_secs(1) } else { now + frac }.min(until));
        }
        next
    }

    /// Lines under the field: progress / failures and wait, PAM's message,
    /// Caps Lock.
    pub fn status_lines(&self, now: Instant, caps: bool, en: bool) -> Vec<(String, Tone)> {
        let mut out = Vec::new();
        if self.phase == Phase::Verifying {
            out.push((tr(en, "Verificando…", "Checking…").to_string(), Tone::Normal));
        } else {
            let mut parts = Vec::new();
            if self.failures > 0 {
                parts.push(failures_text(self.failures, en));
            }
            if let Some(s) = self.wait_left(now) {
                parts.push(crate::i18n::with(tr(en, "intenta de nuevo en {} s", "try again in {} s"), &s));
            }
            if !parts.is_empty() {
                let mut line = parts.join(" · ");
                if let Some(c) = line.get(..1) {
                    line = c.to_uppercase() + &line[1..];
                }
                out.push((line, Tone::Error));
            }
            if let Some(m) = &self.pam_message {
                out.push((m.clone(), Tone::Error));
            }
        }
        if caps {
            out.push((tr(en, "Bloq Mayús activado", "Caps Lock is on").to_string(), Tone::Warn));
        }
        out
    }
}

use crate::i18n::either as tr;

/// "1 failed attempt".
pub fn failures_text(n: u32, en: bool) -> String {
    let one = if n == 1 { tr(en, "intento fallido", "failed attempt") } else { tr(en, "intentos fallidos", "failed attempts") };
    format!("{n} {one}")
}

// ---------------------------------------------------------------- clock

/// Whether `fmt` shows seconds: two instants one second apart in the same
/// minute format differently.
pub fn shows_seconds(fmt: &str) -> bool {
    use chrono::TimeZone;
    let a = chrono::Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 10).single();
    let b = chrono::Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 11).single();
    match (a, b) {
        (Some(a), Some(b)) => {
            crate::settings::format_clock(fmt, &a) != crate::settings::format_clock(fmt, &b)
        }
        _ => false,
    }
}

/// Time until the clock text can change: the next second or minute
/// boundary after `now`, plus a few ms so the new value is already there.
pub fn clock_wait<Tz: chrono::TimeZone>(now: &chrono::DateTime<Tz>, seconds: bool) -> Duration {
    use chrono::Timelike;
    let ns = u64::from(now.nanosecond().min(999_999_999));
    let into_second = Duration::from_nanos(ns);
    let to_second = Duration::from_secs(1) - into_second;
    let wait = if seconds {
        to_second
    } else {
        to_second + Duration::from_secs(u64::from(59 - now.second().min(59)))
    };
    wait + Duration::from_millis(5)
}

/// "Monday, December 7" / "lunes, 7 de diciembre".
pub fn date_text(d: chrono::NaiveDate, en: bool) -> String {
    use chrono::Datelike;
    format!("{}, {}", crate::i18n::day_in(d.weekday(), en), crate::i18n::day_of_month(d, en))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_starts_at_the_third_failure_and_doubles() {
        assert_eq!(backoff(0), Duration::ZERO);
        assert_eq!(backoff(1), Duration::ZERO);
        assert_eq!(backoff(2), Duration::ZERO);
        assert_eq!(backoff(3), Duration::from_secs(1));
        assert_eq!(backoff(4), Duration::from_secs(2));
        assert_eq!(backoff(5), Duration::from_secs(4));
        assert_eq!(backoff(8), Duration::from_secs(32));
        assert_eq!(backoff(9), MAX_WAIT);
        assert_eq!(backoff(u32::MAX), MAX_WAIT);
    }

    #[test]
    fn a_yes_cut_off_by_a_sleep_goes_back_to_typing() {
        let now = Instant::now();
        let mut l = Lock::new();
        l.type_text("abc");
        drop(l.submit(now).unwrap());
        assert_eq!((l.phase, l.dots()), (Phase::Verifying, 3));
        l.slept();
        assert_eq!((l.phase, l.dots(), l.failures, l.wait_until), (Phase::Input, 0, 0, None));
        assert!(l.secret.is_empty());
        // Only a check in flight is affected.
        l.type_text("d");
        l.slept();
        assert_eq!((l.phase, l.dots()), (Phase::Input, 1));
    }

    #[test]
    fn secret_edits_by_character_and_never_grows() {
        let mut s = Secret::new();
        let cap = s.buf.capacity();
        assert!(s.push_str("añ"));
        assert!(s.push_str("€x"));
        assert_eq!(s.chars(), 4);
        s.pop_char();
        s.pop_char();
        assert_eq!(s.as_bytes(), "añ".as_bytes());
        // The removed bytes were zeroed in place.
        let spare = unsafe { std::slice::from_raw_parts(s.buf.as_ptr().add(3), 4) };
        assert_eq!(spare, [0, 0, 0, 0]);
        s.clear();
        assert!(s.is_empty());
        let long = "x".repeat(MAX_PASSWORD);
        assert!(s.push_str(&long));
        assert!(!s.push_str("y"));
        assert_eq!(s.buf.capacity(), cap);
        assert_eq!(s.chars(), MAX_PASSWORD);
    }

    #[test]
    fn attempts_backoff_and_wrong_state() {
        let t0 = Instant::now();
        let mut l = Lock::new();
        // Nothing typed: nothing to check.
        assert!(l.submit(t0).is_none());
        for (i, now) in [t0, t0 + Duration::from_secs(5), t0 + Duration::from_secs(10)]
            .into_iter()
            .enumerate()
        {
            assert!(l.type_text("abc"));
            let s = l.submit(now).expect("accepted");
            assert_eq!(s.as_bytes(), b"abc");
            assert!(l.secret.is_empty());
            assert_eq!(l.phase, Phase::Verifying);
            assert_eq!(l.dots(), 3);
            // Typing while PAM checks goes nowhere.
            assert!(!l.type_text("z"));
            assert!(l.submit(now).is_none());
            l.failed(now, &[]);
            assert_eq!(l.failures, i as u32 + 1);
            assert!(l.is_wrong());
        }
        let now = t0 + Duration::from_secs(10);
        // Third failure: one second to wait.
        assert_eq!(l.wait_left(now), Some(1));
        assert!(l.type_text("abc"));
        assert!(l.submit(now + Duration::from_millis(500)).is_none());
        assert_eq!(l.secret.as_bytes(), b"abc");
        let later = now + Duration::from_secs(1);
        assert!(l.tick(later));
        assert_eq!(l.wait_left(later), None);
        assert!(l.submit(later).is_some());
        l.failed(later, &["The account is locked due to 3 failed logins.".into(), "(10 minutes left to unlock)".into()]);
        assert_eq!(l.wait_left(later), Some(2));
        assert_eq!(
            l.pam_message.as_deref(),
            Some("The account is locked due to 3 failed logins. (10 minutes left to unlock)")
        );
        // Red until WRONG has passed, then the field is back to typing.
        assert!(l.tick(later + Duration::from_millis(100)));
        assert!(l.is_wrong());
        l.tick(later + WRONG);
        assert_eq!(l.phase, Phase::Input);
        assert_eq!(l.dots(), 0);
    }

    #[test]
    fn typing_or_escape_ends_the_red_state() {
        let t0 = Instant::now();
        let mut l = Lock::new();
        l.type_text("x");
        let _ = l.submit(t0);
        l.failed(t0, &[]);
        assert!(l.type_text("y"));
        assert_eq!(l.phase, Phase::Input);
        assert_eq!(l.dots(), 1);
        let _ = l.submit(t0);
        l.failed(t0, &[]);
        assert!(l.clear());
        assert_eq!(l.phase, Phase::Input);
        assert!(!l.clear());
    }

    #[test]
    fn shake_is_bounded_and_settles() {
        assert_eq!(shake_offset(Duration::ZERO), 0.0);
        assert_eq!(shake_offset(SHAKE), 0.0);
        assert_eq!(shake_offset(Duration::from_secs(5)), 0.0);
        let mut max = 0.0f32;
        for ms in 0..450 {
            let o = shake_offset(Duration::from_millis(ms));
            assert!(o.abs() <= SHAKE_PX);
            max = max.max(o.abs());
        }
        assert!(max > SHAKE_PX * 0.5, "it does move: {max}");
    }

    #[test]
    fn deadlines_follow_the_animation_and_the_countdown() {
        let t0 = Instant::now();
        let mut l = Lock::new();
        assert_eq!(l.next_deadline(t0), None);
        l.failures = 3;
        l.type_text("a");
        let _ = l.submit(t0);
        l.failed(t0, &[]);
        assert_eq!(l.next_deadline(t0), Some(t0 + FRAME));
        let t = t0 + SHAKE;
        // After the shake: the end of the red state, or the next countdown second.
        let d = l.next_deadline(t).unwrap();
        assert!(d <= t0 + WRONG);
        assert!(d > t);
    }

    #[test]
    fn status_lines_in_both_languages() {
        let t0 = Instant::now();
        let mut l = Lock::new();
        assert!(l.status_lines(t0, false, true).is_empty());
        assert_eq!(
            l.status_lines(t0, true, true),
            vec![("Caps Lock is on".to_string(), Tone::Warn)]
        );
        l.type_text("a");
        let _ = l.submit(t0);
        assert_eq!(l.status_lines(t0, false, false)[0].0, "Verificando…");
        l.failed(t0, &[]);
        assert_eq!(l.status_lines(t0, false, true)[0].0, "1 failed attempt");
        l.failures = 4;
        l.wait_until = Some(t0 + Duration::from_millis(1500));
        assert_eq!(l.status_lines(t0, false, true)[0].0, "4 failed attempts · try again in 2 s");
        assert_eq!(
            l.status_lines(t0, true, false),
            vec![
                ("4 intentos fallidos · intenta de nuevo en 2 s".to_string(), Tone::Error),
                ("Bloq Mayús activado".to_string(), Tone::Warn)
            ]
        );
    }

    #[test]
    fn clock_ticks_on_the_minute_or_second() {
        use chrono::TimeZone;
        assert!(!shows_seconds("%I:%M %p"));
        assert!(!shows_seconds("%H:%M"));
        assert!(shows_seconds("%H:%M:%S"));
        assert!(shows_seconds("%T"));
        let t = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 10, 58, 15).unwrap()
            + chrono::Duration::milliseconds(250);
        assert_eq!(clock_wait(&t, false), Duration::from_millis(44_755));
        assert_eq!(clock_wait(&t, true), Duration::from_millis(755));
    }

    #[test]
    fn dates_in_spanish_and_english() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert_eq!(date_text(d, true), "Monday, December 7");
        assert_eq!(date_text(d, false), "lunes, 7 de diciembre");
        let d = chrono::NaiveDate::from_ymd_opt(2026, 9, 2).unwrap();
        assert_eq!(date_text(d, false), "miércoles, 2 de septiembre");
    }
}
