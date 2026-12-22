//! Read non-fragmented ISO BMFF sample tables. The compressed tracks stay on
//! disk; only the movie header and compact per-sample metadata are indexed.
use super::{Codec, Error, Index, MAX_FRAMES, Rate, Reader, Result, Sample, audio::Audio, avc::Video};
use std::io::Read;

const HEADER_LIMIT: usize = 8 * 1024 * 1024;
const AUDIO_LIMIT: usize = 262_144;

fn bytes(b: &[u8], p: usize, n: usize) -> Result<&[u8]> {
    b.get(p..p.checked_add(n).ok_or(Error::Invalid)?).ok_or(Error::Invalid)
}
fn u32be(b: &[u8], p: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(bytes(b, p, 4)?.try_into().unwrap()))
}
fn u64be(b: &[u8], p: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(bytes(b, p, 8)?.try_into().unwrap()))
}

fn size(header: &[u8], left: usize) -> Result<(usize, usize)> {
    let (total, skip) = match u32be(header, 0)? {
        0 => (left, 8),
        1 => (usize::try_from(u64be(header, 8)?).map_err(|_| Error::Limit)?, 16),
        n => (n as usize, 8),
    };
    if total > left || total < skip { return Err(Error::Invalid); }
    Ok((total, skip))
}

fn next<'a>(input: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8])> {
    let (total, skip) = size(input, input.len())?;
    let (atom, rest) = input.split_at(total);
    *input = rest;
    Ok((&atom[4..8], &atom[skip..]))
}

fn find<'a>(mut input: &'a [u8], name: &[u8]) -> Result<Option<&'a [u8]>> {
    while !input.is_empty() {
        let (tag, atom) = next(&mut input)?;
        if tag == name { return Ok(Some(atom)); }
    }
    Ok(None)
}

fn get<'a>(input: &'a [u8], name: &[u8]) -> Result<&'a [u8]> {
    find(input, name)?.ok_or(Error::Invalid)
}

fn header(reader: &mut Reader, len: u32) -> Result<Vec<u8>> {
    let mut off = 0usize;
    while off + 8 <= len as usize {
        let mut head = [0u8; 16];
        reader.read_exact(&mut head[..8])?;
        if u32be(&head, 0)? == 1 { reader.read_exact(&mut head[8..])?; }
        let (total, skip) = size(&head, len as usize - off)?;
        if &head[4..8] == b"moov" {
            if total - skip > HEADER_LIMIT { return Err(Error::Limit); }
            let mut data = Vec::new();
            data.try_reserve_exact(total - skip).map_err(|_| Error::Limit)?;
            data.resize(total - skip, 0);
            reader.read_exact(&mut data)?;
            return Ok(data);
        }
        // Small atoms, including ftyp/free in a fast-start MP4, usually
        // fit in the already buffered block. Skip a large mdat in one seek.
        reader.seek_relative((total - skip) as i64)?;
        off += total;
    }
    Err(Error::Codec)
}

fn table(b: &[u8], stride: usize) -> Result<&[u8]> {
    let n = u32be(b, 4)? as usize;
    bytes(b, 8, n.checked_mul(stride).ok_or(Error::Limit)?)
}

fn samples(stbl: &[u8], len: u32, limit: usize, max_size: u32) -> Result<Vec<Sample>> {
    let sz = get(stbl, b"stsz")?;
    let fixed = u32be(sz, 4)?;
    let count = u32be(sz, 8)? as usize;
    if count == 0 || count > limit { return Err(Error::Limit); }
    let (chunks, width) = match find(stbl, b"stco")? {
        Some(c) => (table(c, 4)?, 4),
        None => (table(get(stbl, b"co64")?, 8)?, 8),
    };
    let runs = table(get(stbl, b"stsc")?, 12)?;
    let mut run = 0;
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| Error::Limit)?;
    if u32be(runs, 0)? != 1 { return Err(Error::Invalid); }
    for (i, chunk) in chunks.chunks_exact(width).enumerate() {
        if run + 12 < runs.len() && u32be(runs, run + 12)? as usize == i + 1 { run += 12; }
        let n = u32be(runs, run + 4)? as usize;
        if n == 0 || n > count - out.len() || u32be(runs, run + 8)? != 1 {
            return Err(Error::Invalid);
        }
        let mut start = if width == 4 { u32be(chunk, 0)? }
            else { u32::try_from(u64be(chunk, 0)?).map_err(|_| Error::Limit)? };
        for _ in 0..n {
            let size = if fixed != 0 { fixed } else { u32be(sz, 12 + out.len() * 4)? };
            if size > max_size { return Err(Error::Limit); }
            if size == 0 || start > len || size > len - start { return Err(Error::Invalid); }
            out.push(Sample { start, len: size });
            start += size;
        }
    }
    if out.len() != count || run + 12 != runs.len() { return Err(Error::Invalid); }
    Ok(out)
}

