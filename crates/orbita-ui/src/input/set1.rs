//! Common physical-key decoder for PS/2 and VirtIO keyboards.
use super::layout_shortcut::{KeyboardLayout, LayoutModifiers, LayoutShortcut, ModifierEvent};
use super::session_layouts::SessionLayouts;
use super::{Key, KeyEvent};
use alloc::string::String;
use alloc::vec::Vec;

/// Декодер PS/2 set 1 → события `orbita-ui` (модификаторы, раскладка RU/EN).
#[derive(Default)]
pub struct KeyDecoder {
    ext: bool,
    /// State after the previous scan code.
    pub mods: LayoutModifiers,
}

const RU_LOWER: &[(u8, char)] = &[
    (0x10, 'й'),
    (0x11, 'ц'),
    (0x12, 'у'),
    (0x13, 'к'),
    (0x14, 'е'),
    (0x15, 'н'),
    (0x16, 'г'),
    (0x17, 'ш'),
    (0x18, 'щ'),
    (0x19, 'з'),
    (0x1A, 'х'),
    (0x1B, 'ъ'),
    (0x1E, 'ф'),
    (0x1F, 'ы'),
    (0x20, 'в'),
    (0x21, 'а'),
    (0x22, 'п'),
    (0x23, 'р'),
    (0x24, 'о'),
    (0x25, 'л'),
    (0x26, 'д'),
    (0x27, 'ж'),
    (0x28, 'э'),
    (0x2C, 'я'),
    (0x2D, 'ч'),
    (0x2E, 'с'),
    (0x2F, 'м'),
    (0x30, 'и'),
    (0x31, 'т'),
    (0x32, 'ь'),
    (0x33, 'б'),
    (0x34, 'ю'),
    (0x29, 'ё'),
];

impl KeyDecoder {
    /// No keys held, no pending extended prefix.
    pub fn new() -> KeyDecoder {
        KeyDecoder {
            ext: false,
            mods: LayoutModifiers::default(),
        }
    }

    /// Обрабатывает байт: добавляет события и набранный текст.
    pub fn feed(
        &mut self,
        sc: u8,
        keys: &mut Vec<KeyEvent>,
        text: &mut String,
        layout: &mut KeyboardLayout,
        external: &mut SessionLayouts,
        shortcut: LayoutShortcut,
    ) {
        if sc == 0xE0 {
            self.ext = true;
            return;
        }
        let down = sc & 0x80 == 0;
        let code = sc & 0x7F;
        let ext = core::mem::replace(&mut self.ext, false);
        match self.mods.feed_with_shortcut(ext, code, down, shortcut) {
            ModifierEvent::SwitchLayout => {
                if external.active().is_some() {
                    external.use_builtin();
                } else {
                    *layout = layout.next();
                }
                return;
            }
            ModifierEvent::Handled => return,
            ModifierEvent::Other => {}
        }
        let mods = self.mods.logical();
        let key = if ext {
            match code {
                0x48 => Some(Key::Up),
                0x50 => Some(Key::Down),
                0x4B => Some(Key::Left),
                0x4D => Some(Key::Right),
                0x47 => Some(Key::Home),
                0x4F => Some(Key::End),
                0x49 => Some(Key::PageUp),
                0x51 => Some(Key::PageDown),
                0x53 => Some(Key::Delete),
                0x1C => Some(Key::Enter),
                0x5B | 0x5C => Some(Key::Super),
                _ => None,
            }
        } else {
            match code {
                0x01 => Some(Key::Escape),
                0x0E => Some(Key::Backspace),
                0x0F => Some(Key::Tab),
                0x1C => Some(Key::Enter),
                0x39 => Some(Key::Space),
                0x3B..=0x44 => Some(Key::F(code - 0x3A)),
                0x57 => Some(Key::F(11)),
                0x58 => Some(Key::F(12)),
                _ => map_scancode_set1(code, false).and_then(Key::shortcut_char),
            }
        };
        if let Some(k) = key {
            keys.push(KeyEvent { key: k, down, mods });
        }
        if !down || mods.ctrl || mods.alt || mods.logo || ext {
            return;
        }
        if let Some(ch) = external
            .active()
            .and_then(|candidate| candidate.text_for_set1(code, mods.shift))
        {
            text.push(ch);
            return;
        }
        if code == 0x39 {
            text.push(' ');
            return;
        }
        if *layout == KeyboardLayout::Russian {
            if let Some((_, c)) = RU_LOWER.iter().find(|(s, _)| *s == code) {
                let c = if mods.shift {
                    c.to_uppercase().next().unwrap_or(*c)
                } else {
                    *c
                };
                text.push(c);
                return;
            }
        }
        if let Some(c) = map_scancode_set1(code, mods.shift) {
            if !c.is_control() {
                text.push(c);
            }
        }
    }
}

