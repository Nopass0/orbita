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
    /// Exactly one fresh left Alt+Shift combination.
    SwitchLayout,
}

/// State keyed by physical side rather than aggregate logical modifiers.
#[derive(Default)]
pub struct LayoutModifiers(u8);

impl LayoutModifiers {
    /// Update one PS/2 set 1 key. The caller passes the E0 flag, a code
    /// without its release bit, and true on a press (including repeats).
    pub fn feed(&mut self, extended: bool, code: u8, down: bool) -> ModifierEvent {
        let bit = match (extended, code) {
            (false, 0x2a) => LEFT_SHIFT,
            (false, 0x36) => 2,
            (false, 0x1d) => 4,
            (true, 0x1d) => 8,
            (false, 0x38) => LEFT_ALT,
            (true, 0x38) => RIGHT_ALT,
            _ => return ModifierEvent::Other,
        };
        let before = self.0;
        if down { self.0 |= bit; } else { self.0 &= !bit; }
        let chord = |b| b & SHIFT != 0 && b & LEFT_ALT != 0;
        if down && before & bit == 0 && (bit & (SHIFT | LEFT_ALT) != 0)
            && !chord(before) && chord(self.0) && self.0 & (CTRL | RIGHT_ALT) == 0
        {
            ModifierEvent::SwitchLayout
        } else {
            ModifierEvent::Handled
        }
    }

    /// Aggregate Shift, Ctrl and Alt for application input. Super handling
    /// remains in the desktop driver.
    pub fn logical(&self) -> Modifiers {
        Modifiers {
            shift: self.0 & SHIFT != 0,
            ctrl: self.0 & CTRL != 0,
            alt: self.0 & (LEFT_ALT | RIGHT_ALT) != 0,
            ..Modifiers::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
