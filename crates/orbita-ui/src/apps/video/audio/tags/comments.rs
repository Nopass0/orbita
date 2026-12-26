//! Vorbis comments in FLAC and Opus, with raw or base64 FLAC pictures.
use super::{COVER_BYTES, Collector};
use alloc::{borrow::Cow, vec::Vec};

fn count(bytes: &mut &[u8], le: bool) -> Option<usize> {
    let (n, rest) = bytes.split_at_checked(4)?;
    *bytes = rest;
    let n = n.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(n)
    } else {
        u32::from_be_bytes(n)
    } as usize)
}

fn sized<'a>(bytes: &mut &'a [u8], le: bool) -> Option<&'a [u8]> {
    let len = count(bytes, le)?;
    let (body, rest) = bytes.split_at_checked(len)?;
    *bytes = rest;
    Some(body)
}

fn picture(mut bytes: &[u8]) -> Option<(&[u8], bool)> {
    let kind = count(&mut bytes, false)?;
    if !matches!(kind, 0 | 3) {
        return None;
    }
    let mime = sized(&mut bytes, false)?;
    if mime == b"-->" || mime.len() > 128 {
        return None;
    }
    let _description = sized(&mut bytes, false)?;
    // The actual image header is checked independently before allocation.
    bytes = bytes.get(16..)?;
    let data = sized(&mut bytes, false)?;
    (bytes.is_empty() && data.len() <= COVER_BYTES).then_some((data, kind == 3))
}

fn base64(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > (COVER_BYTES + 4096).div_ceil(3) * 4 || !data.len().is_multiple_of(4) {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(data.len() / 4 * 3).ok()?;
    let mut acc = 0u16;
    let mut bits = 0u8;
    let mut padding = 0;
    for &ch in data {
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' if padding < 2 => {
                padding += 1;
                continue;
            }
            _ => return None,
        };
        if padding != 0 {
            return None;
        }
        acc = (acc << 6) | u16::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1u16 << bits) - 1;
        }
    }
    (bits == 2 * padding && acc == 0).then_some(bytes)
}

pub(super) fn fields(mut body: &[u8], dst: &mut Collector<'_>) -> Option<()> {
    let _vendor = sized(&mut body, true)?;
    let n = count(&mut body, true)?;
    if n > 1024 {
        return None;
    }
    let mut pictures = 0;
    for _ in 0..n {
        let field = sized(&mut body, true)?;
        let Some(at) = field.iter().take(64).position(|&b| b == b'=') else {
            continue;
        };
        let key = &field[..at];
        let value = &field[at + 1..];
        if key.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE") && !dst.front && pictures < 3 {
            pictures += 1;
            if let Some(decoded) = base64(value)
                && let Some((raw, front)) = picture(&decoded)
            {
                dst.art(Cow::Owned(raw.to_vec()), front);
            }
        } else {
            dst.field(key, value);
        }
    }
    Some(())
}

pub(super) fn flac<'a>(input: &'a [u8], dst: &mut Collector<'a>) -> Option<()> {
    let mut data = input.strip_prefix(b"fLaC")?;
    for _ in 0..128 {
        let header = count(&mut data, false)?;
        let (block, rest) = data.split_at_checked(header & 0x00ff_ffff)?;
        data = rest;
        match (header >> 24) & 127 {
            4 => {
                let _ = fields(block, dst);
            }
            6 if !dst.front => {
                if let Some((cover, front)) = picture(block) {
                    dst.art(Cow::Borrowed(cover), front);
                }
            }
            _ => {}
        }
        if header >> 31 == 1 {
            return Some(());
        }
    }
    None
}

#[test]
fn padded_base64_accepts_only_canonical_data() {
    for (s, value) in [("QQ==", "A"), ("QUI=", "AB"), ("QUJD", "ABC")] {
        assert_eq!(base64(s.as_bytes()).unwrap(), value.as_bytes());
    }
    for s in ["QQ", "A===", "QR==", "QUJ=", "QQ=A", "AB--", "AA ="] {
        assert!(base64(s.as_bytes()).is_none());
    }
}
