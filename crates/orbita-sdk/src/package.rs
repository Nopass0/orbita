//! Build native Orbita packages. Code generators can emit machine code
//! directly. External linkers are handled only at package creation time.

use alloc::{format, vec::Vec};
pub use orbita_abi::image::Image;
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

/// Whether a file stem can be used as the name in a classic manifest.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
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

/// Build a non-privileged, ring-3 ORBEXEC directly from position-independent
/// machine code. The first byte is the entry point. No linker is required.
pub fn machine_code(name: &str, code: &[u8]) -> Result<Vec<u8>, &'static str> {
    if !valid_name(name) {
        return Err("invalid application name");
    }
    if code.is_empty() || code.len() as u64 > APP_IMAGE_LIMIT - APP_BASE {
        return Err("invalid classic code length");
    }
    let payload = encode(APP_BASE, &[(APP_BASE, code, code.len() as u32, 5)])?;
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

fn encode(entry: u64, regions: &[(u64, &[u8], u32, u32)]) -> Result<Vec<u8>, &'static str> {
    let relative = |address: u64| {
        address
            .checked_sub(APP_BASE)
            .and_then(|offset| u32::try_from(offset).ok())
            .ok_or("invalid address")
    };
    // Prevent even overlapping linker inputs from amplifying allocation.
    let mut end = APP_BASE;
    let mut total = image::HEADER_SIZE + image::REGION_SIZE * regions.len();
    for &(address, bytes, size, _) in regions {
        if address < end {
            return Err("overlapping load segments");
        }
        total += bytes.len();
        end = address + u64::from(size);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .map_err(|_| "image allocation failed")?;
    out.extend(image::MAGIC);
    out.extend(relative(entry)?.to_le_bytes());
    out.extend((regions.len() as u32).to_le_bytes());
    for &(address, bytes, size, flags) in regions {
        out.extend(relative(address)?.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend(flags.to_le_bytes());
    }
    for &(_, bytes, ..) in regions {
        out.extend_from_slice(bytes);
    }
    Image::parse(&out).map_err(|_| "invalid Orbita image or entry point")?;
    Ok(out)
}

fn package(name: &str, payload: &[u8]) -> Vec<u8> {
    let manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x{APP_BASE:x}\nversion=0.1.0\nauto=0\nrequires=ring3\n"
    );
    let mut result = Vec::with_capacity(24 + manifest.len() + payload.len());
    result.extend_from_slice(b"ORBEXEC\0\x01\0\0\0\x01\0\0\0");
    result.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    result.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    result.extend_from_slice(manifest.as_bytes());
    result.extend_from_slice(payload);
    result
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
            (72, 120),
            (80, APP_BASE + 120),
            (88, APP_BASE + 120),
            (96, 1),
            (104, 1),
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
        assert_eq!(u32le(&data, 20) as usize, data.len() - i);
        let image = Image::parse(&data[i..]).unwrap();
        assert_eq!(image.entry(), APP_BASE + 120);
        assert_eq!(image.regions().next().unwrap().data, &[0xc3]);
        assert!(!data.windows(4).any(|s| s == b"\x7fELF"));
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
        elf.truncate(120);
        elf.extend_from_within(64..120);
        elf.extend([0xc3, 0]);
        for (off, value) in [
            (24, APP_BASE),
            (72, 176),
            (80, APP_BASE),
            (88, APP_BASE),
            (112, 1),
            (128, 177),
            (136, APP_BASE),
            (144, APP_BASE),
            (168, 1),
        ] {
            elf[off..off + 8].copy_from_slice(&value.to_le_bytes());
        }
        elf[124] = 6;
        assert!(freestanding("demo", &elf).is_err());
        for start in [APP_BASE + 4096, APP_IMAGE_LIMIT] {
            elf[136..144].copy_from_slice(&start.to_le_bytes());
            elf[144..152].copy_from_slice(&start.to_le_bytes());
            assert_eq!(freestanding("demo", &elf).is_ok(), start < APP_IMAGE_LIMIT);
        }
    }

    #[test]
    fn direct_code_has_no_toolchain_header_and_uses_the_entire_window() {
        let code = alloc::vec![0xc3; (APP_IMAGE_LIMIT - APP_BASE) as usize];
        let bundle = machine_code("native", &code).unwrap();
        let image = Image::parse(&bundle[24 + u32le(&bundle, 16) as usize..]).unwrap();
        assert_eq!(image.entry(), APP_BASE);
        let region = image.regions().next().unwrap();
        assert_eq!(region.data, code);
        assert_eq!(region.flags, 5);
        assert!(machine_code("native", &[]).is_err());
        assert!(machine_code("../native", &[0xc3]).is_err());
        assert!(machine_code("native", &alloc::vec![0;code.len()+1]).is_err());
    }

    #[test]
    fn debug_information_is_dropped_and_header_overlap_is_rejected() {
        let mut elf = tiny();
        let expected = linked_image(&elf).unwrap();
        elf.extend(b"debug information");
        assert_eq!(linked_image(&elf).unwrap(), expected);
        elf[72..80].copy_from_slice(&0u64.to_le_bytes());
        elf[112..120].copy_from_slice(&1u64.to_le_bytes());
        assert!(linked_image(&elf).is_err());
    }

    #[test]
    fn read_only_relro_hint_does_not_duplicate_a_region() {
        let mut elf = tiny();
        elf[56] = 2;
        elf.truncate(120);
        elf.resize(176, 0);
        elf.push(0xc3);
        for at in [24, 80, 88] {
            elf[at..at + 8].copy_from_slice(&(APP_BASE + 176).to_le_bytes());
        }
        elf[72..80].copy_from_slice(&176u64.to_le_bytes());
        elf[120..124].copy_from_slice(&0x6474_e552u32.to_le_bytes());
        elf[124] = 4;
        let payload = linked_image(&elf).unwrap();
        assert_eq!(Image::parse(&payload).unwrap().regions().len(), 1);
        elf[124] = 5;
        assert!(linked_image(&elf).is_err());
    }
}
