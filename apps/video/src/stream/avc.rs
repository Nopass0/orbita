//! Streaming H.264. MP4 supplies decode order, composition timestamps and
//! random access points. Annex B elementary streams are scanned incrementally.
use super::{Codec, Error, Index, MAX_FRAMES, MAX_HEIGHT, MAX_JPEG, MAX_WIDTH, Packets, Rate, Reader, Result,
    Sample, allocate, audio::Audio};
use rusty_h264_common::{YuvFrame, nal::{emulation_unprevent, split_annex_b}};
use rusty_h264_decoder::{Decoder, Sps};
use std::io::Read;

const SC: [u8; 4] = [0, 0, 0, 1];
const MAX_PLANES: usize = 24 << 20;

// A four-byte AVCC length prefix occupies exactly one Annex B start code.
// Reuse the compressed input buffer for this common case.
fn convert_lengths(mut packet: &mut [u8]) -> Result<()> {
    while !packet.is_empty() {
        let (head, body) = packet.split_at_mut_checked(4).ok_or(Error::Invalid)?;
        let n = u32::from_be_bytes(head[..].try_into().unwrap()) as usize;
        if n == 0 || n > body.len() { return Err(Error::Invalid); }
        head.copy_from_slice(&SC);
        packet = &mut body[n..];
    }
    Ok(())
}

/// Matrix from the MP4 colr atom. Multipliers use eight fractional bits.
/// This selects the Y'CbCr matrix and range, without HDR tone mapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Color {
    black: i32,
    y: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

impl Color {
    pub fn from_colr(atom: Option<&[u8]>) -> Self {
        let data = atom.unwrap_or(&[]);
        let matrix = match data.get(..4) {
            Some(b"nclx" | b"nclc") if data.len() >= 10 => u16::from_be_bytes([data[8], data[9]]),
            _ => 6,
        };
        let full = data.starts_with(b"nclx") && data.get(10).is_some_and(|f| f & 0x80 != 0);
        // H.273 Table 4. Use the conventional SD matrix when unspecified.
        let (rv, gu, gv, bu) = match (matrix, full) {
            (1, false) => (459, 55, 136, 541),
            (1, true) => (403, 48, 120, 475),
            (9, false) => (430, 48, 167, 548),
            (9, true) => (377, 42, 146, 482),
            (_, true) => (359, 88, 183, 454),
            (_, false) => (409, 100, 208, 516),
        };
        Self { black: if full {0} else {16}, y: if full {256} else {298}, rv, gu, gv, bu }
    }
}

// Four luma samples share one chroma pair in the supported H.264 4:2:0
// profile. Accumulate the three signed channel offsets once per 2x2 tile.
pub(super) fn paint_420(w: usize, y: &[u8], u: &[u8], v: &[u8], rgb: &mut [u8], color: Color) -> Result<()> {
    let n = rgb.len() / 3;
    if w == 0 || w > MAX_WIDTH as usize || w % 2 != 0 || rgb.len() % 3 != 0
        || n % (2 * w) != 0 || y.len() < n || u.len() < n/4 || v.len() < n/4 {
        return Err(Error::Invalid);
    }
    for (row, dst) in rgb.chunks_exact_mut(6*w).enumerate() {
        let uv = row*w/2;
        let luma = &y[row*2*w..][..2*w];
        let (upper, lower) = dst.split_at_mut(3*w);
        for x in 0..w/2 {
            let cb = i32::from(u[uv+x])-128;
            let cr = i32::from(v[uv+x])-128;
            let offsets = [color.rv*cr, -color.gu*cb-color.gv*cr, color.bu*cb];
            let pixel = |value: u8| {
                let brightness = (i32::from(value)-color.black)*color.y + 128;
                offsets.map(|ch| ((brightness+ch)>>8).clamp(0,255) as u8)
            };
            let a = &mut upper[6*x..][..6];
            let b = &mut lower[6*x..][..6];
            a[..3].copy_from_slice(&pixel(luma[2*x]));
            a[3..].copy_from_slice(&pixel(luma[2*x+1]));
            b[..3].copy_from_slice(&pixel(luma[w+2*x]));
            b[3..].copy_from_slice(&pixel(luma[w+2*x+1]));
        }
    }
    Ok(())
}

pub(super) struct Video {
    pub audio: Option<Audio>,
    pub color: Color,
    pub order: Vec<(u32, usize)>,
    pub duration: u32,
    display: Vec<usize>,
    keys: Vec<bool>,
    prefix: Vec<u8>,
    length: usize,
    decoder: Box<Decoder>,
    next: usize,
    future: Vec<(usize, YuvFrame)>,
    annex: Vec<u8>,
}

