//! The EDID base DTD can only describe 4095 active pixels per axis.
//! Wider panels often publish their real size in a DisplayID extension
//! alongside a smaller compatibility timing in the first block.
use super::{checksum_valid, parse};

fn plausible(w: usize, h: usize) -> Option<(usize, usize)> {
    ((480..=16384).contains(&w) && (480..=16384).contains(&h) && w <= h * 6 && h <= w * 6)
        .then_some((w, h))
}

/// Pick a physical timing for ranking available GOP modes, without allocating.
/// No timing from EDID is programmed into hardware. Only a mode actually
/// supplied by the firmware may be selected.
pub fn preferred_size(data: &[u8]) -> Option<(usize, usize)> {
    let info = parse(data)?;
    let base = info
        .preferred
        .and_then(|t| plausible(t.width.into(), t.height.into()));
    let mut wider = None;
    for block in data[128..].chunks_exact(128).take(data[126] as usize) {
        if block[0] != 0x70 || !checksum_valid(block) {
            continue;
        }
        if let Some((preferred, size)) = display_id(block) {
            if preferred {
                return Some(size);
            }
            // An ordinary 4K TV can advertise many non-native timings.
            // Only override a base DTD for an otherwise unrepresentable
            // width and only when the reported panel proportions agree.
            if size.0 > 4095 && data[21] > 0 && data[22] > 0 {
                let x = size.0 * usize::from(data[22]);
                let y = size.1 * usize::from(data[21]);
                if x.abs_diff(y) * 20 <= x.max(y) {
                    wider = Some(size);
                }
            }
            if base.is_none() && wider.is_none() {
                wider = Some(size);
            }
        }
    }
    wider.or(base)
}

fn display_id(block: &[u8]) -> Option<(bool, (usize, usize))> {
    // EDID encapsulation adds its own checksum. Check the inner DisplayID
    // header + payload + checksum before reading individual variable blocks.
    let end = 5 + usize::from(block[2]);
    if end > 126 || block[1..=end].iter().fold(0u8, |s, b| s.wrapping_add(*b)) != 0 {
        return None;
    }
    let mut payload = &block[5..end];
    let mut first = None;
    let mut native = None;
    while !payload.is_empty() {
        let &[tag, revision, len, ..] = payload else {
            return None;
        };
        let data = payload.get(3..3 + usize::from(len))?;
        payload = &payload[3 + data.len()..];
        // DisplayID 1.x type I and DisplayID 2.0 type VII share the first
        // 20 bytes. One may declare extra bytes after each type VII record.
        let record = match (block[1] >> 4, tag) {
            (1, 0x03) => 20,
            (2, 0x22) => 20 + usize::from((revision >> 4) & 7),
            _ => continue,
        };
        if data.len() % record != 0 {
            return None;
        }
        for d in data.chunks_exact(record) {
            if d[3] & 0x10 != 0 || d[0..3] == [0, 0, 0] {
                continue;
            }
            let value = |i: usize| 1 + usize::from(u16::from_le_bytes([d[i], d[i + 1]]));
            let Some(size) = plausible(value(4), value(12)) else {
                continue;
            };
            if d[3] & 0x80 != 0 {
                native.get_or_insert(size);
            }
            first.get_or_insert(size);
        }
    }
    native
        .map(|size| (true, size))
        .or_else(|| first.map(|size| (false, size)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seal(b: &mut [u8]) {
        let last = b.len() - 1;
        b[last] = b[..last].iter().fold(0u8, |s, b| s.wrapping_sub(*b));
    }
    fn fixture() -> [u8; 256] {
        let mut edid = [0u8; 256];
        edid[1..7].fill(255);
        edid[21] = 120;
        edid[22] = 34;
        edid[54..56].copy_from_slice(&14850u16.to_le_bytes());
        edid[56] = 0x80;
        edid[58] = 0x70;
        edid[59] = 0x38;
        edid[61] = 0x40;
        edid[126] = 1;
        seal(&mut edid[..128]);
        let b = &mut edid[128..];
        b[..8].copy_from_slice(&[0x70, 0x13, 23, 0, 0, 0x03, 1, 20]);
        b[8] = 1;
        b[11] = 0x80;
        b[12..14].copy_from_slice(&5119u16.to_le_bytes());
        b[20..22].copy_from_slice(&1439u16.to_le_bytes());
        seal(&mut b[1..=28]);
        seal(b);
        edid
    }
    #[test]
    fn preferred_superwide_beats_legacy_fallback() {
        let mut d = fixture();
        assert_eq!(preferred_size(&d), Some((5120, 1440)));
        assert_eq!(preferred_size(&d[..128]), Some((1920, 1080)));
        let b = &mut d[128..];
        b[1] = 0x20;
        b[5] = 0x22;
        seal(&mut b[1..=28]);
        seal(b);
        assert_eq!(preferred_size(&d), Some((5120, 1440)));
    }
    #[test]
    fn forged_lengths_checksums_interlace_and_unannounced_data_are_ignored() {
        for (i, value) in [(2, 255), (7, 21), (11, 0x90), (5, 0x08), (7, 0)] {
            let mut d = fixture();
            let b = &mut d[128..];
            b[i] = value;
            seal(&mut b[1..=28]);
            seal(b);
            assert_eq!(preferred_size(&d), Some((1920, 1080)));
        }
        let mut d = fixture();
        d[138] ^= 1;
        assert_eq!(preferred_size(&d), Some((1920, 1080)));
        seal(&mut d[128..]);
        assert_eq!(preferred_size(&d), Some((1920, 1080)));
        let mut d = fixture();
        d[126] = 0;
        seal(&mut d[..128]);
        assert_eq!(preferred_size(&d), Some((1920, 1080)));
        d[54] ^= 1;
        assert_eq!(preferred_size(&d), None);
        for n in 0..=256 {
            let _ = preferred_size(&d[..n]);
        }
    }
}
