//! The container indexes only genuine coded keyframes. A decoder is
//! bounded to its track's original geometry before it sees any data.
use super::{Codec, Config, Error, Movie, Result};
use crate::apps::video::{
    Picture,
    decoded::{Reservation, Yuv},
};
use alloc::boxed::Box;
#[cfg(test)]
use alloc::vec::Vec;

pub(super) fn inspect(
    data: &[u8],
    codec: Codec,
    dimensions: (usize, usize),
) -> Result<(bool, bool)> {
    match codec {
        Codec::Vp8 => {
            let tag = data.get(..3).ok_or(Error::Format)?;
            let key = tag[0] & 1 == 0;
            let prefix = if key { 10 } else { 3 };
            let size = (u32::from_le_bytes([tag[0], tag[1], tag[2], 0]) >> 5) as usize;
            if tag[0] & 0x08 != 0 || size == 0 || prefix + size > data.len() {
                return Err(Error::Format);
            }
            if key {
                if data[3..6] != [0x9d, 1, 0x2a] {
                    return Err(Error::Format);
                }
                let dim = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]) as usize;
                if (dim(6), dim(8)) != dimensions {
                    return Err(Error::Codec);
                }
            }
            Ok((key, tag[0] & 0x10 != 0))
        }
        Codec::Vp9 => vp9_packet(data),
        Codec::Av1(limits) => limits.inspect(data).map_err(|_| Error::Frame),
    }
}

// A trailing byte in 0xc0..0xdf alone does not imply a superframe.
// Require a matching opening marker, then prove that every subframe
// is bounded, the index is exhaustive and exactly zero or one picture
// is visible. This mirrors the decoder's one-surface-per-packet contract.
fn vp9_packet(packet: &[u8]) -> Result<(bool, bool)> {
    let marker = *packet.last().ok_or(Error::Format)?;
    let stride = 1 + ((marker >> 3) & 3) as usize;
    let count = 1 + (marker & 7) as usize;
    let index_len = stride * count + 2;
    if marker & 0xe0 != 0xc0
        || packet.len() < index_len
        || packet[packet.len() - index_len] != marker
    {
        return vp9_header(packet);
    }
    let (mut payload, index) = packet.split_at(packet.len() - index_len);
    let mut key = false;
    let mut visible = false;
    for (i, size) in index[1..index.len() - 1].chunks_exact(stride).enumerate() {
        let len = size
            .iter()
            .rev()
            .fold(0usize, |x, &y| (x << 8) | usize::from(y));
        let (frame, rest) = payload.split_at_checked(len).ok_or(Error::Format)?;
        payload = rest;
        let (intra, display) = vp9_header(frame)?;
        if i == 0 {
            key = intra;
        }
        if display && visible {
            return Err(Error::Codec);
        }
        visible |= display;
    }
    if !payload.is_empty() {
        return Err(Error::Format);
    }
    Ok((key, visible))
}

fn vp9_header(data: &[u8]) -> Result<(bool, bool)> {
    let first = *data.first().ok_or(Error::Format)?;
    // Profile 0 in WebM is 8-bit YUV 4:2:0. The decoder repeats
    // geometry and colour checks on every frame of a superframe.
    if first & 0xf0 != 0x80 {
        return Err(Error::Codec);
    }
    let key = first & 0x0c == 0;
    if key && data.get(1..4) != Some(&[0x49, 0x83, 0x42]) {
        return Err(Error::Format);
    }
    Ok((key, first & 0x0a != 0))
}

#[test]
fn vp9_superframes_preserve_visibility_and_validate_every_part() {
    assert_eq!(vp9_packet(&[0x84, 1, 0xc1]).unwrap(), (false, false));
    assert_eq!(
        vp9_packet(&[0x84, 0x86, 0xc1, 1, 1, 0xc1]).unwrap(),
        (false, true)
    );
    assert_eq!(
        vp9_packet(&[0x80, 0x49, 0x83, 0x42, 0x88, 0xc9, 4, 0, 1, 0, 0xc9]).unwrap(),
        (true, true)
    );
    for data in [
        &[0x84, 0x86, 0xc1, 2, 1, 0xc1][..], // out of bounds
        &[0x84, 0x86, 1, 0xc1, 1, 1, 0xc1],  // unused byte
        &[0x84, 0x86, 0xc1, 0, 2, 0xc1],     // empty frame
        &[0x86, 0x86, 0xc1, 1, 1, 0xc1],     // two displayed frames
        &[0x84, 0x96, 0xc1, 1, 1, 0xc1],     // profile change
        &[0x84, 0x82, 0xc1, 1, 1, 0xc1],     // key frame without sync code
    ] {
        assert!(vp9_packet(data).is_err());
    }
}

enum Decoder {
    Vp8(Box<fabric_vp8::Decoder>),
    Vp9(Box<fabric_vp9::Decoder>),
    Av1(Box<fabric_av1::fixed::Fixed>),
}

