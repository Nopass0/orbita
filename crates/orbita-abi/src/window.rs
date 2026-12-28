//! Optional protocol for client-decorated SDK windows. The owner is always
//! implicit. No word can name a foreign window, screen coordinate or pointer.

mod keyboard;
mod pressure;
pub use pressure::CanvasSample;
pub use keyboard::{CanvasInput, CanvasKey};

/// Which side draws the title bar and window controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decorations {
    /// The system renders the normal title bar.
    #[default]
    System,
    /// The application renders its own title bar, if any.
    Client,
}

/// Operations requested by the owner of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    /// Begin a move during a held pointer press within this window.
    Move,
    /// Begin resizing from an edge, using xdg_toplevel edge numbers.
    Resize(u8),
    /// Fill the display's usable area.
    Maximize,
    /// Restore the normal size.
    Restore,
    /// Send to the dock.
    Minimize,
    /// Close this window only.
    Close,
    /// Toggle between maximized and normal states.
    ToggleMaximize,
}

/// Shape of one VIEW_WINDOW request. All dimensions are in client pixels.
/// The title bar uses the source pixel grid on an interactive frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Set who draws the controls.
    Decorations(Decorations),
    /// Reserve the strip between the leading and trailing insets for moving.
    Titlebar(u16, u16, u16),
    /// Set min width, min height, max width and max height. Zero unsets a bound.
    Limits(u16, u16, u16, u16),
    /// Replace completed-click input with a richer input stream.
    EnableInput,
    /// Request text and editing keys after enabling pointer input.
    EnableKeyboard,
    /// Request atomic pen pressure on a previously enabled pointer stream.
    EnablePressure,
    /// Submit a command against the caller's window.
    Action(WindowAction),
}

/// Older kernels may return zero for an unknown call. Require an exact ACK.
pub const ACCEPTED: u64 = 0x4f57_494e_0000_0001;

impl Command {
    /// Serialize and reject contradictory bounds or invalid resize edges.
    pub fn encode(self) -> Option<[u64; 4]> {
        use WindowAction::*;
        let packet = match self {
            Self::Decorations(d) => [1, (d == Decorations::Client) as u64, 0, 0],
            Self::Titlebar(h, l, r) => [2, h.into(), l.into(), r.into()],
            Self::Limits(w, h, x, y) => [3, w.into(), h.into(), u64::from(x) | u64::from(y) << 16],
            Self::EnableInput => [4, 0, 0, 0],
            Self::EnableKeyboard => [12, 0, 0, 0],
            Self::EnablePressure => [13, 0, 0, 0],
            Self::Action(Resize(edge)) => [6, edge.into(), 0, 0],
            Self::Action(a) => [
                match a {
                    Move => 5,
                    Maximize => 7,
                    Restore => 8,
                    Minimize => 9,
                    Close => 10,
                    ToggleMaximize => 11,
                    Resize(_) => return None,
                },
                0,
                0,
                0,
            ],
        };
        (Self::decode(packet) == Some(self)).then_some(packet)
    }

    /// Strict decoding at the process boundary.
    pub fn decode(words: [u64; 4]) -> Option<Self> {
        use WindowAction::*;
        match words {
            [1, 0, 0, 0] => Some(Self::Decorations(Decorations::System)),
            [1, 1, 0, 0] => Some(Self::Decorations(Decorations::Client)),
            [2, h @ 0..=256, l @ 0..=8192, r @ 0..=8192] => {
                Some(Self::Titlebar(h as u16, l as u16, r as u16))
            }
            [3, w @ 0..=8192, h @ 0..=8192, packed] if packed <= u32::MAX as u64 => {
                let x = packed & 0xffff;
                let y = packed >> 16;
                if x > 8192 || y > 8192 || (x != 0 && x < w) || (y != 0 && y < h) {
                    return None;
                }
                Some(Self::Limits(w as u16, h as u16, x as u16, y as u16))
            }
            [4, 0, 0, 0] => Some(Self::EnableInput),
            [12, 0, 0, 0] => Some(Self::EnableKeyboard),
            [13, 0, 0, 0] => Some(Self::EnablePressure),
            [6, edge @ (1 | 2 | 4 | 5 | 6 | 8 | 9 | 10), 0, 0] => {
                Some(Self::Action(Resize(edge as u8)))
            }
            [op, 0, 0, 0] => Some(Self::Action(match op {
                5 => Move,
                7 => Maximize,
                8 => Restore,
                9 => Minimize,
                10 => Close,
                11 => ToggleMaximize,
                _ => return None,
            })),
            _ => None,
        }
    }
}

