//! Dead keys and Compose for the password, the way i3lock does them: a
//! finished sequence types its character, one in progress or cancelled
//! types nothing (the cancelling key is dropped too). Keys outside a
//! sequence pass through untouched, so passwords without dead keys are typed
//! exactly as before.

use xkbcommon::xkb::{self, compose};

/// What a pressed key does to the compose sequence.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Not part of a sequence: translate the key as usual.
    Pass,
    /// A sequence started, goes on or was cancelled: nothing is typed.
    Wait,
    /// A sequence finished: its text is the first `n` bytes of the buffer.
    Composed(usize),
}

/// Keys that empty the password field: Escape, Ctrl+BackSpace, Ctrl+U. They
/// go before compose (which would take Escape as "cancel the sequence" and
/// type nothing) and reset it too, so nothing half-typed is left on either
/// side.
pub fn clears(sym: u32, ctrl: bool) -> bool {
    sym == 0xff1b || (ctrl && matches!(sym, 0xff08 | 0x75 | 0x55))
}

/// The compose state for the user's locale; without a table (no locale
/// data) every key passes.
pub struct Compose(Option<compose::State>);

/// `LC_ALL`, `LC_CTYPE`, `LANG`: the first one set, as libX11 picks the
/// compose file.
fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "C".into())
}

impl Compose {
    pub fn new() -> Self {
        Self::for_locale(&locale())
    }

    pub fn for_locale(locale: &str) -> Self {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let table = compose::Table::new_from_locale(&ctx, std::ffi::OsStr::new(locale), compose::COMPILE_NO_FLAGS);
        Self(table.ok().map(|t| compose::State::new(&t, compose::STATE_NO_FLAGS)))
    }

    /// For typing text: as `new`, and in a session without a locale (C has
    /// no dead keys) the same table everybody else has.
    pub fn ui() -> Self {
        let locale = locale();
        let plain = locale == "C" || locale == "POSIX" || locale.starts_with("C.");
        Self::for_locale(if plain { "en_US.UTF-8" } else { &locale })
    }

    /// In the middle of a sequence.
    pub fn is_composing(&self) -> bool {
        self.0.as_ref().is_some_and(|st| st.status() == compose::Status::Composing)
    }

    /// Feed the keysym of a pressed key. The composed text goes straight
    /// into `buf` (the caller wipes it), never through a temporary.
    pub fn feed(&mut self, sym: u32, buf: &mut [u8; 64]) -> Step {
        let Some(st) = self.0.as_mut() else {
            return Step::Pass;
        };
        if st.feed(xkb::Keysym::new(sym)) != compose::FeedResult::Accepted {
            // Modifiers: they never break a sequence.
            return Step::Pass;
        }
        match st.status() {
            compose::Status::Nothing => Step::Pass,
            compose::Status::Composing => Step::Wait,
            compose::Status::Cancelled => {
                st.reset();
                Step::Wait
            }
            compose::Status::Composed => {
                // SAFETY: the state is alive; libxkbcommon writes at most
                // buf.len() bytes, the NUL included.
                let n = unsafe {
                    xkb::ffi::compose::xkb_compose_state_get_utf8(st.get_raw_ptr(), buf.as_mut_ptr().cast(), buf.len())
                };
                st.reset();
                // Negative: error; buf.len() or more: it didn't fit.
                Step::Composed(usize::try_from(n).ok().filter(|&n| n < buf.len()).unwrap_or(0))
            }
        }
    }

    /// A pressed key, as both lockscreens take it: None while PAM checks a
    /// password (dropped before compose, so a dead key pressed then can't
    /// land in the next attempt); keys that empty the field go first and
    /// empty the sequence too.
    pub fn key(&mut self, sym: u32, ctrl: bool, verifying: bool, buf: &mut [u8; 64]) -> Option<Step> {
        if verifying {
            return None;
        }
        Some(if clears(sym, ctrl) {
            self.reset();
            Step::Pass
        } else {
            self.feed(sym, buf)
        })
    }

    /// Forget a sequence in progress (the password was cleared or sent).
    pub fn reset(&mut self) {
        if let Some(st) = self.0.as_mut() {
            st.reset();
        }
    }
}