fn times(stbl: &[u8], scale: u32, n: usize) -> Result<(Vec<(u32, usize)>, u32, Rate)> {
    let mut pts = Vec::new();
    pts.try_reserve_exact(n).map_err(|_| Error::Limit)?;
    let mut total = 0i64;
    for row in table(get(stbl, b"stts")?, 8)?.chunks_exact(8) {
        let delta = i64::from(u32be(row, 4)?);
        let count = u32be(row, 0)? as usize;
        if delta == 0 || count > n - pts.len() { return Err(Error::Invalid); }
        for _ in 0..count {
            pts.push((total, pts.len()));
            total += delta;
        }
    }
    if pts.len() != n || scale == 0 { return Err(Error::Invalid); }
    if let Some(offsets) = find(stbl, b"ctts")? {
        let mut i = 0;
        for row in table(offsets, 8)?.chunks_exact(8) {
            let count = u32be(row, 0)? as usize;
            let raw = u32be(row, 4)?;
            let delta = if offsets[0] == 1 { i64::from(raw as i32) } else { i64::from(raw) };
            if count > n - i { return Err(Error::Invalid); }
            for (t, _) in &mut pts[i..i + count] { *t += delta; }
            i += count;
        }
        if i != n { return Err(Error::Invalid); }
        pts.sort_unstable();
    }
    let millis = |t: i64| u32::try_from((t as u64 * 1000).div_ceil(scale as u64)).map_err(|_| Error::Limit);
    let duration = millis(total)?;
    let rate = Rate::new(n as u32 * 1000, duration)?;
    let origin = pts[0].0;
    let order = pts.into_iter().map(|(t, i)| {
        let time = millis(t - origin)?;
        if time >= duration { return Err(Error::Invalid); }
        Ok((time, i))
    }).collect::<Result<_>>()?;
    Ok((order, duration, rate))
}

// ISO 14496-1 length prefixes are one to four base-128 digits.
fn descriptor(input: &[u8], tag: u8) -> Result<&[u8]> {
    if input.first() != Some(&tag) { return Err(Error::Codec); }
    let mut length = 0;
    for i in 1..=4 {
        let b = *input.get(i).ok_or(Error::Invalid)?;
        length = length * 128 + usize::from(b & 127);
        if b < 128 { return bytes(input, i + 1, length); }
    }
    Err(Error::Invalid)
}

fn audio(trak: &[u8], stbl: &[u8], entry: &[u8], scale: u32, len: u32) -> Result<Audio> {
    let esds = get(entry.get(28..).ok_or(Error::Invalid)?, b"esds")?;
    let es = descriptor(esds.get(4..).ok_or(Error::Invalid)?, 3)?;
    if es.get(2).is_none_or(|flags| flags & 0xe0 != 0) { return Err(Error::Codec); }
    let config = descriptor(&es[3..], 4)?;
    if config.first() != Some(&0x40) { return Err(Error::Codec); }
    let asc = descriptor(config.get(13..).ok_or(Error::Invalid)?, 5)?;
    let mut skip = 0;
    if let Some(edts) = find(trak, b"edts")? {
        let elst = get(edts, b"elst")?;
        let trim = if elst.first() == Some(&1) { u64be(elst, 16)? as i64 } else { u32be(elst, 12)? as i32 as i64 };
        if trim > 0 { skip = trim as u64; }
    }
    let samples = samples(stbl, len, AUDIO_LIMIT, 16384)?;
    Audio::new(samples, asc, scale, skip)
}

pub(super) fn index(reader: &mut Reader, len: u32) -> Result<Index> {
    let meta = header(reader, len)?;
    let mut root = &meta[..];
    let mut video = None;
    let mut sound = None;
    while !root.is_empty() {
        let (name, trak) = next(&mut root)?;
        if name != b"trak" { continue; }
        let media = get(trak, b"mdia")?;
        let handler = bytes(get(media, b"hdlr")?, 8, 4)?;
        if !matches!(handler, b"vide" | b"soun") { continue; }
        let head = get(media, b"mdhd")?;
        let scale = u32be(head, if head.first() == Some(&1) { 20 } else { 12 })?;
        let stbl = get(get(media, b"minf")?, b"stbl")?;
        let stsd = get(stbl, b"stsd")?;
        let (format, entry) = next(&mut stsd.get(8..).ok_or(Error::Invalid)?)?;
        match (handler, format) {
            (b"vide", b"avc1" | b"avc3") if video.is_none() => {
                let visual = entry.get(78..).ok_or(Error::Invalid)?;
                let avcc = get(visual, b"avcC")?;
                let samples = samples(stbl, len, MAX_FRAMES, super::MAX_JPEG)?;
                let (order, duration, rate) = times(stbl, scale, samples.len())?;
                let mut keys = vec![false; samples.len()];
                if let Some(sync) = find(stbl, b"stss")? {
                    for entry in table(sync, 4)?.chunks_exact(4) {
                        let i = u32be(entry, 0)?.checked_sub(1).ok_or(Error::Invalid)?;
                        *keys.get_mut(i as usize).ok_or(Error::Invalid)? = true;
                    }
                }
                keys[0] = true;
                let mut decoder = Video::mp4(avcc, order, duration, keys)?;
                decoder.color = super::avc::Color::from_colr(find(visual, b"colr")?);
                video = Some(Index { frames: samples, codec: Codec::Avc(Box::new(decoder)), rate });
            }
            (b"soun", b"mp4a") if sound.is_none() => {
                // An unsupported audio track must not prevent video playback.
                sound = audio(trak, stbl, entry, scale, len).ok();
            }
            _ => {}
        }
    }
    let mut index = video.ok_or(Error::Codec)?;
    if let Codec::Avc(video) = &mut index.codec { video.audio = sound; }
    Ok(index)
}
