//! Android boot image v0..v4 with an uncompressed, board-marked ARM64 kernel.
//! The board marker is a compatibility check. Trust comes from the profile signature.
use super::{Error, Profile, Result};

const INVALID: Error =
    Error("Неподдерживаемая структура Android boot.img или неполное содержимое.");
const BAD_TARGET: Error = Error(
    "Нужен несжатый образ Orbita ARM64 для этой платы. EFI, QEMU virt и обычные ядра Android не подходят.",
);

fn word(b: &[u8], offset: usize) -> Result<usize> {
    let bytes = b.get(offset..offset + 4).ok_or(INVALID)?;
    Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| INVALID)?) as usize)
}

fn next(offset: usize, len: usize, page: usize) -> Result<usize> {
    offset
        .checked_add(len)
        .and_then(|end| end.checked_next_multiple_of(page))
        .ok_or(INVALID)
}

fn has(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|part| part == needle)
}

pub(super) fn check(bytes: &[u8], profile: &Profile) -> Result<()> {
    if bytes.get(..8) != Some(b"ANDROID!") {
        return Err(BAD_TARGET);
    }
    let version = word(bytes, 40)?;
    if version > 4 || profile.header_version as usize != version {
        return Err(INVALID);
    }
    let (page, ramdisk, tail) = if version <= 2 {
        let page = word(bytes, 36)?;
        if !(2048..=65536).contains(&page)
            || !page.is_power_of_two()
            || word(bytes, 24)? != 0
            || version > 0
                && (word(bytes, 1632)? != 0
                    || word(bytes, 1644)? != if version == 1 { 1648 } else { 1660 })
        {
            return Err(INVALID);
        }
        (
            page,
            word(bytes, 16)?,
            if version == 2 { word(bytes, 1648)? } else { 0 },
        )
    } else {
        if word(bytes, 20)? != if version == 3 { 1580 } else { 1584 }
            || bytes.get(24..40) != Some(&[0; 16])
        {
            return Err(INVALID);
        }
        (
            4096,
            word(bytes, 12)?,
            if version == 4 { word(bytes, 1580)? } else { 0 },
        )
    };
    let kernel = word(bytes, 8)?;
    let ramdisk_offset = next(page, kernel, page)?;
    let tail_offset = next(ramdisk_offset, ramdisk, page)?;
    let end = tail_offset.checked_add(tail).ok_or(INVALID)?;
    if kernel < 64
        || end > bytes.len()
        || bytes.len() > next(tail_offset, tail, page)?
        || bytes[end..].iter().any(|b| *b != 0)
    {
        return Err(INVALID);
    }
    if version == 2
        && tail > 0
        && (tail < 40 || bytes[tail_offset..tail_offset + 4] != [0xd0, 0x0d, 0xfe, 0xed])
    {
        return Err(INVALID);
    }
    let code = &bytes[page..page + kernel];
    let size = u64::from_le_bytes(code[16..24].try_into().map_err(|_| INVALID)?);
    if &code[56..60] != b"ARM\x64"
        || code[24] & 1 != 0
        || size < kernel as u64
        || size > 1024 * 1024 * 1024
        || has(code, b"linux,dummy-virt")
        || !has(code, &profile.marker())
    {
        return Err(BAD_TARGET);
    }
    Ok(())
}
