//! Validate each WebP bitstream's dimensions against its enclosing image
//! or ANMF before a decoder allocates frame storage. RIFF sizes are padded
//! to even boundaries. Only the two fixed levels of the file are visited.

fn u24(data: &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes([*data.first()?, *data.get(1)?, *data.get(2)?, 0]) as usize)
}
fn u32le(data: &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(*data.first_chunk()?) as usize)
}
fn chunk<'a>(source: &mut &'a [u8]) -> Option<(&'a [u8; 4], &'a [u8])> {
    let header = source.first_chunk::<4>()?;
    let size = u32le(source.get(4..)?)?;
    let end = 8usize.checked_add(size)?;
    let payload = source.get(8..end)?;
    *source = source.get(end.checked_add(size & 1)?..)?;
    Some((header, payload))
}

fn dimensions(kind: &[u8; 4], data: &[u8]) -> Option<(usize, usize)> {
    match kind {
        b"VP8 " if data.get(3..6) == Some(&[0x9d, 1, 0x2a]) && data[0] & 1 == 0 => {
            let size = u32le(data.get(6..)?)?;
            Some((size & 0x3fff, (size >> 16) & 0x3fff))
        }
        b"VP8L" if data.first() == Some(&0x2f) => {
            let size = u32le(data.get(1..)?)?;
            Some((1 + (size & 0x3fff), 1 + ((size >> 14) & 0x3fff)))
        }
        _ => None,
    }
}

fn layout(bytes: &[u8], width: usize, height: usize) -> Option<()> {
    let size = u32le(bytes.get(4..)?)?.checked_add(8)?;
    let mut payload = bytes.get(12..size)?;
    let mut count = 0;
    let mut chunks = 0;
    while !payload.is_empty() {
        chunks += 1;
        if chunks > 1024 {
            return None;
        }
        let (tag, data) = chunk(&mut payload)?;
        match tag {
            b"VP8 " | b"VP8L" => {
                if dimensions(tag, data)? != (width, height) {
                    return None;
                }
                count += 1;
            }
            b"ANMF" => {
                let mut encoded = data.get(16..)?;
                let x = u24(data)? * 2;
                let y = u24(&data[3..])? * 2;
                let w = u24(&data[6..])? + 1;
                let h = u24(&data[9..])? + 1;
                if x + w > width || y + h > height {
                    return None;
                }
                let (mut kind, mut body) = chunk(&mut encoded)?;
                if kind == b"ALPH" {
                    (kind, body) = chunk(&mut encoded)?;
                    if kind != b"VP8 " {
                        return None;
                    }
                }
                if dimensions(kind, body)? != (w, h) {
                    return None;
                }
                count += 1;
            }
            _ => {}
        }
    }
    (count > 0).then_some(())
}

pub(crate) fn webp_layout(bytes: &[u8], width: usize, height: usize) -> bool {
    layout(bytes, width, height).is_some()
}
