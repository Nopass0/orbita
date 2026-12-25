//! iTunes-style QuickTime metadata. Only inspect the movie's own
//! metadata atom. External cover links and unknown data types are ignored.
use super::next;
use crate::apps::video::audio::tags::{Collector, utf16};
use alloc::borrow::Cow;

fn find<'a>(mut source: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    for _ in 0..128 {
        let atom = next(&mut source).ok()?;
        if atom.kind == *name {
            return Some(atom.body);
        }
    }
    None
}

pub(in crate::apps::video) fn read<'a>(input: &'a [u8], dst: &mut Collector<'a>) {
    let Some(moov) = find(input, b"moov") else {
        return;
    };
    let meta = find(moov, b"udta")
        .and_then(|s| find(s, b"meta"))
        .or_else(|| find(moov, b"meta"));
    let Some(mut list) = meta.and_then(|s| s.get(4..)).and_then(|s| find(s, b"ilst")) else {
        return;
    };
    if list.len() > 1024 * 1024 {
        return;
    }
    let mut album_artist = None;
    for _ in 0..256 {
        let Ok(item) = next(&mut list) else { break };
        let Some(data) = find(item.body, b"data") else {
            continue;
        };
        let Some((head, body)) = data.split_at_checked(8) else {
            continue;
        };
        let kind = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let name = match &item.kind {
            b"\xa9nam" => &b"TITLE"[..],
            b"\xa9ART" => b"ARTIST",
            b"\xa9alb" => b"ALBUM",
            b"aART" if kind == 1 => {
                album_artist = Some(body);
                continue;
            }
            b"covr" if matches!(kind, 13 | 14) => {
                dst.art(Cow::Borrowed(body), true);
                continue;
            }
            _ => continue,
        };
        match kind {
            1 => dst.field(name, body),
            2 if let Some(text) = utf16(body, false) => dst.text(name, &text),
            _ => {}
        }
    }
    if let Some(text) = album_artist {
        dst.field(b"ARTIST", text);
    }
}