/// Opt-in input for a single interactive RGB frame. Positions are in the
/// last published image. A configure event is in physical client pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameInput {
    /// Left button pressed.
    Press { x: u16, y: u16 },
    /// Left button released or capture ended.
    Release { x: u16, y: u16 },
    /// Latest pointer position.
    Move { x: u16, y: u16 },
    /// A size or maximization change.
    Resize {
        width: u16,
        height: u16,
        maximized: bool,
    },
    /// Wait expired.
    Idle,
    /// The associated window no longer exists.
    Closed,
}

impl FrameInput {
    /// Tag input independently of legacy clicks and OV01 action indexes.
    pub fn encode(self) -> Option<u64> {
        let (tag, x, y) = match self {
            Self::Press { x, y } => (1u64, x, y),
            Self::Release { x, y } => (2, x, y),
            Self::Move { x, y } => (3, x, y),
            Self::Resize {
                width,
                height,
                maximized,
            } => (4 + u64::from(maximized), width, height),
            Self::Idle => return Some(0),
            Self::Closed => return Some(u64::MAX),
        };
        if tag < 4 {
            if x >= 1920 || y >= 1080 {
                return None;
            }
        } else if x == 0 || y == 0 {
            return None;
        }
        Some(0x5700_0000_0000_0000 | tag << 48 | u64::from(x) << 32 | u64::from(y) << 16)
    }

    /// Recognize exact encodings only, including all reserved bits.
    pub fn decode(word: u64) -> Option<Self> {
        let (x, y) = ((word >> 32) as u16, (word >> 16) as u16);
        let input = match word {
            0 => Self::Idle,
            u64::MAX => Self::Closed,
            _ => match (word >> 48) as u8 {
                1 => Self::Press { x, y },
                2 => Self::Release { x, y },
                3 => Self::Move { x, y },
                tag @ (4 | 5) => Self::Resize {
                    width: x,
                    height: y,
                    maximized: tag == 5,
                },
                _ => return None,
            },
        };
        (input.encode()? == word).then_some(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_only_commands_validate_bounds_edges_and_padding() {
        for command in [
            Command::Limits(380, 480, 0, 1080),
            Command::Titlebar(40, 36, 120),
            Command::EnableInput,
            Command::EnableKeyboard,
            Command::EnablePressure,
            Command::Decorations(Decorations::Client),
            Command::Action(WindowAction::Resize(10)),
            Command::Action(WindowAction::Minimize),
        ] {
            assert_eq!(Command::decode(command.encode().unwrap()), Some(command));
        }
        assert!(Command::Limits(490, 0, 489, 0).encode().is_none());
        for edge in [0, 3, 7, 11, 12, 255] {
            assert!(
                Command::Action(WindowAction::Resize(edge))
                    .encode()
                    .is_none()
            );
        }
        assert!(Command::decode([1, 1, 0, 11]).is_none());
        assert!(Command::decode([13, 0, 0, 1]).is_none());
        assert!(Command::decode([3, 0, 0, 1 << 32]).is_none());
    }

    #[test]
    fn extended_events_are_disjoint_from_clicks_and_label_actions() {
        for e in [
            FrameInput::Press { x: 0, y: 0 },
            FrameInput::Move { x: 1919, y: 1079 },
            FrameInput::Release { x: 4, y: 1 },
            FrameInput::Resize {
                width: 3440,
                height: 1440,
                maximized: true,
            },
        ] {
            let raw = e.encode().unwrap();
            assert_eq!(FrameInput::decode(raw), Some(e));
            assert!(FrameInput::decode(raw | 1).is_none());
            assert!(crate::view_action::decode_frame_click(raw).is_none());
            assert!(crate::view_action::decode(raw).is_none());
        }
        assert!(FrameInput::decode(crate::view_action::frame_click(2, 2).unwrap()).is_none());
        assert!(FrameInput::Move { x: 1920, y: 0 }.encode().is_none());
    }
}