pub(super) enum Surface {
    Vp8(fabric_vp8::Picture),
    Vp9(fabric_vp9::Picture),
    Av1(fabric_av1::Picture),
}

impl Surface {
    fn planes(&self) -> Result<[(&[u8], usize); 3]> {
        match self {
            Surface::Vp8(p) => Ok([(&p.y, p.y_stride), (&p.u, p.uv_stride), (&p.v, p.uv_stride)]),
            Surface::Av1(p) => {
                fn plane(s: &fabric_av1::Samples, stride: usize) -> Result<(&[u8], usize)> {
                    match s {
                        fabric_av1::Samples::Eight(data) => Ok((data.as_slice(), stride)),
                        _ => Err(Error::Codec),
                    }
                }
                Ok([
                    plane(&p.y, p.y_stride)?,
                    plane(&p.u, p.uv_stride)?,
                    plane(&p.v, p.uv_stride)?,
                ])
            }
            Surface::Vp9(p) => {
                let plane = |i: usize| {
                    let p = &p.planes[i];
                    match &p.samples {
                        fabric_vp9::Samples::Eight(data) => Ok((data.as_slice(), p.stride)),
                        _ => Err(Error::Codec),
                    }
                };
                Ok([plane(0)?, plane(1)?, plane(2)?])
            }
        }
    }

    #[cfg(test)]
    pub(super) fn yuv(&self) -> Vec<u8> {
        self.planes()
            .unwrap()
            .iter()
            .flat_map(|(data, _)| data.iter().copied())
            .collect()
    }

    fn picture(self, index: usize, movie: &Movie, config: &Config) -> Result<Picture> {
        let (w, h) = (movie.width, movie.height);
        let color = config.colors.unwrap_or_else(|| match &self {
            Self::Vp8(_) => (false, false),
            Self::Vp9(p) => (p.full_range, p.color_space == 2),
            Self::Av1(p) => (p.full_range, p.matrix_coefficients == 1),
        });
        Yuv::new(color.0, color.1).picture(index, config.id, w, h, self.planes()?)
    }
}

pub(in crate::apps::video) struct Cursor {
    decoder: Decoder,
    next: usize,
    _budget: Reservation,
}

// Geometry was checked while reading TrackEntry. Include padded planes,
// reference slots, motion fields, entropy contexts and RGBA conversion.
// No decoder is constructed until the shared budget accepts the charge.
pub(super) fn charge(codec: Codec, w: usize, h: usize) -> Result<usize> {
    let (block, cost, overhead_mib) = match codec {
        Codec::Vp8 if fabric_vp8::Decoder::supports_fixed_size(w, h) => (64, 20, 1),
        // Fixed 8-bit 4:2:0 only. Eight VP9 slots and a current frame,
        // three u16 planes per frame (3 B/px). Active refs alias slots.
        // Include two cropped u8 pictures even for a rejected superframe,
        // block maps (asserted in fabric_vp9) and three RGBA surfaces.
        Codec::Vp9 if fabric_vp9::Decoder::supports_fixed_size(w, h) => {
            (64, 9 * 3 + 2 * 3 / 2 + 2 + 3 * 4, 2)
        }
        Codec::Av1(_)
            if (1..=1280).contains(&w) && (1..=1280).contains(&h) && w * h <= 1280 * 720 =>
        {
            (128, 72, 4)
        }
        _ => return Err(Error::Limit),
    };
    Ok(1024 * 1024 * overhead_mib + w.next_multiple_of(block) * h.next_multiple_of(block) * cost)
}

impl Cursor {
    pub(super) fn new(movie: &Movie, config: &Config, start: usize) -> Result<Self> {
        let (w, h) = (movie.width, movie.height);
        let budget = Reservation::new(charge(config.codec, w, h)?)?;
        let decoder = match config.codec {
            Codec::Vp8 => Decoder::Vp8(Box::new(
                fabric_vp8::Decoder::fixed(w, h).map_err(|_| Error::Limit)?,
            )),
            Codec::Av1(_) => Decoder::Av1(Box::new(
                fabric_av1::fixed::Fixed::new(w as u32, h as u32, &config.setup)
                    .map_err(|_| Error::Codec)?,
            )),
            Codec::Vp9 => Decoder::Vp9(Box::new(
                fabric_vp9::Decoder::fixed(w, h).map_err(|_| Error::Limit)?,
            )),
        };
        Ok(Self {
            decoder,
            next: start,
            _budget: budget,
        })
    }

