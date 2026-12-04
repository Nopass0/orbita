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
pub const IMAGE_LIMIT: u64 = 32 * 1024 * 1024;
/// Vertex mailbox: three 12-byte vertices, each containing clip-space XY (LE f32)
/// and four RGBA bytes. TRIANGLE renders over FRAME and returns BGRA pixels at RESULT_FRAME.
pub const VERTICES: u64 = 0xb000;
pub const TRIANGLE: u16 = 0x52c;
pub const RESULT_FRAME: u64 = 0x0140_0000;
