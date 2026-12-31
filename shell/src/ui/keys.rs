//! Keyboard translation with libxkbcommon, fed by core X events.
//!
//! The keymap is compiled from the root window's `_XKB_RULES_NAMES` (what
//! `setxkbmap` sets), and each event's modifier/group state is applied with
//! `update_mask`, so no libxcb connection is needed.
//!
//! On Wayland the compositor sends the keymap itself (`load_string`) and the
//! modifier state (`set_mods`); the event masks passed in are then ignored
//! and `mask` gives the X-style mask of the current state.

use xkbcommon::xkb;

use super::element::KeyPress;

pub struct Keyboard {
    ctx: xkb::Context,
    state: Option<xkb::State>,
    /// The modifier state comes from the compositor (Wayland).
    external: bool,
}

/// A translated key: the contract-level `KeyPress` plus the raw keysym for
/// editing keys the contract has no variant for (Home, End, Delete).
pub struct Key {
    pub press: KeyPress,
    pub sym: u32,
}

impl Key {
    /// A key that comes already translated: keysym, text and event mask.
    pub fn typed(sym: u32, text: String, mask: u16) -> Key {
        let ctrl = mask & 0x04 != 0;
        let press = match sym {
            0xff1b => KeyPress::Escape,
            0xff0d | 0xff8d => KeyPress::Enter,
            0xff52 => KeyPress::Up,
            0xff54 => KeyPress::Down,
            0xff51 => KeyPress::Left,
            0xff53 => KeyPress::Right,
            0xfe20 => KeyPress::BackTab,
            0xff09 if mask & 0x01 != 0 => KeyPress::BackTab,
            0xff09 => KeyPress::Tab,
            // Emacs/readline list keys: Ctrl+N / Ctrl+P.
            0x6e | 0x4e if ctrl => KeyPress::Down,
            0x70 | 0x50 if ctrl => KeyPress::Up,
            0xff08 => KeyPress::Backspace,
            0xffff | 0xff9f => KeyPress::Delete,
            0xff55 | 0xff9a => KeyPress::PageUp,
            0xff56 | 0xff9b => KeyPress::PageDown,
            0xff50 | 0xff95 => KeyPress::Home,
            0xff57 | 0xff9c => KeyPress::End,
            _ if !ctrl && !text.is_empty() && !text.chars().any(|c| c.is_control()) => KeyPress::Char(text),
            _ => KeyPress::Other,
        };
        Key { press, sym }
    }
}

impl Keyboard {
    pub fn new() -> Self {
        Self { ctx: xkb::Context::new(xkb::CONTEXT_NO_FLAGS), state: None, external: false }
    }

    /// Compile a text keymap (`wl_keyboard.keymap`). False if it did not compile.
    pub fn load_string(&mut self, keymap: String) -> bool {
        let keymap = keymap.trim_end_matches('\0').to_string();
        let km = xkb::Keymap::new_from_string(&self.ctx, keymap, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
        self.external = true;
        self.state = km.map(|km| xkb::State::new(&km));
        self.state.is_some()
    }

    /// Modifier state from `wl_keyboard.modifiers`.
    pub fn set_mods(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if let Some(st) = self.state.as_mut() {
            st.update_mask(depressed, latched, locked, 0, 0, group);
        }
    }

    /// The current state as a core X event mask (Shift 0x01, Lock 0x02,
    /// Control 0x04, Mod1..Mod5 0x08..0x80, group in bits 13-14).
    pub fn mask(&self) -> u16 {
        let Some(st) = self.state.as_ref() else {
            return 0;
        };
        let names = [
            xkb::MOD_NAME_SHIFT,
            xkb::MOD_NAME_CAPS,
            xkb::MOD_NAME_CTRL,
            xkb::MOD_NAME_ALT,
            xkb::MOD_NAME_NUM,
            xkb::MOD_NAME_MOD3,
            xkb::MOD_NAME_LOGO,
            xkb::MOD_NAME_ISO_LEVEL3_SHIFT,
        ];
        let mut mask = 0u16;
        for (bit, name) in names.iter().enumerate() {
            if st.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE) {
                mask |= 1 << bit;
            }
        }
        mask | ((st.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE) as u16 & 3) << 13)
    }

    /// The key auto-repeats while held (not modifiers, by the keymap).
    pub fn repeats(&self, keycode: u8) -> bool {
        self.state.as_ref().is_some_and(|st| st.get_keymap().key_repeats(xkb::Keycode::new(keycode as u32)))
    }

    /// (Re)compile the keymap. `names` = rules, model, layout, variant, options.
    pub fn load(&mut self, names: &[String]) {
        let g = |i: usize| names.get(i).cloned().unwrap_or_default();
        let options = Some(g(4)).filter(|s| !s.is_empty());
        let km = xkb::Keymap::new_from_names(&self.ctx, &g(0), &g(1), &g(2), &g(3), options, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .or_else(|| xkb::Keymap::new_from_names(&self.ctx, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS));
        self.state = km.map(|km| xkb::State::new(&km));
    }

    pub fn is_loaded(&self) -> bool {
        self.state.is_some()
    }

    fn apply_mask(&mut self, mask: u16) -> Option<&mut xkb::State> {
        let st = self.state.as_mut()?;
        if self.external {
            return Some(st);
        }
        let mods = (mask & 0xff) as u32;
        let lock = mods & (0x02 | 0x10); // Lock, Mod2 (NumLock)
        let group = ((mask >> 13) & 3) as u32;
        st.update_mask(mods & !lock, 0, lock, 0, 0, group);
        Some(st)
    }

    /// Keysym on the first level of the key in the event's layout: what
    /// i3's `bindsym` names (`s` for Shift+S, `Print` for Shift+Print).
    pub fn base_sym(&mut self, keycode: u8, mask: u16) -> u32 {
        let Some(st) = self.apply_mask(mask) else {
            return 0;
        };
        let kc = xkb::Keycode::new(keycode as u32);
        let layout = st.key_get_layout(kc);
        let km = st.get_keymap();
        km.key_get_syms_by_level(kc, layout, 0).first().map_or(0, |s| s.raw())
    }

    /// Translate a core KeyPress (`detail`, `state`).
    pub fn translate(&mut self, keycode: u8, mask: u16) -> Key {
        let Some(st) = self.apply_mask(mask) else {
            return Key { press: KeyPress::Other, sym: 0 };
        };
        let kc = xkb::Keycode::new(keycode as u32);
        Key::typed(st.key_get_one_sym(kc).raw(), st.key_get_utf8(kc), mask)
    }
}
