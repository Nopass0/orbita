//! SYSTEM_INFO is caller-sized even when a PE32 program asks for the
//! native processor architecture. All addresses refer to its own map.
use super::{Error, Memory, Reply, Result};
use crate::native::{PAGE, WinHeap};

const X86: (u16, u32) = (0, 586);
const AMD64: (u16, u32) = (9, 8664);

// CPUID.1:EAX. Family 15 uses the extended family, and both families 6
// and 15 include the upper four model bits. For x86 SYSTEM_INFO the
// model is the high byte of wProcessorRevision and stepping the low one.
fn revision(signature: u32) -> (u16, u16) {
    let family = (signature >> 8) & 15;
    let mut model = (signature >> 4) & 15;
    if family == 6 || family == 15 {
        model |= (signature >> 12) & 0xf0;
    }
    let level = if family == 15 {
        family + ((signature >> 20) & 0xff)
    } else {
        family
    };
    (level as u16, ((model << 8) | (signature & 15)) as u16)
}

pub(super) fn info(mem: &mut Memory, out: u64, native: bool) -> Result<Reply> {
    let (count, signature) = mem.native_host()?.processors().ok_or(Error::Service)?;
    let word = mem.word;
    if count == 0 || count > word as u32 * 8 {
        return Err(Error::Service);
    }
    // Processor numbers are dense in the single group maintained by
    // Orbita. This also handles all 64 bits without shifting by 64.
    let mask = u64::MAX >> (64 - count);
    let short = word == 4;
    let (arch, kind) = if short && !native { X86 } else { AMD64 };
    let (first, last, granularity) = WinHeap::system_layout(short);
    let (level, revision) = revision(signature);

    let mut buf = [0u8; 48];
    buf[..2].copy_from_slice(&arch.to_le_bytes());
    // wReserved stays zero. There is no padding after dwPageSize.
    buf[4..8].copy_from_slice(&(PAGE as u32).to_le_bytes());
    let mut pos = 8;
    for value in [first, last, mask] {
        buf[pos..pos + word].copy_from_slice(&value.to_le_bytes()[..word]);
        pos += word;
    }
    for value in [count, kind, granularity] {
        buf[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
        pos += 4;
    }
    buf[pos..pos + 2].copy_from_slice(&level.to_le_bytes());
    buf[pos + 2..pos + 4].copy_from_slice(&revision.to_le_bytes());
    // A single checked write. Invalid or short buffers remain untouched.
    mem.write(out, &buf[..pos + 4])?;
    Ok(Reply::Value(0))
}
