//! ID3v2.2 to 2.4. External picture links and transformed frames are
//! deliberately ignored. Unknown records are skipped by their declared size.
use super::{Collector, TEXT_BYTES, utf16};
use alloc::{borrow::Cow, string::String};

fn integer(bytes: &[u8], sync: bool) -> Option<usize> {
    let mut n = 0usize;
    for &v in bytes {
        if sync && v >= 128 {
            return None;
        }
        n = (n << if sync { 7 } else { 8 }) + v as usize;
    }
    Some(n)
}

fn string(value: &[u8]) -> Option<String> {
    let (&encoding, raw) = value.split_first()?;
    if raw.len() > TEXT_BYTES {
        return None;
    }
    match encoding {
        0 => Some(raw.iter().copied().map(char::from).collect()),
        1 => {
            let (bom, text) = raw.split_at_checked(2)?;
            match bom {
                [0xff, 0xfe] => utf16(text, true),
                [0xfe, 0xff] => utf16(text, false),
                _ => None,
            }
        }
        2 => utf16(raw, false),
        3 => Some(String::from(core::str::from_utf8(raw).ok()?)),
        _ => None,
    }
}

fn image<'a>(raw: &'a [u8], v2: bool, dst: &mut Collector<'a>) -> Option<()> {
    let (&encoding, rest) = raw.split_first()?;
    let picture = if v2 {
        rest.get(3..)?
    } else {
        let end = rest.iter().take(128).position(|&b| b == 0)?;
        if rest[..end] == *b"-->" {
            return None;
        }
        rest.get(end + 1..)?
    };
    let (&kind, picture) = picture.split_first()?;
    if !matches!(kind, 0 | 3) {
        return None;
    }
    let offset = match encoding {
        0 | 3 => picture.iter().take(TEXT_BYTES).position(|&b| b == 0)? + 1,
        1 | 2 => {
            picture
                .chunks_exact(2)
                .take(TEXT_BYTES / 2)
                .position(|s| s == [0, 0])?
                * 2
                + 2
        }
        _ => return None,
    };
    dst.art(Cow::Borrowed(picture.get(offset..)?), kind == 3);
    Some(())
}

fn v1(data: &[u8], dst: &mut Collector<'_>) -> Option<()> {
    let footer = data
        .get(data.len().checked_sub(128)?..)?
        .strip_prefix(b"TAG")?;
    for (entry, key) in footer
        .chunks_exact(30)
        .zip([&b"TITLE"[..], b"ARTIST", b"ALBUM"])
    {
        let decoded: String = entry.iter().copied().map(char::from).collect();
        dst.text(key, &decoded);
    }
    Some(())
}

pub(super) fn read<'a>(input: &'a [u8], dst: &mut Collector<'a>) -> Option<()> {
    if !input.starts_with(b"ID3") {
        return v1(input, dst);
    }
    let version = *input.get(3)?;
    let flags = *input.get(5)?;
    if !(2..=4).contains(&version) || flags & 0x80 != 0 || version == 2 && flags & 0x40 != 0 {
        return None;
    }
    let length = integer(input.get(6..10)?, true)?;
    if length > 256 * 1024 {
        return None;
    }
    let mut body = input.get(10..10 + length)?;
    if flags & 0x40 != 0 {
        let size = integer(body.get(..4)?, version == 4)?;
        let length = if version == 3 { size + 4 } else { size };
        if length < 6 {
            return None;
        }
        body = body.get(length..)?;
    }
    let short = version == 2;
    for _ in 0..256 {
        if body.first().is_none_or(|&b| b == 0) {
            break;
        }
        let (header, rest) = body.split_at_checked(if short { 6 } else { 10 })?;
        let (id, len) = if short {
            (&header[..3], &header[3..])
        } else {
            (&header[..4], &header[4..8])
        };
        let n = integer(len, version == 4)?;
        let (raw, next) = rest.split_at_checked(n)?;
        body = next;
        if !short && header[9] != 0 {
            continue;
        }
        let field = match id {
            b"TT2" | b"TIT2" => &b"TITLE"[..],
            b"TP1" | b"TPE1" => b"ARTIST",
            b"TAL" | b"TALB" => b"ALBUM",
            b"PIC" | b"APIC" => {
                let _ = image(raw, short, dst);
                continue;
            }
            _ => continue,
        };
        if let Some(text) = string(raw) {
            dst.text(field, &text);
        }
    }
    let _ = v1(input, dst);
    Some(())
}
