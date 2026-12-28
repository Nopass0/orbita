//! Atomic pressure and position for interactive frames that opt in.
//! Existing CanvasInput packets, including releases, are unchanged.
use super::{CanvasInput, FrameInput};

/// One pointer, keyboard, resize or lifecycle event for a drawing surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CanvasSample {
    /// Existing canvas event, in the public image's pixel coordinates.
    pub input: CanvasInput,
    /// Measured tip pressure, 0 through 65535. Only present on pen press
    /// and captured motion. Zero is a valid reading, distinct from None.
    pub pressure: Option<u16>,
}

impl From<CanvasInput> for CanvasSample {
    fn from(input: CanvasInput) -> Self {
        Self {
            input,
            pressure: None,
        }
    }
}

const PRESS: u64 = 0x5708_0000_0000_0000;
const MOVE: u64 = 0x5709_0000_0000_0000;
const TAG: u64 = 0xffff_0000_0000_0000;

impl CanvasSample {
    /// Encode a single event. Leave all previous encodings intact.
    pub fn encode(self) -> Option<u64> {
        let word = self.input.encode()?;
        let Some(pressure) = self.pressure else {
            return Some(word);
        };
        let tag = match self.input {
            CanvasInput::Frame(FrameInput::Press { .. }) => PRESS,
            CanvasInput::Frame(FrameInput::Move { .. }) => MOVE,
            _ => return None,
        };
        Some(tag | (word & !TAG) | u64::from(pressure))
    }

    /// Decode a strictly bounded pen sample or an ordinary canvas event.
    pub fn decode(word: u64) -> Option<Self> {
        let (x, y) = ((word >> 32) as u16, (word >> 16) as u16);
        let frame = match word & TAG {
            PRESS => FrameInput::Press { x, y },
            MOVE => FrameInput::Move { x, y },
            _ => return CanvasInput::decode(word).map(Self::from),
        };
        let sample = Self {
            input: CanvasInput::Frame(frame),
            pressure: Some(word as u16),
        };
        (sample.encode()? == word).then_some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_roundtrips_without_aliasing_legacy_input_or_actions() {
        for pressure in [0, 1, 32768, 65535] {
            for frame in [
                FrameInput::Press { x: 0, y: 0 },
                FrameInput::Move { x: 1919, y: 1079 },
            ] {
                let sample = CanvasSample {
                    input: CanvasInput::Frame(frame),
                    pressure: Some(pressure),
                };
                let word = sample.encode().unwrap();
                assert_eq!(CanvasSample::decode(word), Some(sample));
                assert!(CanvasInput::decode(word).is_none());
                assert!(FrameInput::decode(word).is_none());
                assert!(crate::view_action::decode_frame_click(word).is_none());
                assert!(crate::view_action::decode(word).is_none());
            }
        }
        assert!(CanvasSample::decode(PRESS | (1920 << 32)).is_none());
        assert!(CanvasSample::decode(MOVE | (1080 << 16)).is_none());
        assert!(CanvasSample::decode(0x570a_0000_0000_0000).is_none());
    }

    #[test]
    fn legacy_packets_remain_byte_identical_and_only_contact_can_have_pressure() {
        for input in [
            CanvasInput::Text('А'),
            CanvasInput::Frame(FrameInput::Release { x: 4, y: 8 }),
            CanvasInput::Frame(FrameInput::Idle),
            CanvasInput::Frame(FrameInput::Closed),
            CanvasInput::Frame(FrameInput::Resize {
                width: 640,
                height: 480,
                maximized: false,
            }),
        ] {
            let word = input.encode().unwrap();
            assert_eq!(CanvasSample::decode(word), Some(input.into()));
            assert_eq!(CanvasSample::from(input).encode(), Some(word));
            assert!(
                CanvasSample {
                    input,
                    pressure: Some(0)
                }
                .encode()
                .is_none()
            );
        }
    }
}
