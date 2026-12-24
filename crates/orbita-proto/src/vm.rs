//! Orbita VM direct-boot v1. Addresses are guest physical, identity mapped.
//! The disk mailbox transfers one sector synchronously on a single vCPU.
#![allow(missing_docs)]

pub const ENTRY: &[u8] = b"orbita_vm_boot_v1";
pub const COOKIE: u64 = 0x4f52_4256_4d00_0001;
pub const RAM_END: u64 = 0x1000_0000;
pub const HEAP: u64 = 0x0400_0000;
pub const STACK_TOP: u64 = 0x0080_0000;
pub const BOUNCE: u64 = 0x9000;
pub const ADAPTER_NAME: u64 = 0xa000;
pub const FRAME: u64 = 0x0100_0000;
pub const WIDTH: usize = 800;
pub const HEIGHT: usize = 600;
pub const SECTORS: u16 = 0x510;
pub const READ: u16 = 0x514;
pub const WRITE: u16 = 0x518;
pub const STATUS: u16 = 0x51c;
pub const PRESENT: u16 = 0x520;
pub const CONSOLE: u16 = 0x524;
pub const EXIT: u16 = 0x528;
pub const IMAGE_BASE: u64 = 0x1_4000_0000;
pub const IMAGE_LIMIT: u64 = 64 * 1024 * 1024;
/// Vertex mailbox: three 12-byte vertices, each containing clip-space XY (LE f32)
/// and four RGBA bytes. TRIANGLE renders over FRAME and returns BGRA pixels at RESULT_FRAME.
pub const VERTICES: u64 = 0xb000;
pub const TRIANGLE: u16 = 0x52c;
pub const RESULT_FRAME: u64 = 0x0140_0000;

/// Optional v1 display and input ports. An older machine reads zero and
/// continues to use the original 800×600 display and terminal.
pub const DISPLAY: u16 = 0x530;
pub const EVENT: u16 = 0x534;
pub const IDLE: u16 = 0x538;
pub const PROCESSOR: u16 = 0x53c;
pub const CPU_KVM: u32 = 1;
pub const CPU_WHP: u32 = 2;
pub const DESKTOP: u32 = 1;
pub const PHONE: u32 = 2;

pub const fn dimensions(profile: u32) -> (usize, usize) {
    match profile {
        DESKTOP => (1280, 800),
        PHONE => (480, 1040),
        _ => (WIDTH, HEIGHT),
    }
}

/// One sample per host transition. A single 32-bit read preserves the order
/// of taps, key releases and moves, even when rendering is slower than input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Pointer {
        x: u16,
        y: u16,
        buttons: u8,
        wheel: i8,
    },
    Key {
        scan: u8,
        extended: bool,
        down: bool,
    },
    Close,
}
impl Sample {
    pub fn encode(self) -> u32 {
        match self {
            Self::Pointer {
                x,
                y,
                buttons,
                wheel,
            } => {
                (1 << 30)
                    | u32::from(x.min(2047))
                    | (u32::from(y.min(2047)) << 11)
                    | (u32::from(buttons & 7) << 22)
                    | (u32::from(wheel.clamp(-16, 15) as u8 & 31) << 25)
            }
            Self::Key {
                scan,
                extended,
                down,
            } => {
                (2 << 30)
                    | u32::from(scan & 127)
                    | (u32::from(extended) << 7)
                    | (u32::from(down) << 8)
            }
            Self::Close => 3 << 30,
        }
    }
    pub fn decode(word: u32) -> Option<Self> {
        match word >> 30 {
            1 => Some(Self::Pointer {
                x: (word & 2047) as u16,
                y: ((word >> 11) & 2047) as u16,
                buttons: ((word >> 22) & 7) as u8,
                wheel: ((word << 2) as i32 >> 27) as i8,
            }),
            2 if word & 0x3fff_fe00 == 0 && word & 127 != 0 => Some(Self::Key {
                scan: (word & 127) as u8,
                extended: word & 128 != 0,
                down: word & 256 != 0,
            }),
            3 if word == 3 << 30 => Some(Self::Close),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_display_fits_the_mailbox_pair() {
        for mode in [0, PHONE, DESKTOP, u32::MAX] {
            let (w, h) = dimensions(mode);
            assert!(w <= 2048 && h <= 2048);
            assert!(FRAME + (w * h * 4) as u64 <= RESULT_FRAME);
            assert!(RESULT_FRAME + (w * h * 4) as u64 <= 0x0200_0000);
        }
    }
    #[test]
    fn input_words_keep_wheel_direction_and_extended_key_edges() {
        for wheel in -16..=15 {
            for buttons in 0..=7 {
                let e = Sample::Pointer {
                    x: 1279,
                    y: 1039,
                    buttons,
                    wheel,
                };
                assert_eq!(Sample::decode(e.encode()), Some(e));
            }
        }
        for extended in [true, false] {
            for down in [true, false] {
                let k = Sample::Key {
                    scan: 0x53,
                    extended,
                    down,
                };
                assert_eq!(Sample::decode(k.encode()), Some(k));
            }
        }
        assert_eq!(Sample::decode(0), None);
        assert_eq!(Sample::decode(u32::MAX), None);
        assert_eq!(Sample::decode(2 << 30), None);
        assert_eq!(Sample::decode(Sample::Close.encode()), Some(Sample::Close));
    }
}
