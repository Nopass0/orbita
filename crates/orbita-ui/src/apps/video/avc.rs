//! Bounded AVC decoding. Keep the DPB across forward seeks and reset it
//! only on jumps to another IDR or a frame no longer in the reorder queue.
//! The MP4 sample order and presentation order may differ.
use super::decoded::{Reservation, Yuv};
use super::{Error, Movie, Picture};
#[cfg(test)]
use crate::gfx::bitmap::crc32;
use alloc::{boxed::Box, vec, vec::Vec};
use core::ops::Range;
use rust_h264::{
    decoder::{Decoder, Frame},
    nal::{self, NalUnitType, SpsInfo},
};

const MAX_REORDER: usize = 8;
const MAX_SLICES: usize = 16;

pub(super) struct Config {
    setup: Vec<u8>,
    len: usize,
    info: SpsInfo,
    decode: Vec<usize>,
    display: Vec<usize>,
    keys: Vec<usize>,
    id: usize,
}

// Count the padded macroblocks, including the eight cropped rows at
// 1080p. Check the SPS during indexing, before any DPB allocation.
fn charge(info: &SpsInfo) -> Result<usize, Error> {
    if !(1..=1920).contains(&info.coded_width)
        || !(1..=1088).contains(&info.coded_height)
        || info.height > 1080
        || info.reference_frames > 8
        || info
            .max_reorder_frames
            .is_some_and(|n| n as usize > MAX_REORDER)
    {
        return Err(Error::Limit);
    }
    let pixels = (info.coded_width * info.coded_height) as usize;
    let refs = info.reference_frames as usize;
    // Preserve the previous 720p reference budget. At larger sizes
    // permit up to three full-HD references (four exceed 96 MiB).
    if pixels * refs > (5 * 1280 * 720).max(3 * pixels) {
        return Err(Error::Limit);
    }
    Ok(pixels * (24 + 6 * refs) + 1024 * 1024)
}

impl Config {
    pub(super) fn new(
        setup: &[u8],
        source: &[u8],
        frames: &[Range<usize>],
        decode: Vec<usize>,
        w: usize,
        h: usize,
    ) -> Result<Self, Error> {
        if setup.len() > 16 * 1024 {
            return Err(Error::Limit);
        }
        let cfg = nal::parse_avcc_config(setup).map_err(|_| Error::Format)?;
        if cfg.sps_nals.len() != 1
            || cfg.pps_nals.is_empty()
            || cfg.pps_nals.len() > 8
            || cfg
                .pps_nals
                .iter()
                .any(|p| p.nal_unit_type != NalUnitType::Pps)
        {
            return Err(Error::Codec);
        }
        let info = nal::parse_sps_info(&cfg.sps_nals[0]).map_err(|_| Error::Format)?;
        if !info.progressive
            || info.bit_depth_luma != 8
            || info.bit_depth_chroma != 8
            || info.chroma_format != 1
            || (info.width as usize, info.height as usize) != (w, h)
            || !w.is_multiple_of(2)
            || !h.is_multiple_of(2)
        {
            return Err(Error::Codec);
        }
        charge(&info)?;
        let mut keys = Vec::new();
        for (i, frame) in frames.iter().enumerate() {
            if inspect(&source[frame.clone()], cfg.length_size)? {
                keys.push(i);
            }
        }
        if keys.first() != Some(&0) || decode.len() != frames.len() {
            return Err(Error::Format);
        }
        let mut display = vec![0; frames.len()];
        for (i, &n) in decode.iter().enumerate() {
            if i.abs_diff(n) > MAX_REORDER {
                return Err(Error::Limit);
            }
            display[n] = i;
        }
        Ok(Self {
            setup: setup.into(),
            len: cfg.length_size,
            info,
            decode,
            display,
            keys,
            id: super::decoded::identity(),
        })
    }

    fn start(&self, frame: usize) -> usize {
        self.keys[self.keys.partition_point(|k| *k <= frame) - 1]
    }

    fn picture(&self, frame: Frame, index: usize) -> Result<Picture, Error> {
        let (width, height) = (self.info.width as usize, self.info.height as usize);
        if frame.width != self.info.width
            || frame.height != self.info.height
            || frame.bit_depth != 8
            || frame.y.len() != width * height
            || frame.u.len() != width * height / 4
            || frame.v.len() != frame.u.len()
        {
            return Err(Error::Frame);
        }
        let bt709 = self.info.matrix == 1 || (self.info.matrix == 2 && height >= 720);
        let matrix = Yuv::new(self.info.full_range, bt709);
        matrix.picture(
            index,
            self.id,
            width,
            height,
            [
                (&frame.y, width),
                (&frame.u, width / 2),
                (&frame.v, width / 2),
            ],
        )
    }
}