    pub(super) fn packet(&mut self, movie: &Movie, config: &Config) -> Result<Option<Surface>> {
        let bytes = movie
            .data
            .get(config.packets.get(self.next).ok_or(Error::Frame)?.clone())
            .ok_or(Error::Frame)?;
        self.next += 1;
        match &mut self.decoder {
            Decoder::Vp8(d) => d
                .decode(bytes)
                .map(|p| p.map(Surface::Vp8))
                .map_err(|_| Error::Frame),
            Decoder::Av1(d) => d
                .decode(bytes)
                .map(|p| p.map(Surface::Av1))
                .map_err(|_| Error::Frame),
            Decoder::Vp9(d) => d
                .decode(bytes)
                .map(|mut pics| pics.pop().map(Surface::Vp9))
                .map_err(|_| Error::Frame),
        }
    }

    pub(in crate::apps::video) fn step(
        slot: &mut Option<Box<Self>>,
        movie: &Movie,
        config: &Config,
        index: usize,
    ) -> Result<Option<Picture>> {
        let target = *config.visible.get(index).ok_or(Error::Frame)?;
        let prior = config
            .keys
            .partition_point(|&i| i <= target)
            .checked_sub(1)
            .ok_or(Error::Format)?;
        let key = config.keys[prior];
        if slot
            .as_ref()
            .is_none_or(|s| s.next > target || s.next < key)
        {
            *slot = None;
            *slot = Some(Box::new(Self::new(movie, config, key)?));
        }
        let cursor = slot.as_mut().ok_or(Error::Frame)?;
        // Bound an AP slice even on a long forward or backward seek.
        let frame = cursor.packet(movie, config)?;
        if cursor.next <= target {
            return Ok(None);
        }
        frame
            .ok_or(Error::Frame)?
            .picture(index, movie, config)
            .map(Some)
    }
}

#[cfg(test)]
mod hd {
    use super::*;
    use crate::apps::video::{Append, MediaSource};
    use crate::gfx::bitmap::crc32;

    const VP8: &[u8] = include_bytes!("../fixtures/hd-vp8.webm");
    const VP9: &[u8] = include_bytes!("../fixtures/hd-vp9.webm");
    const MP4: &[u8] = include_bytes!("../fixtures/hd-vp9.mp4");

    fn fragment(input: &[u8], mut source: MediaSource) -> Movie {
        let Append::Ready(group) = source.append(0, input).unwrap() else {
            panic!("expected a complete Full HD fragment");
        };
        group.0
    }

    #[test]
    fn full_hd_bounds_precede_plane_allocation_in_both_containers() {
        for (src, source, size) in [
            (VP8, MediaSource::webm(), (1080, 1920)),
            (VP9, MediaSource::webm(), (1920, 1080)),
            (MP4, MediaSource::new(), (1920, 1080)),
        ] {
            let movie = fragment(src, source);
            assert_eq!((movie.width, movie.height), size);
            assert_eq!(movie.frames.len(), 2);
        }
        for (w, h) in [
            (0, 1080),
            (1921, 1080),
            (1920, 1081),
            (1080, 1921),
            (usize::MAX, usize::MAX),
        ] {
            assert_eq!(charge(Codec::Vp8, w, h), Err(Error::Limit));
            assert_eq!(charge(Codec::Vp9, w, h), Err(Error::Limit));
            assert!(fabric_vp8::Decoder::fixed(w, h).is_err());
            assert!(fabric_vp9::Decoder::fixed(w, h).is_err());
        }
        assert_eq!(
            charge(Codec::Vp9, 1920, 1080).unwrap(),
            44 * 1920 * 1088 + 2 * 1024 * 1024
        );
        assert_eq!(
            charge(Codec::Vp8, 1080, 1920).unwrap(),
            20 * 1920 * 1088 + 1024 * 1024
        );
    }

    #[test]
    #[ignore = "run full_hd_decode tests serially with the shared 96 MiB decoder budget"]
    fn full_hd_decode_webm_and_mp4_match_ffmpeg() {
        let vp9 = [0x52522f51, 0x7f8c3870];
        for (src, source, checksums) in [
            (VP8, MediaSource::webm(), [0x4118a4ba, 0x841e8df0]),
            (VP9, MediaSource::webm(), vp9),
            (MP4, MediaSource::new(), vp9),
        ] {
            let movie = fragment(src, source);
            let cfg = movie.webm.as_ref().unwrap();
            let mut cursor = Cursor::new(&movie, cfg, 0).unwrap();
            if matches!(cfg.codec, Codec::Vp9) {
                assert!(matches!(Cursor::new(&movie, cfg, 0), Err(Error::Limit)));
            }
            for (i, expected) in checksums.into_iter().enumerate() {
                let frame = cursor.packet(&movie, cfg).unwrap().unwrap();
                assert_eq!(crc32(&frame.yuv()), expected);
                let p = frame.picture(i, &movie, cfg).unwrap();
                assert_eq!(p.image.dimensions(), (movie.width, movie.height));
            }
            drop(cursor);
            assert!(Cursor::new(&movie, cfg, 0).is_ok());
        }
    }
}
