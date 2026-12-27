//! Input from external toolchains, only on the machine building Orbita packages.
use super::{encode, package, valid_name};
use alloc::vec::Vec;
use orbita_abi::{APP_BASE, APP_IMAGE_LIMIT, STD_IMAGE_LIMIT, image};

fn u16le(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize
}

fn u32le(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64le(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

/// Convert a freestanding, statically linked x86-64 executable for the Orbita
/// ring-3 loader. This checks the container and memory layout, not the
/// behavior or trustworthiness of machine code. Use trusted programs only.
///
/// The input must use identity-linked, non-overlapping segments below the
/// classic SDK heap. Dynamic linking and executable writable pages are not
/// supported. No autorun, root flag, set-ID or capabilities can be requested.
pub fn freestanding(name: &str, elf: &[u8]) -> Result<Vec<u8>, &'static str> {
    if !valid_name(name) {
        return Err("invalid application name");
    }
    if elf.len() > 2 << 20 {
        return Err("classic link output too large");
    }
    let payload = convert(elf, false)?;
    Ok(package(name, &payload))
}

/// Convert the output of the Orbita x86-64 linker scripts to an image.
/// Used by the desktop packer, including for extended Rust std heaps.
/// No executable container or metadata from the toolchain is retained.
pub fn linked_image(elf: &[u8]) -> Result<Vec<u8>, &'static str> {
    convert(elf, true)
}

fn convert(elf: &[u8], extended: bool) -> Result<Vec<u8>, &'static str> {
    if elf.len() < 64
        || &elf[..7] != b"\x7fELF\x02\x01\x01"
        || u16le(elf, 16) != 2
        || u16le(elf, 18) != 62
        || u32le(elf, 20) != 1
        || u16le(elf, 52) != 64
        || u16le(elf, 54) != 56
    {
        return Err("expected a static x86-64 ELF program");
    }
    let entry = u64le(elf, 24);
    let count = u16le(elf, 56);
    let start = usize::try_from(u64le(elf, 32)).map_err(|_| "bad header offset")?;
    if start < 64 || !(1..=image::MAX_REGIONS).contains(&count) {
        return Err("bad program header count or offset");
    }
    let headers = elf
        .get(start..)
        .and_then(|data| data.get(..56 * count))
        .ok_or("short program header table")?;

    let mut mapped = Vec::new();
    for segment in headers.chunks_exact(56) {
        match u32le(segment, 0) {
            1 => {}
            // NULL, NOTE, GNU_STACK and the linker's read-only RELRO hint
            // have no file data to map in addition to the LOAD regions.
            0 | 4 | 0x6474_e551 | 0x6474_e552 if u32le(segment, 4) & 1 == 0 => continue,
            _ => return Err("unsupported program header"),
        }
        let flags = u32le(segment, 4);
        let offset = u64le(segment, 8);
        let begin = u64le(segment, 16);
        let len = u64le(segment, 32);
        let size = u64le(segment, 40);
        let align = u64le(segment, 48);
        let heap = extended && orbita_abi::is_std_heap(begin, len, size, flags);
        let limit = if extended {
            STD_IMAGE_LIMIT
        } else {
            APP_IMAGE_LIMIT
        };
        if !matches!(flags, 4..=6)
            || begin != u64le(segment, 24)
            || len > size
            || offset
                .checked_add(len)
                .is_none_or(|end| end > elf.len() as u64)
            || (!heap && !orbita_abi::buffer_fits(APP_BASE..limit, begin, size))
            || (len != 0 && offset < (start + headers.len()) as u64)
            || (align > 1 && (!align.is_power_of_two() || offset % align != begin % align))
        {
            return Err("invalid static segment or image too large");
        }
        if size != 0 {
            let bytes = &elf[offset as usize..(offset + len) as usize];
            mapped.push((begin, bytes, size as u32, flags));
        }
    }
    mapped.sort_unstable_by_key(|r| r.0);
    encode(entry, &mapped)
}