/// Reject truncated length fields before handing a sample to parse_avcc.
/// A track must have a static configuration and one complete picture per
/// sample. Ignoring changed SPS in-band would bypass the allocation budget.
fn inspect(mut data: &[u8], length: usize) -> Result<bool, Error> {
    let mut chunks = 0;
    let mut slices = 0;
    let mut key = false;
    while !data.is_empty() {
        chunks += 1;
        if chunks > 32 {
            return Err(Error::Limit);
        }
        let n = data
            .get(..length)
            .ok_or(Error::Format)?
            .iter()
            .fold(0usize, |acc, &b| (acc << 8) | b as usize);
        let raw = data
            .get(length..)
            .and_then(|b| b.get(..n))
            .ok_or(Error::Format)?;
        let kind = *raw.first().ok_or(Error::Format)?;
        if kind & 0x80 != 0 {
            return Err(Error::Format);
        }
        match kind & 31 {
            t @ (1 | 5) => {
                // first_mb_in_slice is Exp-Golomb-coded. Only zero has
                // the first bit of its code word set.
                let first = raw.get(1).ok_or(Error::Format)? & 0x80 != 0;
                if first != (slices == 0) || (!first && (t == 5) != key) {
                    return Err(Error::Format);
                }
                key = t == 5;
                slices += 1;
                if slices > MAX_SLICES {
                    return Err(Error::Limit);
                }
            }
            6 | 9 | 10 | 11 | 12 => {}
            _ => return Err(Error::Codec),
        }
        data = &data[length + n..];
    }
    (slices != 0).then_some(key).ok_or(Error::Format)
}

/// A decoder is owned either by one worker or by the window, never both.
pub(super) struct Cursor {
    decoder: Box<Decoder>,
    next: usize,
    // The decoder returns the preceding picture with the first NAL of
    // the next one. Record its exact MP4 index until that point.
    pending: Option<usize>,
    future: Vec<(usize, Frame)>,
    _budget: Reservation,
}

impl Cursor {
    fn new(config: &Config, start: usize) -> Result<Self, Error> {
        let budget = Reservation::new(charge(&config.info)?)?;
        let mut state = Self {
            decoder: Box::new(Decoder::new()),
            next: start,
            pending: None,
            future: Vec::new(),
            _budget: budget,
        };
        let cfg = nal::parse_avcc_config(&config.setup).map_err(|_| Error::Format)?;
        for nal in cfg.sps_nals.iter().chain(&cfg.pps_nals) {
            state.decoder.decode_nal(nal).map_err(|_| Error::Codec)?;
        }
        Ok(state)
    }

    fn advance(&mut self, movie: &Movie, config: &Config) -> Result<Option<(usize, Frame)>, Error> {
        let prev = self.pending.take();
        let frame = if self.next < movie.frames.len() {
            let mut ready = None;
            let raw = &movie.data[movie.frames[self.next].clone()];
            for nal in nal::parse_avcc(raw, config.len) {
                if !matches!(
                    nal.nal_unit_type,
                    NalUnitType::Slice | NalUnitType::SliceIdr
                ) {
                    continue;
                }
                if let Some(f) = self.decoder.decode_nal(&nal).map_err(|_| Error::Frame)?
                    && ready.replace(f).is_some()
                {
                    return Err(Error::Frame);
                }
            }
            self.pending = Some(self.next);
            self.next += 1;
            ready
        } else {
            if prev.is_none() {
                return Err(Error::Frame);
            }
            self.decoder.flush()
        };
        match (prev, frame) {
            (None, None) => Ok(None),
            (Some(i), Some(frame)) => Ok(Some((config.display[i], frame))),
            _ => Err(Error::Frame),
        }
    }

