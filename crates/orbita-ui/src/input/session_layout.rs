//! A validated, volatile keyboard override beside the built-in layouts.

use alloc::string::String;
use orbita_abi::keyboard_layout::{Layout, MappingTable};

/// One displayable candidate. Construction does not change active input or
/// the default layout that the desktop stores across boots.
pub struct SessionLayout {
    id: String,
    label: String,
    keys: MappingTable,
    selected: bool,
}

impl SessionLayout {
    /// Retain one already validated descriptor, except reserved built-in IDs.
    /// The source can be discarded; selection still requires an explicit action.
    pub fn new(layout: Layout<'_>) -> Option<Self> {
        if matches!(layout.id(), "en" | "ru") { return None; }
        let id = String::from(layout.id());
        let label = alloc::format!("{} [{}]", layout.label(), id);
        Some(Self { id, label, keys: layout.into_mapping(), selected: false })
    }

    /// ASCII, stable identifier for diagnostics and menu identity.
    pub fn id(&self) -> &str { &self.id }

    /// Display name plus the identifier; never a replacement for a built-in label.
    pub fn label(&self) -> &str { &self.label }

    /// Whether the candidate is selected in this session.
    pub fn selected(&self) -> bool { self.selected }

    /// Set the volatile choice. Neither the descriptor nor preferences are written.
    pub fn set_selected(&mut self, selected: bool) { self.selected = selected; }

    /// Override only a mapped printable key when selected. Other keys continue
    /// to the built-in text path. Call after filtering modifiers and key-up.
    pub fn text_for_set1(&self, code: u8, shift: bool) -> Option<char> {
        if !self.selected { return None; }
        self.keys.text_for(text_usage(code)?, shift)
    }
}

// PS/2 set 1 (nonextended) to Keyboard/Keypad-page HID usages. Only
// physical printable positions supported by the shared descriptor are listed.
fn text_usage(code: u8) -> Option<u8> {
    let use_id = match code {
        0x02..=0x0b => 0x1e + code - 2,
        0x0c => 0x2d, 0x0d => 0x2e,
        0x10..=0x19 => [0x14,0x1a,0x08,0x15,0x17,0x1c,0x18,0x0c,0x12,0x13][usize::from(code - 0x10)],
        0x1a => 0x2f, 0x1b => 0x30,
        0x1e..=0x26 => [0x04,0x16,0x07,0x09,0x0a,0x0b,0x0d,0x0e,0x0f][usize::from(code - 0x1e)],
        0x27 => 0x33, 0x28 => 0x34, 0x29 => 0x35, 0x2b => 0x31,
        0x2c..=0x32 => [0x1d,0x1b,0x06,0x19,0x05,0x11,0x10][usize::from(code - 0x2c)],
        0x33 => 0x36, 0x34 => 0x37, 0x35 => 0x38, 0x39 => 0x2c, 0x56 => 0x64,
        _ => return None,
    };
    Some(use_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_set1_usages_are_unique_and_exclude_controls() {
        let mut seen = [false; 0x65];
        for code in 0u8..=127 {
            if let Some(key) = text_usage(code) {
                assert!(!core::mem::replace(&mut seen[usize::from(key)], true));
            }
        }
        assert_eq!(seen.iter().filter(|&&p| p).count(), 49);
        for (scan, expected) in [(0x1e,0x04), (0x03,0x1f), (0x10,0x14), (0x39,0x2c), (0x56,0x64)] {
            assert_eq!(text_usage(scan), Some(expected));
        }
        for control in [0x01,0x0e,0x0f,0x1c,0x1d,0x2a,0x36,0x38,0x3b,0x45,0x5b,0xe0,0xe1] {
            assert_eq!(text_usage(control), None);
        }
    }

    #[test]
    fn opt_in_overrides_one_printable_position_and_can_be_cleared() {
        let parsed = Layout::parse("orbita-keyboard-layout-v1\nfr-demo\nFrançais\n1F\t00E9\t00C9\n".as_bytes()).unwrap();
        let mut layout = SessionLayout::new(parsed).unwrap();
        assert_eq!(layout.label(), "Français [fr-demo]");
        assert_eq!(layout.text_for_set1(0x03, false), None);
        layout.set_selected(true);
        assert_eq!(layout.text_for_set1(0x03, false), Some('é'));
        assert_eq!(layout.text_for_set1(0x03, true), Some('É'));
        assert_eq!(layout.text_for_set1(0x04, true), None);
        layout.set_selected(false);
        assert_eq!(layout.text_for_set1(0x03, true), None);
        let en = Layout::parse(b"orbita-keyboard-layout-v1\nen\nDemo\n1F\t0061\t0041\n").unwrap();
        assert!(SessionLayout::new(en).is_none());
    }
}
