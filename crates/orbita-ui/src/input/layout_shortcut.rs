//! Physical PS/2 modifiers and the built-in desktop keyboard layouts.

use super::Modifiers;

/// Built-in input mapping, separate from the display language.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KeyboardLayout {
    /// US English mapping.
    #[default]
    English,
    /// Russian ЙЦУКЕН letters.
    Russian,
}

impl KeyboardLayout {
    /// Length of the private desktop layout setting's version-one record.
    pub const PREFERENCE_SIZE: usize = 6;

    /// Encode a layout for the local desktop settings file, separate from the
    /// appearance snapshot and guest application ABI.
    ///
    /// ```
    /// use orbita_ui::input::layout_shortcut::KeyboardLayout;
    /// assert_eq!(KeyboardLayout::Russian.preference_bytes(), *b"OKL\x01RU");
    /// ```
    pub const fn preference_bytes(self) -> [u8; Self::PREFERENCE_SIZE] {
        match self {
            Self::English => *b"OKL\x01EN",
            Self::Russian => *b"OKL\x01RU",
        }
    }

    /// Read an exact version-one setting. Unknown layout IDs, versions and
    /// lengths return `None`; callers keep the built-in default.
    pub fn from_preference(bytes: &[u8]) -> Option<Self> {
        match bytes {
            b"OKL\x01EN" => Some(Self::English),
            b"OKL\x01RU" => Some(Self::Russian),
            _ => None,
        }
    }

    /// Two-letter label for the top bar.
    pub const fn label(self) -> &'static str {
        match self { Self::English => "EN", Self::Russian => "RU" }
    }

    /// The other installed layout in the built-in two-layout pilot.
    pub const fn next(self) -> Self {
        match self { Self::English => Self::Russian, Self::Russian => Self::English }
    }
}

/// System-wide desktop preset for switching the built-in input layouts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LayoutShortcut {
    /// Left Alt plus either Shift, matching the original desktop shortcut.
    #[default]
    LeftAltShift,
    /// Ctrl+Shift+Space; choosing this reserves the chord in desktop apps.
    CtrlShiftSpace,
    /// Switch by using the top-bar menu only.
    Disabled,
}

/// Private keyboard settings, stored independently of appearance and SDK ABI.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LayoutPreference {
    /// Built-in layout selected at shutdown.
    pub layout: KeyboardLayout,
    /// System-wide switch shortcut preset.
    pub shortcut: LayoutShortcut,
}

impl LayoutPreference {
    /// Maximum record size. Version 1 (layout only) remains readable.
    pub const SIZE: usize = 7;

    /// Encode the layout and shortcut as the exact version-2 file record.
    pub fn encode(self) -> [u8; Self::SIZE] {
        let layout = self.layout.preference_bytes();
        let shortcut = match self.shortcut {
            LayoutShortcut::LeftAltShift => 0,
            LayoutShortcut::CtrlShiftSpace => 1,
            LayoutShortcut::Disabled => 2,
        };
        [b'O', b'K', b'L', 2, layout[4], layout[5], shortcut]
    }

    /// Read a bounded v1 or v2 record; an invalid record has no effect.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if let Some(layout) = KeyboardLayout::from_preference(bytes) {
            return Some(Self { layout, shortcut: LayoutShortcut::default() });
        }
        let [b'O', b'K', b'L', 2, a, b, shortcut] = *bytes else { return None };
        let layout = KeyboardLayout::from_preference(&[b'O', b'K', b'L', 1, a, b])?;
        let shortcut = match shortcut {
            0 => LayoutShortcut::LeftAltShift,
            1 => LayoutShortcut::CtrlShiftSpace,
            2 => LayoutShortcut::Disabled,
            _ => return None,
        };
        Some(Self { layout, shortcut })
    }
}

const LEFT_SHIFT: u8 = 1;
const SHIFT: u8 = LEFT_SHIFT | 2;
const CTRL: u8 = 4 | 8;
const LEFT_ALT: u8 = 16;
const RIGHT_ALT: u8 = 32;

/// Result of processing one decoded set 1 modifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModifierEvent {
    /// Not a tracked modifier.
    Other,
    /// Consumed as a modifier, with no text.
    Handled,
    /// Exactly one fresh activation of the configured layout shortcut.
    SwitchLayout,
}

/// State keyed by physical side rather than aggregate logical modifiers.
#[derive(Default)]
pub struct LayoutModifiers {
    bits: u8,
    super_held: u8,
    space_held: bool,
    suppress_space: bool,
}