fn check(unit: &[u8]) -> Result<()> {
    // Limit NAL count before the decoder builds a vector of slice descriptors.
    if unit.windows(3).filter(|s| *s == [0, 0, 1]).take(257).count() > 256 {
        return Err(Error::Limit);
    }
    for nal in split_annex_b(unit) {
        if nal.first().is_none_or(|h| h & 31 != 7) { continue; }
        let sps = Sps::parse(&emulation_unprevent(&nal[1..])).map_err(|_| Error::Codec)?;
        let (w, h) = (sps.coded_width(), sps.coded_height());
        let refs = sps.max_num_ref_frames as usize;
        if !sps.frame_mbs_only || sps.chroma_format_idc != 1 { return Err(Error::Codec); }
        // Permit 720p inside the existing VIEW_FRAME limit. Bound references
        // separately before the decoder allocates planes and motion vectors.
        if w > MAX_WIDTH as usize || h > MAX_HEIGHT as usize || refs > 8
            || w * h * (10 + refs * 4) > MAX_PLANES {
            return Err(Error::Limit);
        }
    }
    Ok(())
}

impl Video {
    pub fn mp4(avcc: &[u8], order: Vec<(u32, usize)>, duration: u32, keys: Vec<bool>) -> Result<Self> {
        if avcc.len() < 7 || avcc.len() > 65536 || avcc[0] != 1 { return Err(Error::Codec); }
        let length = ((avcc[4] & 3) + 1) as usize;
        let mut prefix = Vec::new();
        let mut data = &avcc[5..];
        for (tag, mask) in [(7, 31), (8, 255)] {
            let (&count, rest) = data.split_first().ok_or(Error::Invalid)?;
            data = rest;
            for _ in 0..count & mask {
                if data.len() < 3 || data[2] & 31 != tag { return Err(Error::Invalid); }
                let n = u16::from_be_bytes([data[0], data[1]]) as usize;
                if n == 0 || n > data.len() - 2 { return Err(Error::Invalid); }
                prefix.extend(SC);
                prefix.extend_from_slice(&data[2..2+n]);
                data = &data[2+n..];
            }
        }
        check(&prefix)?;
        Self::new(order, duration, keys, prefix, length)
    }

    fn new(order: Vec<(u32, usize)>, duration: u32, keys: Vec<bool>, prefix: Vec<u8>, length: usize) -> Result<Self> {
        let mut display = vec![0; order.len()];
        for (i, &(_, decode)) in order.iter().enumerate() {
            if i.abs_diff(decode) > 8 { return Err(Error::Limit); }
            display[decode] = i;
        }
        let mut decoder = Box::new(Decoder::new());
        if !prefix.is_empty() { decoder.decode(&prefix).map_err(|_| Error::Invalid)?; }
        Ok(Self { order, duration, keys, display, prefix, length, decoder, next: 0,
            audio: None, color: Color::from_colr(None), future: Vec::new(), annex: Vec::new() })
    }

    fn packet(&mut self, packet: &mut [u8]) -> Result<YuvFrame> {
        let annex: &[u8] = if self.length == 0 { packet }
        else if self.length == 4 {
            convert_lengths(packet)?;
            packet
        } else {
            let mut bytes = &packet[..];
            self.annex.clear();
            while !bytes.is_empty() {
                let field = bytes.get(..self.length).ok_or(Error::Invalid)?;
                let n = field.iter().fold(0usize, |v, &b| (v << 8) | usize::from(b));
                bytes = &bytes[self.length..];
                if n == 0 || n > bytes.len() || self.annex.len() + 4 + n > MAX_JPEG as usize {
                    return Err(Error::Invalid);
                }
                self.annex.extend(SC);
                self.annex.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
            }
            self.annex.as_slice()
        };
        check(annex)?;
        self.decoder.decode(annex).map_err(|_| Error::Invalid)?.ok_or(Error::Codec)
    }

    fn rgb(&mut self, frame: YuvFrame, pixels: &mut Vec<u8>) -> Result<(u32, u32)> {
        let (w, h) = (frame.width, frame.height);
        if w % 2 != 0 || h % 2 != 0 || w == 0 || h == 0 { return Err(Error::Codec); }
        allocate(pixels, w as u32, h as u32)?;
        paint_420(w, &frame.y, &frame.u, &frame.v, pixels, self.color)?;
        self.decoder.recycle_frame(frame);
        Ok((w as u32, h as u32))
    }