    pub(super) fn step(
        slot: &mut Option<Box<Self>>,
        movie: &Movie,
        config: &Config,
        target: usize,
        limit: usize,
    ) -> Result<Option<Picture>, Error> {
        let wanted = *config.decode.get(target).ok_or(Error::Frame)?;
        let idr = config.start(wanted);
        if let Some(cursor) = slot {
            if let Some(entry) = cursor.future.iter().position(|(p, _)| *p == target) {
                let (_, frame) = cursor.future.swap_remove(entry);
                return config.picture(frame, target).map(Some);
            }
            cursor.future.retain(|(p, _)| *p > target);
            if (cursor.next > wanted && cursor.pending != Some(wanted)) || cursor.next < idr {
                *slot = None;
            }
        }
        if slot.is_none() {
            *slot = Some(Box::new(Self::new(config, idr)?));
        }
        let state = slot.as_mut().ok_or(Error::Frame)?;
        for _ in 0..limit {
            if let Some((present, frame)) = state.advance(movie, config)? {
                if present == target {
                    return config.picture(frame, present).map(Some);
                }
                if present > target {
                    if state.future.len() >= MAX_REORDER {
                        return Err(Error::Limit);
                    }
                    state.future.push((present, frame));
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::video::Player;
    use alloc::borrow::Cow;

    #[test]
    fn b_frame_reordering_matches_the_ffmpeg_yuv_reference_and_seeks() {
        let movie = Movie::parse(Cow::Borrowed(include_bytes!("fixtures/chart.mp4"))).unwrap();
        assert_eq!((movie.width, movie.height, movie.fps), (96, 64, 6.));
        assert_eq!(movie.duration(), 2.);
        // Reference CRCs of ffmpeg -i chart.mp4 -pix_fmt yuv420p -f rawvideo -
        // split into chunks of 96*64*3/2 bytes, in presentation order.
        let reference = [
            0xa7452881, 0x840d0efe, 0x57d34923, 0x5b8de0fb, 0x941f8b75, 0x8b3cd6c9, 0xd7831153,
            0xb13ea42f, 0x21fb40ec, 0xa68efd3c, 0x8b593cc6, 0x40128489,
        ];
        let cfg = movie.avc.as_ref().unwrap();
        assert_eq!(cfg.keys, [0, 6]);
        assert_ne!(cfg.decode[1], 1);
        let mut cursor = Cursor::new(cfg, 0).unwrap();
        let mut checksums = [0; 12];
        let mut expected = [0; 12];
        for _ in 0..13 {
            if let Some((i, f)) = cursor.advance(&movie, cfg).unwrap() {
                checksums[i] = crc32(&[f.y.as_slice(), f.u.as_slice(), f.v.as_slice()].concat());
                let picture = cfg.picture(f, i).unwrap();
                expected[i] = crc32(&picture.image.encode_png().unwrap());
            }
        }
        assert_eq!(checksums, reference);
        let mut player = Player::new(movie);
        for i in [0, 1, 2, 3, 5, 4, 9, 10, 11, 0, 8, 1, 9, 3] {
            player.seek(player.movie.time(i));
            for _ in 0..6 {
                player.decode().unwrap();
                if !player.pipeline.waiting {
                    break;
                }
            }
            assert!(!player.pipeline.waiting);
            let picture = player.picture.as_ref().unwrap();
            assert_eq!(picture.index, i);
            assert_eq!(crc32(&picture.image.encode_png().unwrap()), expected[i]);
        }
        #[cfg(feature = "system")]
        {
            let mut sys = crate::system::DemoSystem::boxed();
            let path = crate::apps::video::controls::save_frame(sys.as_mut(), &player).unwrap();
            assert_eq!(path, "/home/user/Изображения/Frame-1.png");
            assert_eq!(crc32(&sys.read_file(&path).unwrap()), expected[3]);
        }
    }

    fn full_hd_fragments() -> Movie {
        use crate::apps::video::{Append, MediaSource};
        let mut source = MediaSource::new();
        let input = include_bytes!("fixtures/hd-avc.mp4");
        let Append::Ready(group) = source.append(0, input).unwrap() else {
            panic!("expected the first complete AVC fragment");
        };
        group.0
    }

    #[test]
    fn full_hd_sps_charges_coded_rows_and_limits_reference_frames() {
        let movie = full_hd_fragments();
        assert_eq!((movie.width, movie.height), (1920, 1080));
        let mut info = movie.avc.as_ref().unwrap().info;
        assert_eq!((info.coded_height, info.reference_frames), (1088, 3));
        assert_eq!(charge(&info).unwrap(), 1920 * 1088 * 42 + 1024 * 1024);
        info.reference_frames = 4;
        assert_eq!(charge(&info), Err(Error::Limit));
        info.reference_frames = 1;
        info.coded_height = u32::MAX;
        assert_eq!(charge(&info), Err(Error::Limit));
    }

    #[test]
    #[ignore = "run full_hd_decode tests serially with the shared 96 MiB decoder budget"]
    fn full_hd_decode_avc_fragment_matches_ffmpeg() {
        let movie = full_hd_fragments();
        let cfg = movie.avc.as_ref().unwrap();
        let mut cursor = Cursor::new(cfg, 0).unwrap();
        assert!(Cursor::new(cfg, 0).is_err());
        assert!(cursor.advance(&movie, cfg).unwrap().is_none());
        for (i, expected) in [0x970230b8, 0x174bf5ea].into_iter().enumerate() {
            let (at, f) = cursor.advance(&movie, cfg).unwrap().unwrap();
            assert_eq!(at, i);
            assert_eq!(
                crc32(&[f.y.as_slice(), f.u.as_slice(), f.v.as_slice()].concat()),
                expected
            );
            assert_eq!(cfg.picture(f, i).unwrap().image.dimensions(), (1920, 1080));
        }
        drop(cursor);
        assert!(Cursor::new(cfg, 0).is_ok());
    }

    #[test]
    fn nal_limits_and_limited_or_full_range_conversion() {
        assert!(inspect(&[1, 7], 1).is_err());
        assert!(inspect(&[8, 5, 0x80], 1).is_err());
        assert!(inspect(&[0, 0], 2).is_err());
        assert!(inspect(&[2, 5, 0x80, 2, 5, 0x80], 1).is_err());
        assert_eq!(inspect(&[2, 5, 0x80, 2, 5, 0x02], 1), Ok(true));
        for hd in [true, false] {
            for full in [true, false] {
                let m = Yuv::new(full, hd);
                assert_eq!(
                    m.pixel(if full { 0 } else { 16 }, m.chroma(128, 128)),
                    0xff000000
                );
                assert_eq!(
                    m.pixel(if full { 255 } else { 235 }, m.chroma(128, 128)),
                    0xffffffff
                );
            }
        }
    }
}
