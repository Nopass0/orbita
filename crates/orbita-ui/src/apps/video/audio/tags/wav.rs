//! RIFF INFO labels and optional ID3 chunk within a validated WAVE file.
use super::{Collector, id3};

fn chunk<'a>(data: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let (header, rest) = data.split_at_checked(8)?;
    let n = u32::from_le_bytes(header[4..].try_into().ok()?) as usize;
    let body = rest.get(..n)?;
    *data = rest.get(n + (n & 1)..)?;
    Some((&header[..4], body))
}

pub(super) fn read<'a>(input: &'a [u8], dst: &mut Collector<'a>) -> Option<()> {
    let mut data = input.get(12..)?;
    for _ in 0..256 {
        if data.is_empty() {
            break;
        }
        let (kind, body) = chunk(&mut data)?;
        if matches!(kind, b"ID3 " | b"id3 ") {
            let _ = id3::read(body, dst);
        } else if kind == b"LIST"
            && let Some(mut info) = body.strip_prefix(b"INFO")
        {
            for _ in 0..128 {
                if info.is_empty() {
                    break;
                }
                let (key, value) = chunk(&mut info)?;
                let name = match key {
                    b"INAM" => &b"TITLE"[..],
                    b"IART" => b"ARTIST",
                    b"IPRD" => b"ALBUM",
                    _ => continue,
                };
                dst.field(name, value);
            }
        }
    }
    Some(())
}