    /// Decode at most `budget` samples per interactive tick. On an expensive
    /// seek the event loop can service a pause or a newer seek between batches.
    pub fn decode(&mut self, reader: &mut Packets, frames: &[Sample], encoded: &mut [u8],
                  pixels: &mut Vec<u8>, target: usize, budget: usize) -> Result<Option<(u32, u32)>> {
        if let Some(i) = self.future.iter().position(|(i, _)| *i == target) {
            let (_, frame) = self.future.swap_remove(i);
            return self.rgb(frame, pixels).map(Some);
        }
        let desired = self.order[target].1;
        if desired < self.next || self.keys[self.next..=desired].iter().any(|v| *v) && desired != self.next {
            let key = self.keys[..=desired].iter().rposition(|v| *v).ok_or(Error::Invalid)?;
            if key != self.next {
                self.future.clear();
                self.decoder = Box::new(Decoder::new());
                if !self.prefix.is_empty() { self.decoder.decode(&self.prefix).map_err(|_| Error::Invalid)?; }
                self.next = key;
            }
        }
        // Recycle stale reordered frames when late ticks skip over them.
        for i in (0..self.future.len()).rev() {
            if self.future[i].0 <= target {
                let (_, old) = self.future.swap_remove(i);
                self.decoder.recycle_frame(old);
            }
        }
        for _ in 0..budget {
            let sample = frames[self.next];
            let input = &mut encoded[..sample.len as usize];
            reader.read(sample, input)?;
            let frame = self.packet(input)?;
            let show = self.display[self.next];
            self.next += 1;
            if show == target {
                return self.rgb(frame, pixels).map(Some);
            } else if show > target {
                if self.future.len() >= 4 { return Err(Error::Limit); }
                self.future.push((show, frame));
            } else {
                self.decoder.recycle_frame(frame);
            }
        }
        Ok(None)
    }
}

/// Scan start codes across read boundaries. A nonzero first bit after the
/// NAL header encodes first_mb_in_slice=0 and begins a new picture.
pub(super) fn raw(reader: &mut Reader, len: u32) -> Result<Index> {
    let rate = Rate::new(25, 1)?;
    let mut frames = Vec::new();
    let mut keys = Vec::new();
    let mut buffer = [0; 16384];
    let (mut pos, mut start, mut zeros) = (0u32, 0u32, 0u32);
    let mut header = None;
    let mut nal = None;
    let (mut vcl, mut key, mut has_sps) = (false, false, false);
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 { break; }
        for &byte in &buffer[..n] {
            if let Some((off, kind)) = nal.take() {
                let slice = matches!(kind, 1 | 5);
                if vcl && ((slice && byte & 128 != 0) || matches!(kind, 6..=9)) {
                    if frames.len() >= MAX_FRAMES || off - start > MAX_JPEG { return Err(Error::Limit); }
                    frames.push(Sample { start, len: off - start });
                    keys.push(key);
                    start = off;
                    vcl = false;
                    key = false;
                    has_sps = false;
                }
                has_sps |= kind == 7;
                key |= kind == 5 && has_sps;
                vcl |= slice;
            }
            if let Some(off) = header.take() { nal = Some((off, byte & 31)); }
            if byte == 1 && zeros >= 2 { header = Some(pos - zeros.min(3)); }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            pos += 1;
        }
    }
    if vcl {
        if frames.len() >= MAX_FRAMES || len - start > MAX_JPEG { return Err(Error::Limit); }
        frames.push(Sample { start, len: len - start });
        keys.push(key);
    }
    if keys.first() != Some(&true) { return Err(Error::Codec); }
    let order = (0..frames.len()).map(|i| (rate.time(i) as u32, i)).collect();
    let video = Video::new(order, rate.time(frames.len()) as u32, keys, Vec::new(), 0)?;
    Ok(Index { frames, codec: Codec::Avc(Box::new(video)), rate })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_matrix_and_range_preserve_sd_and_hd_red_and_neutral_shades() {
        assert_eq!(Color::from_colr(Some(b"nclx")), Color::from_colr(None));
        for (atom, y, u, v, low) in [
            (b"nclx\0\x01\0\x01\0\x01\x00", 63, 102, 240, 0),
            (b"nclx\0\x01\0\x01\0\x01\x80", 54, 99, 255, 16),
            (b"nclc\0\x01\0\x01\0\x06\x80", 81, 90, 240, 0),
            (b"nclx\0\x01\0\x01\0\x06\x80", 76, 85, 255, 16),
            (b"nclx\0\x09\0\x0e\0\x09\x00", 74, 97, 240, 0),
        ] {
            let mut dst = [0; 24];
            let plane = [y, y, 16, 16, y, y, 16, 16];
            paint_420(4,&plane,&[u,128],&[v,128],&mut dst,Color::from_colr(Some(atom))).unwrap();
            assert!(dst[0]>=253 && dst[1]<=2 && dst[2]<=2, "{atom:?} {dst:?}");
            assert_eq!(&dst[6..9], &[low;3]);
        }
    }

    #[test]
    fn avcc_in_place_uses_each_length_once_and_rejects_partial_packets() {
        let mut frame = [0,0,0,2,0x67,7,0,0,0,3,0x65,0,1];
        convert_lengths(&mut frame).unwrap();
        assert_eq!(frame, [0,0,0,1,0x67,7,0,0,0,1,0x65,0,1]);
        for mut bytes in [vec![0,0,0], vec![0; 4], vec![0,0,0,2,0x67],
                          vec![0,0,0,1,0x65,1], vec![255;4]] {
            assert_eq!(convert_lengths(&mut bytes), Err(Error::Invalid));
        }
    }
}