impl LayoutModifiers {
    /// Update one PS/2 set 1 key. The caller passes the E0 flag, a code
    /// without its release bit, and true on a press (including repeats).
    pub fn feed(&mut self, extended: bool, code: u8, down: bool) -> ModifierEvent {
        self.feed_with_shortcut(extended, code, down, LayoutShortcut::default())
    }

    /// Route a physical key with the chosen preset. Once a Space press is
    /// consumed, its repeats and its release are consumed even if the modifier
    /// or the selected preset changes first.
    pub fn feed_with_shortcut(&mut self, extended: bool, code: u8, down: bool, shortcut: LayoutShortcut) -> ModifierEvent {
        if extended && matches!(code, 0x5b | 0x5c) {
            let bit = if code == 0x5b { 1 } else { 2 };
            if down { self.super_held |= bit; } else { self.super_held &= !bit; }
            return ModifierEvent::Other;
        }
        if !extended && code == 0x39 {
            let first = down && !self.space_held;
            self.space_held = down;
            if self.suppress_space {
                if !down { self.suppress_space = false; }
                return ModifierEvent::Handled;
            }
            if first && shortcut == LayoutShortcut::CtrlShiftSpace
                && self.bits & CTRL != 0 && self.bits & SHIFT != 0
                && self.bits & (LEFT_ALT | RIGHT_ALT) == 0 && self.super_held == 0
            {
                self.suppress_space = true;
                return ModifierEvent::SwitchLayout;
            }
            return ModifierEvent::Other;
        }
        let bit = match (extended, code) {
            (false, 0x2a) => LEFT_SHIFT,
            (false, 0x36) => 2,
            (false, 0x1d) => 4,
            (true, 0x1d) => 8,
            (false, 0x38) => LEFT_ALT,
            (true, 0x38) => RIGHT_ALT,
            _ => return ModifierEvent::Other,
        };
        let before = self.bits;
        if down { self.bits |= bit; } else { self.bits &= !bit; }
        let chord = |b| b & SHIFT != 0 && b & LEFT_ALT != 0;
        if shortcut == LayoutShortcut::LeftAltShift && self.super_held == 0
            && down && before & bit == 0 && (bit & (SHIFT | LEFT_ALT) != 0)
            && !chord(before) && chord(self.bits) && self.bits & (CTRL | RIGHT_ALT) == 0
        {
            ModifierEvent::SwitchLayout
        } else {
            ModifierEvent::Handled
        }
    }