/// Printable US text for an unextended, make-only physical code.
pub fn map_scancode_set1(code: u8, shift: bool) -> Option<char> {
    let shifted_digit = match code {
        0x02 => '!',
        0x03 => '@',
        0x04 => '#',
        0x05 => '$',
        0x06 => '%',
        0x07 => '^',
        0x08 => '&',
        0x09 => '*',
        0x0A => '(',
        0x0B => ')',
        _ => '\0',
    };

    let ch = match code {
        0x02..=0x0B if shift => shifted_digit,
        0x02 => '1',
        0x03 => '2',
        0x04 => '3',
        0x05 => '4',
        0x06 => '5',
        0x07 => '6',
        0x08 => '7',
        0x09 => '8',
        0x0A => '9',
        0x0B => '0',
        0x0C => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0x0D => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0x10 => {
            if shift {
                'Q'
            } else {
                'q'
            }
        }
        0x11 => {
            if shift {
                'W'
            } else {
                'w'
            }
        }
        0x12 => {
            if shift {
                'E'
            } else {
                'e'
            }
        }
        0x13 => {
            if shift {
                'R'
            } else {
                'r'
            }
        }
        0x14 => {
            if shift {
                'T'
            } else {
                't'
            }
        }
        0x15 => {
            if shift {
                'Y'
            } else {
                'y'
            }
        }
        0x16 => {
            if shift {
                'U'
            } else {
                'u'
            }
        }
        0x17 => {
            if shift {
                'I'
            } else {
                'i'
            }
        }
        0x18 => {
            if shift {
                'O'
            } else {
                'o'
            }
        }
        0x19 => {
            if shift {
                'P'
            } else {
                'p'
            }
        }
        0x1A => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0x1B => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        0x1E => {
            if shift {
                'A'
            } else {
                'a'
            }
        }
        0x1F => {
            if shift {
                'S'
            } else {
                's'
            }
        }
        0x20 => {
            if shift {
                'D'
            } else {
                'd'
            }
        }
        0x21 => {
            if shift {
                'F'
            } else {
                'f'
            }
        }
        0x22 => {
            if shift {
                'G'
            } else {
                'g'
            }
        }
        0x23 => {
            if shift {
                'H'
            } else {
                'h'
            }
        }
        0x24 => {
            if shift {
                'J'
            } else {
                'j'
            }
        }
        0x25 => {
            if shift {
                'K'
            } else {
                'k'
            }
        }
        0x26 => {
            if shift {
                'L'
            } else {
                'l'
            }
        }
        0x27 => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0x28 => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        0x29 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        0x2B => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        0x2C => {
            if shift {
                'Z'
            } else {
                'z'
            }
        }
        0x2D => {
            if shift {
                'X'
            } else {
                'x'
            }
        }
        0x2E => {
            if shift {
                'C'
            } else {
                'c'
            }
        }
        0x2F => {
            if shift {
                'V'
            } else {
                'v'
            }
        }
        0x30 => {
            if shift {
                'B'
            } else {
                'b'
            }
        }
        0x31 => {
            if shift {
                'N'
            } else {
                'n'
            }
        }
        0x32 => {
            if shift {
                'M'
            } else {
                'm'
            }
        }
        0x33 => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0x34 => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0x35 => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0x39 => ' ',
        _ => return None,
    };
    Some(ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(layout: &mut KeyboardLayout, bytes: &[u8]) -> (Vec<KeyEvent>, String) {
        let mut keys = Vec::new();
        let mut text = String::new();
        let mut layouts = SessionLayouts::default();
        let mut decoder = KeyDecoder::new();
        for &sc in bytes {
            decoder.feed(
                sc,
                &mut keys,
                &mut text,
                layout,
                &mut layouts,
                LayoutShortcut::LeftAltShift,
            );
        }
        (keys, text)
    }

    #[test]
    fn text_layout_is_independent_of_physical_shortcuts_and_extended_positions() {
        let (keys, text) = decode(
            &mut KeyboardLayout::Russian,
            &[
                0x2a, 0x1e, 0x9e, 0xaa, 0xe0, 0x4b, 0xe0, 0xcb, 0x1d, 0x2e, 0xae, 0x9d,
            ],
        );
        assert_eq!(text, "Ф");
        assert_eq!(keys.len(), 6);
        assert_eq!(keys[0].key, Key::Char('a'));
        assert!(keys[0].mods.shift && !keys[1].down);
        assert_eq!(keys[2].key, Key::Left);
        assert_eq!(keys[4].key, Key::Char('c'));
        assert!(keys[4].mods.ctrl);
    }

    #[test]
    fn language_change_consumes_the_chord_and_preserves_shifted_punctuation() {
        let mut lang = KeyboardLayout::English;
        let (_, text) = decode(
            &mut lang,
            &[0x2a, 0x34, 0xb4, 0xaa, 0x38, 0x2a, 0xaa, 0xb8, 0x10, 0x90],
        );
        assert_eq!(lang, KeyboardLayout::Russian);
        assert_eq!(text, ">й");
    }
}
