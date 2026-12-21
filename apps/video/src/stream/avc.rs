//! Streaming H.264. MP4 supplies decode order, composition timestamps and
//! random access points. Annex B elementary streams are scanned incrementally.
use super::{Codec, Error, Index, MAX_FRAMES, MAX_HEIGHT, MAX_JPEG, MAX_WIDTH, Rate, Reader, Result,
    Sample, allocate, audio::Audio, y4m};
use rusty_h264_common::{YuvFrame, nal::{emulation_unprevent, split_annex_b}};
use rusty_h264_decoder::{Decoder, Sps};
use std::io::{Read, Seek, SeekFrom};

const SC: [u8; 4] = [0, 0, 0, 1];

pub(super) struct Video {
    pub audio: Option<Audio>,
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
        // The std process has a fixed heap. Reject excessive reference budgets
        // before allocating decoded planes, motion vectors or display buffers.
        if w > MAX_WIDTH as usize || h > MAX_HEIGHT as usize || refs > 8
            || w * h * (10 + refs * 4) > 7_300_000 {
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
            audio: None, future: Vec::new(), annex: Vec::new() })
    }

    fn packet(&mut self, mut bytes: &[u8]) -> Result<YuvFrame> {
        let annex = if self.length == 0 { bytes } else {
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
        for (y, row) in pixels.chunks_exact_mut(w * 3).enumerate() {
            let uv = (y / 2) * (w / 2);
            for (x, pixel) in row.chunks_exact_mut(3).enumerate() {
                let index = uv + x / 2;
                pixel.copy_from_slice(&y4m::convert(frame.y[y*w+x], frame.u[index], frame.v[index], false));
            }
        }
        self.decoder.recycle_frame(frame);
        Ok((w as u32, h as u32))
    }

    /// Decode at most `budget` samples per interactive tick. On an expensive
    /// seek the event loop can service a pause or a newer seek between batches.
    pub fn decode(&mut self, reader: &mut Reader, frames: &[Sample], encoded: &mut [u8],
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
        self.future.retain(|(i, _)| *i > target);
        for _ in 0..budget {
            let sample = frames[self.next];
            reader.seek(SeekFrom::Start(sample.start as u64))?;
            let input = &mut encoded[..sample.len as usize];
            reader.read_exact(input)?;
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