    /// Aggregate left and right modifiers, including Super. Physical
    /// Super events remain available for the standalone launcher key.
    pub fn logical(&self) -> Modifiers {
        Modifiers {
            shift: self.bits & SHIFT != 0,
            ctrl: self.bits & CTRL != 0,
            alt: self.bits & (LEFT_ALT | RIGHT_ALT) != 0,
            logo: self.super_held != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_super_chord_is_visible_until_both_physical_keys_are_up() {
        let mut modifiers = LayoutModifiers::default();
        modifiers.feed(true, 0x5b, true);
        modifiers.feed(false, 0x26, true);
        assert!(modifiers.logical().logo);
        modifiers.feed(true, 0x5c, true);
        modifiers.feed(true, 0x5b, false);
        assert!(modifiers.logical().logo);
        modifiers.feed(true, 0x5c, false);
        assert!(!modifiers.logical().logo);
    }

    #[test]
    fn both_orders_switch_once_even_with_repeats_or_other_shift() {
        for (first, second) in [(0x2a, 0x38), (0x38, 0x2a)] {
            let mut s = LayoutModifiers::default();
            assert_eq!(s.feed(false, first, true), ModifierEvent::Handled);
            assert_eq!(s.feed(false, second, true), ModifierEvent::SwitchLayout);
            for _ in 0..4 {
                assert_eq!(s.feed(false, second, true), ModifierEvent::Handled);
            }
            assert_eq!(s.feed(false, 0x36, true), ModifierEvent::Handled);
            s.feed(false, 0x38, false);
            assert_eq!(s.feed(false, 0x38, true), ModifierEvent::SwitchLayout);
        }
    }

    #[test]
    fn releases_are_side_specific_and_e0_fake_shift_is_ignored() {
        let mut s = LayoutModifiers::default();
        s.feed(false, 0x2a, true);
        s.feed(false, 0x36, true);
        assert_eq!(s.feed(true, 0x2a, false), ModifierEvent::Other);
        s.feed(false, 0x2a, false);
        s.feed(false, 0x1d, true);
        s.feed(true, 0x1d, true);
        s.feed(false, 0x1d, false);
        assert!(s.logical().shift && s.logical().ctrl);
        s.feed(true, 0x1d, false);
        s.feed(false, 0x36, false);
        assert!(!s.logical().shift && !s.logical().ctrl);
    }

    #[test]
    fn ctrl_and_right_alt_never_trigger_or_toggle_after_release() {
        let mut s = LayoutModifiers::default();
        s.feed(false, 0x2a, true);
        assert_eq!(s.feed(true, 0x38, true), ModifierEvent::Handled);
        s.feed(true, 0x38, false);
        s.feed(false, 0x1d, true);
        assert_eq!(s.feed(false, 0x38, true), ModifierEvent::Handled);
        s.feed(false, 0x1d, false);
        assert_eq!(s.feed(false, 0x38, true), ModifierEvent::Handled);
    }

    #[test]
    fn chosen_shortcut_consumes_one_space_and_its_release() {
        let mut keys = LayoutModifiers::default();
        let preset = LayoutShortcut::CtrlShiftSpace;
        let mut feed = |code, down| keys.feed_with_shortcut(false, code, down, preset);
        assert_eq!(feed(0x1d, true), ModifierEvent::Handled);
        assert_eq!(feed(0x2a, true), ModifierEvent::Handled);
        assert_eq!(feed(0x39, true), ModifierEvent::SwitchLayout);
        assert_eq!(feed(0x39, true), ModifierEvent::Handled);
        assert_eq!(feed(0x1d, false), ModifierEvent::Handled);
        assert_eq!(feed(0x39, false), ModifierEvent::Handled);
        assert_eq!(feed(0x39, true), ModifierEvent::Other);
        assert_eq!(feed(0x39, false), ModifierEvent::Other);
    }

    #[test]
    fn disabled_and_extra_modifier_do_not_capture_space() {
        for preset in [LayoutShortcut::Disabled, LayoutShortcut::CtrlShiftSpace] {
            let mut keys = LayoutModifiers::default();
            keys.feed_with_shortcut(false, 0x1d, true, preset);
            keys.feed_with_shortcut(false, 0x2a, true, preset);
            keys.feed_with_shortcut(true, 0x5b, true, preset);
            assert_eq!(keys.feed_with_shortcut(false, 0x39, true, preset), ModifierEvent::Other);
        }
        let mut keys = LayoutModifiers::default();
        let off = LayoutShortcut::Disabled;
        keys.feed_with_shortcut(false, 0x38, true, off);
        assert_eq!(keys.feed_with_shortcut(false, 0x2a, true, off), ModifierEvent::Handled);
    }

    #[test]
    fn stored_shortcut_settings_read_v1_and_reject_unknown_presets() {
        let value = LayoutPreference {layout: KeyboardLayout::Russian, shortcut: LayoutShortcut::CtrlShiftSpace};
        assert_eq!(LayoutPreference::decode(&value.encode()), Some(value));
        assert_eq!(LayoutPreference::decode(b"OKL\x01RU").unwrap().shortcut, LayoutShortcut::LeftAltShift);
        assert_eq!(LayoutPreference::decode(b"OKL\x02RU\x03"), None);
    }

    #[test]
    fn layout_preference_is_exact_and_versioned() {
        for value in [KeyboardLayout::English, KeyboardLayout::Russian] {
            let valid = value.preference_bytes();
            assert_eq!(KeyboardLayout::from_preference(&valid), Some(value));
            for len in 0..valid.len() {
                assert_eq!(KeyboardLayout::from_preference(&valid[..len]), None);
            }
        }
        for invalid in [b"OKL\x00RU".as_slice(), b"OKL\x01DE", b"OKL\x01ru", b"OKL\x01RU!", b"BAD\x01RU"] {
            assert_eq!(KeyboardLayout::from_preference(invalid), None);
        }
    }

    #[test]
    fn layout_does_not_change_appearance_language() {
        let mut settings = crate::shell::Settings::default();
        let before = settings.appearance();
        assert_eq!(settings.keyboard_layout.label(), "EN");
        settings.keyboard_layout = settings.keyboard_layout.next();
        assert_eq!(settings.keyboard_layout.label(), "RU");
        assert_eq!(settings.appearance(), before);
        settings.set_appearance(before);
        assert_eq!(settings.keyboard_layout, KeyboardLayout::Russian);
    }
}