impl Default for Compose {
    /// No table: every key passes (tests, and before the lock starts).
    fn default() -> Self {
        Self(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keymap(layout: &str, variant: &str) -> xkb::State {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", layout, variant, None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .expect("xkeyboard-config");
        xkb::State::new(&km)
    }

    /// What typing evdev keys `keys` gives, like the lockscreens do it.
    fn type_keys(st: &mut xkb::State, c: &mut Compose, keys: &[(u32, bool)]) -> String {
        let mut out = String::new();
        for &(key, shift) in keys {
            let code = xkb::Keycode::new(key + 8);
            if shift {
                st.update_key(xkb::Keycode::new(42 + 8), xkb::KeyDirection::Down);
            }
            let sym = st.key_get_one_sym(code).raw();
            let mut buf = [0u8; 64];
            match c.feed(sym, &mut buf) {
                Step::Wait => {}
                Step::Composed(n) => out.push_str(std::str::from_utf8(&buf[..n]).unwrap()),
                Step::Pass => out.push_str(&st.key_get_utf8(code)),
            }
            if shift {
                st.update_key(xkb::Keycode::new(42 + 8), xkb::KeyDirection::Up);
            }
        }
        out
    }

    #[test]
    fn clearing_keys_go_before_a_pending_sequence() {
        let mut st = keymap("us", "intl");
        let mut c = Compose::for_locale("en_US.UTF-8");
        if c.0.is_none() {
            return; // no compose data installed
        }
        let mut buf = [0u8; 64];
        let sym = |st: &xkb::State, key: u32| st.key_get_one_sym(xkb::Keycode::new(key + 8)).raw();
        // ´ pending, then Escape: a clearing key, and the sequence is gone.
        assert_eq!(c.feed(sym(&st, APOSTROPHE), &mut buf), Step::Wait);
        assert!(clears(0xff1b, false));
        c.reset();
        assert_eq!(type_keys(&mut st, &mut c, &[(E, false)]), "e");
        assert!(clears(0xff08, true) && clears(0x75, true) && clears(0x55, true));
        assert!(!clears(0xff08, false) && !clears(0x75, false) && !clears(0xff0d, false));
    }

    #[test]
    fn keys_while_pam_checks_reach_neither_the_field_nor_the_next_attempt() {
        let mut st = keymap("us", "intl");
        let mut c = Compose::for_locale("en_US.UTF-8");
        if c.0.is_none() {
            return; // no compose data installed
        }
        let sym = |st: &xkb::State, key: u32| st.key_get_one_sym(xkb::Keycode::new(key + 8)).raw();
        let mut buf = [0u8; 64];
        // ´ while verifying: dropped, compose untouched.
        assert_eq!(c.key(sym(&st, APOSTROPHE), false, true, &mut buf), None);
        assert_eq!(c.key(sym(&st, E), false, false, &mut buf), Some(Step::Pass));
        // ´ pending when Enter sent the password: the next attempt starts clean.
        assert_eq!(c.key(sym(&st, APOSTROPHE), false, false, &mut buf), Some(Step::Wait));
        c.reset();
        assert_eq!(type_keys(&mut st, &mut c, &[(E, false)]), "e");
        // Escape empties a pending sequence before compose sees it.
        assert_eq!(c.key(sym(&st, APOSTROPHE), false, false, &mut buf), Some(Step::Wait));
        assert_eq!(c.key(0xff1b, false, false, &mut buf), Some(Step::Pass));
        assert_eq!(type_keys(&mut st, &mut c, &[(E, false)]), "e");
    }

    const APOSTROPHE: u32 = 40;
    const A: u32 = 30;
    const E: u32 = 18;
    const N: u32 = 49;
    const X: u32 = 45;
    const SPACE: u32 = 57;

    #[test]
    fn dead_keys_compose_and_cancel_like_i3lock() {
        let mut c = Compose::for_locale("en_US.UTF-8");
        assert!(c.0.is_some(), "no compose data for en_US.UTF-8");
        let mut st = keymap("us", "intl");
        // ´ + a → á, ´ + e → é, Shift+´ (dead diaeresis) + e → ë.
        assert_eq!(type_keys(&mut st, &mut c, &[(APOSTROPHE, false), (A, false)]), "á");
        assert_eq!(type_keys(&mut st, &mut c, &[(APOSTROPHE, false), (E, false)]), "é");
        assert_eq!(type_keys(&mut st, &mut c, &[(APOSTROPHE, true), (E, false)]), "ë");
        // ´ + space → the apostrophe itself.
        assert_eq!(type_keys(&mut st, &mut c, &[(APOSTROPHE, false), (SPACE, false)]), "'");
        // A sequence that doesn't exist: nothing, and the next key is clean.
        assert_eq!(type_keys(&mut st, &mut c, &[(APOSTROPHE, false), (X, false), (N, false)]), "n");
        // Without the compose table the dead key just vanished.
        let mut none = Compose::default();
        assert_eq!(type_keys(&mut st, &mut none, &[(APOSTROPHE, false), (A, false)]), "a");
    }

    #[test]
    fn keys_outside_a_sequence_type_what_they_did_before() {
        let mut c = Compose::for_locale("en_US.UTF-8");
        for (layout, variant) in [("us", ""), ("latam", "")] {
            let mut st = keymap(layout, variant);
            for key in (2..=13).chain(16..=27).chain(30..=41).chain(43..=53).chain([57]) {
                for shift in [false, true] {
                    let code = xkb::Keycode::new(key + 8);
                    if shift {
                        st.update_key(xkb::Keycode::new(42 + 8), xkb::KeyDirection::Down);
                    }
                    let sym = st.key_get_one_sym(code);
                    let before = st.key_get_utf8(code);
                    if shift {
                        st.update_key(xkb::Keycode::new(42 + 8), xkb::KeyDirection::Up);
                    }
                    // Dead keys of the layout (latam's ´ and ¨) are the change.
                    if (0xfe50..=0xfe8f).contains(&sym.raw()) {
                        continue;
                    }
                    let now = type_keys(&mut st, &mut c, &[(key, shift)]);
                    assert_eq!(now, before, "{layout} key {key} shift {shift}");
                }
            }
        }
    }
}
