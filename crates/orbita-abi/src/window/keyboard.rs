//! Text and editing commands are opt-in. The original pointer protocol
//! remains decodable by applications built before keyboard support.
use super::FrameInput;

/// An editing key or a layout-independent control chord.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CanvasKey {
    /// Insert a paragraph or accept the current value.
    Enter,
    /// Delete one item before the caret.
    Backspace,
    /// Delete one item after the caret.
    Delete,
    /// Advance focus.
    Tab,
    /// Cancel selection or editing.
    Escape,
    /// Move to the left.
    Left,
    /// Move to the right.
    Right,
    /// Move up.
    Up,
    /// Move down.
    Down,
    /// Move to start.
    Home,
    /// Move to end.
    End,
    /// Move up one page.
    PageUp,
    /// Move down one page.
    PageDown,
    /// US physical letter a..z, sent only with Control.
    Letter(char),
}

const EDIT: [CanvasKey; 13] = {
    use CanvasKey::*;
    [
        Enter, Backspace, Delete, Tab, Escape, Left, Right, Up, Down, Home, End, PageUp, PageDown,
    ]
};

/// Input for an RGB surface that explicitly requested keyboard events.
/// Typed characters carry layout and Shift translation from the desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CanvasInput {
    /// Existing pointer, resize, timeout or close encoding.
    Frame(FrameInput),
    /// A Unicode scalar value, excluding control characters.
    Text(char),
    /// A key press, including auto-repeat. Releases are local to the shell.
    Key {
        /// Editing operation.
        key: CanvasKey,
        /// Control was held when the key was pressed.
        ctrl: bool,
        /// Shift was held when the key was pressed.
        shift: bool,
    },
}

const CHAR: u64 = 0x5706_0000_0000_0000;
const KEY: u64 = 0x5707_0000_0000_0000;

impl CanvasInput {
    /// Encode one event with zeroed reserved bits.
    pub fn encode(self) -> Option<u64> {
        Some(match self {
            Self::Frame(v) => return v.encode(),
            Self::Text(c) if !c.is_control() => CHAR | (c as u64) << 16,
            Self::Text(_) => return None,
            Self::Key { key, ctrl, shift } => {
                let code = match key {
                    CanvasKey::Letter(c) if ctrl && c.is_ascii_lowercase() => c as u64,
                    CanvasKey::Letter(_) => return None,
                    _ => 1 + EDIT.iter().position(|k| *k == key)? as u64,
                };
                KEY | (code << 32) | (u64::from(ctrl) << 17) | (u64::from(shift) << 16)
            }
        })
    }

    /// Reject malformed text, unknown keys, and non-canonical packets.
    pub fn decode(word: u64) -> Option<Self> {
        let v = match word & 0xffff_0000_0000_0000 {
            CHAR => Self::Text(char::from_u32((word >> 16) as u32)?),
            KEY => {
                let code = (word >> 32) as u16;
                Self::Key {
                    key: match code {
                        97..=122 => CanvasKey::Letter(char::from(code as u8)),
                        _ => *EDIT.get(usize::from(code.checked_sub(1)?))?,
                    },
                    ctrl: word & (1 << 17) != 0,
                    shift: word & (1 << 16) != 0,
                }
            }
            _ => return FrameInput::decode(word).map(Self::Frame),
        };
        (v.encode()? == word).then_some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_edit_and_shortcut_are_distinct_from_clicks_and_actions() {
        for v in
            [' ', 'й', 'é', '漢', '🛸']
                .map(CanvasInput::Text)
                .into_iter()
                .chain(EDIT.into_iter().chain([CanvasKey::Letter('s')]).map(|key| {
                    CanvasInput::Key {
                        key,
                        ctrl: true,
                        shift: true,
                    }
                }))
        {
            let raw = v.encode().unwrap();
            assert_eq!(CanvasInput::decode(raw), Some(v));
            assert_eq!(FrameInput::decode(raw), None);
            assert_eq!(crate::view_action::decode_frame_click(raw), None);
            assert_eq!(crate::view_action::decode(raw), None);
            assert!(CanvasInput::decode(raw | 1).is_none());
        }
        let e = FrameInput::Press { x: 576, y: 30 };
        assert_eq!(
            CanvasInput::decode(e.encode().unwrap()),
            Some(CanvasInput::Frame(e))
        );
        assert_eq!(
            CanvasInput::decode(0),
            Some(CanvasInput::Frame(FrameInput::Idle))
        );
        assert_eq!(
            CanvasInput::decode(u64::MAX),
            Some(CanvasInput::Frame(FrameInput::Closed))
        );
    }
    #[test]
    fn invalid_scalars_controls_and_stray_modifier_bits_are_rejected() {
        for raw in [
            CHAR,
            CHAR | 10 << 16,
            CHAR | 0xd800 << 16,
            CHAR | 0x110000 << 16,
            KEY,
            KEY | 14 << 32,
            KEY | 97 << 32,
            KEY | 1 << 32 | 4 << 16,
        ] {
            assert!(CanvasInput::decode(raw).is_none());
        }
        for (c, ctrl) in [('a', false), ('Z', true), ('я', true)] {
            assert!(
                CanvasInput::Key {
                    key: CanvasKey::Letter(c),
                    ctrl,
                    shift: false
                }
                .encode()
                .is_none()
            );
        }
    }
}
