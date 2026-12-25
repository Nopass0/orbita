//! Construct a non-privileged ORBEXEC from a classic Orbita ELF64 image.
//! The kernel independently validates the image when the application starts.

use alloc::{format, vec::Vec};
use orbita_abi::{APP_BASE, APP_IMAGE_LIMIT};

fn u16le(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()) as usize
}

fn u32le(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64le(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

/// Whether a file stem can be used as the name in a classic manifest.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

/// Wrap a freestanding, statically linked x86-64 executable for the Orbita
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
    if elf.len() < 64
        || elf.len() > 2 << 20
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
    if start < 64 || !(1..=32).contains(&count) {
        return Err("bad program header count or offset");
    }
    let headers = elf
        .get(start..)
        .and_then(|data| data.get(..56 * count))
        .ok_or("short program header table")?;
    let mut executable = false;
    let mut mapped = Vec::new();
    for segment in headers.chunks_exact(56) {
        match u32le(segment, 0) {
            1 => {}
            0 | 4 | 0x6474_e551 if u32le(segment, 4) & 1 == 0 => continue,
            _ => return Err("unsupported program header"),
        }
        let flags = u32le(segment, 4);
        let offset = u64le(segment, 8);
        let begin = u64le(segment, 16);
        let len = u64le(segment, 32);
        let size = u64le(segment, 40);
        let align = u64le(segment, 48);
        if !matches!(flags, 4..=6)
            || begin != u64le(segment, 24)
            || len > size
            || offset
                .checked_add(len)
                .is_none_or(|end| end > elf.len() as u64)
            || !orbita_abi::buffer_fits(APP_BASE..APP_IMAGE_LIMIT, begin, size)
            || (align > 1 && (!align.is_power_of_two() || offset % align != begin % align))
        {
            return Err("invalid static segment or classic image too large");
        }
        if size != 0 {
            let end = begin + size;
            if mapped.iter().any(|&(lo, hi)| lo < end && begin < hi) {
                return Err("overlapping load segments");
            }
            mapped.push((begin, end));
        }
        executable |= flags == 5 && (begin..begin + len).contains(&entry);
    }
    if !executable {
        return Err("entry point is outside executable bytes");
    }
    let manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x{APP_BASE:x}\nversion=0.1.0\nauto=0\nrequires=ring3\n"
    );
    let mut result = Vec::with_capacity(24 + manifest.len() + elf.len());
    result.extend_from_slice(b"ORBEXEC\0\x01\0\0\0\x01\0\0\0");
    result.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    result.extend_from_slice(&(elf.len() as u32).to_le_bytes());
    result.extend_from_slice(manifest.as_bytes());
    result.extend_from_slice(elf);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Vec<u8> {
        let mut elf = alloc::vec![0u8; 121];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (i, value) in [(16, 2u16), (18, 62), (52, 64), (54, 56), (56, 1)] {
            elf[i..i + 2].copy_from_slice(&value.to_le_bytes());
        }
        for (i, value) in [(20, 1u32), (64, 1), (68, 5)] {
            elf[i..i + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (i, value) in [
            (24, APP_BASE + 120),
            (32, 64),
            (80, APP_BASE),
            (88, APP_BASE),
            (96, 121),
            (104, 121),
            (112, 4096),
        ] {
            elf[i..i + 8].copy_from_slice(&value.to_le_bytes());
        }
        elf[120] = 0xc3;
        elf
    }

    #[test]
    fn produces_an_unprivileged_non_autorun_bundle() {
        let elf = tiny();
        let data = freestanding("sample-1", &elf).unwrap();
        assert_eq!(&data[..16], b"ORBEXEC\0\x01\0\0\0\x01\0\0\0");
        let i = 24 + u32le(&data, 16) as usize;
        assert_eq!(u32le(&data, 20) as usize, elf.len());
        assert_eq!(&data[i..], elf);
        assert_eq!(&data[24..i], b"name=sample-1\nentry=orb_main\nbase=0x10000000\nversion=0.1.0\nauto=0\nrequires=ring3\n");
        for bad in [
            "",
            "../test",
            "a\ncaps=ff",
            "-bad",
            "0",
            "App",
            "123456789012345678901234567890123",
        ] {
            assert!(freestanding(bad, &elf).is_err());
        }
    }

    #[test]
    fn rejects_truncation_dynamic_images_and_bad_permissions() {
        let elf = tiny();
        for n in 0..elf.len() {
            assert!(freestanding("demo", &elf[..n]).is_err());
        }
        for (at, byte) in [
            (4, 1),
            (16, 3),
            (18, 3),
            (64, 2),
            (64, 3),
            (68, 7),
            (68, 6),
            (88, 1),
            (24, 121),
            (112, 3),
            (56, 33),
        ] {
            let mut bad = tiny();
            bad[at] = byte;
            assert!(freestanding("demo", &bad).is_err(), "{at} -> {byte}");
        }
        for offset in [32, 72, 80, 96, 104] {
            let mut bad = tiny();
            bad[offset..offset + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert!(freestanding("demo", &bad).is_err());
        }
    }

    #[test]
    fn code_and_data_must_be_disjoint_and_below_the_heap() {
        let mut elf = tiny();
        elf[56] = 2;
        elf.extend_from_within(64..120);
        elf.remove(120);
        elf[124] = 6;
        assert!(freestanding("demo", &elf).is_err());
        for start in [APP_BASE + 4096, APP_IMAGE_LIMIT] {
            elf[136..144].copy_from_slice(&start.to_le_bytes());
            elf[144..152].copy_from_slice(&start.to_le_bytes());
            assert_eq!(freestanding("demo", &elf).is_ok(), start < APP_IMAGE_LIMIT);
        }
    }
}
