//! Playback of bundled, independently compressed indexed frames.

use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};
use core::ops::Range;
use miniz_oxide::inflate::{core::{decompress, inflate_flags, DecompressorOxide}, TINFLStatus};

use super::Wallpaper;
use crate::gfx::bitmap::BitmapWallpaper;

const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_WIDTH: usize = 480;
const MAX_HEIGHT: usize = 270;
const MAX_FRAMES: usize = 150;
const HEADER: usize = 12;
const PALETTE_LEN: usize = 256 * 3;

/// Metadata and byte ranges into the immutable bundled asset.
struct Clip<'a> {
    bytes: &'a [u8],
    palette: [u32; 256],
    width: usize,
    height: usize,
    frame_ms: u16,
    frames: Vec<Range<usize>>,
}

impl<'a> Clip<'a> {
    /// Parses bounded OWP1 framing and returns `None` for any invalid range.
    /// Compressed data is checked only when the selected frame is decoded.
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > MAX_FILE_BYTES || !bytes.starts_with(b"OWP1") {
            return None;
        }
        let h = bytes.get(4..HEADER)?;
        let field = |i| u16::from_le_bytes([h[i], h[i + 1]]);
        let (width, height, frames, frame_ms) =
            (usize::from(field(0)), usize::from(field(2)), usize::from(field(4)), field(6));
        if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height)
            || !(1..=MAX_FRAMES).contains(&frames) || !(80..=250).contains(&frame_ms) {
            return None;
        }
        let mut palette = [0u32; 256];
        for (out, rgb) in palette.iter_mut().zip(bytes.get(HEADER..HEADER + PALETTE_LEN)?.chunks_exact(3)) {
            *out = 0xff00_0000 | (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2]);
        }
        let mut ranges = Vec::with_capacity(frames);
        let mut next = HEADER + PALETTE_LEN;
        for _ in 0..frames {
            let start = next.checked_add(4)?;
            let len = u32::from_le_bytes(bytes.get(next..start)?.try_into().ok()?) as usize;
            next = start.checked_add(len)?;
            if len == 0 || next > bytes.len() {
                return None;
            }
            ranges.push(start..next);
        }
        (next == bytes.len()).then_some(Self { bytes, palette, width, height, frame_ms, frames: ranges })
    }

    /// Converts monotonic elapsed seconds into a looping index. A paused
    /// caller or unsuitable clock presents the first frame.
    fn frame_at(&self, elapsed: f64, playing: bool) -> usize {
        if !playing || !elapsed.is_finite() || elapsed <= 0.0 {
            return 0;
        }
        ((elapsed * 1000.0 / f64::from(self.frame_ms)) as u64 % self.frames.len() as u64) as usize
    }

    /// Inflates one frame into exactly one palette index per source pixel.
    /// Validates status, input consumption, and exact output length.
    fn decode(&self, index: usize) -> Option<BitmapWallpaper> {
        let payload = self.bytes.get(self.frames.get(index)?.clone())?;
        let mut indices = vec![0; self.width * self.height];
        let mut state = Box::<DecompressorOxide>::default();
        let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
            | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        let (result, used, written) = decompress(&mut state, payload, &mut indices, 0, flags);
        if result != TINFLStatus::Done || used != payload.len() || written != indices.len() {
            return None;
        }
        let pixels = indices.iter().map(|&index| self.palette[usize::from(index)]).collect();
        Some(BitmapWallpaper::live_frame(self.width, self.height, pixels))
    }
}

/// Holds one selected asset and at most one decoded frame. Moving from
/// one option to another drops its pixels rather than retaining an atlas.
#[derive(Default)]
pub(super) struct Player {
    choice: Option<Wallpaper>,
    clip: Option<Clip<'static>>,
    started: f64,
    cached: Option<(usize, Arc<BitmapWallpaper>)>,
}

impl Player {
    /// Returns pixels and their cache identity, decoding only when the frame
    /// index changes. Passing `None` for a static wallpaper drops playback.
    pub(super) fn get(&mut self, choice: Wallpaper, time: f64, playing: bool) -> Option<(usize, Arc<BitmapWallpaper>)> {
        if self.choice != Some(choice) {
            self.choice = Some(choice);
            self.clip = choice.live_bytes().and_then(Clip::parse);
            self.started = if time.is_finite() { time } else { 0.0 };
            self.cached = None;
        }
        let clip = self.clip.as_ref()?;
        let frame = clip.frame_at(time - self.started, playing);
        if self.cached.as_ref().is_none_or(|(index,_)| *index != frame) {
            let image = match clip.decode(frame) {
                Some(image) => image,
                None => {
                    self.clip = None;
                    self.cached = None;
                    return None;
                }
            };
            self.cached = Some((frame, Arc::new(image)));
        }
        self.cached.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    /// Builds the smallest independently compressed two-frame sample.
    fn clip() -> Vec<u8> {
        let mut b = b"OWP1".to_vec();
        for n in [2u16, 1, 2, 100] {
            b.extend_from_slice(&n.to_le_bytes());
        }
        b.resize(HEADER + PALETTE_LEN, 0);
        b[HEADER + 3] = 255;
        for f in [[0,1],[1,0]] {
            let f = compress_to_vec_zlib(&f, 4);
            b.extend_from_slice(&(f.len() as u32).to_le_bytes());
            b.extend(f);
        }
        b
    }

    #[test]
    fn validates_and_loops_bounded_frames() {
        let mut bytes = clip();
        let c = Clip::parse(&bytes).unwrap();
        assert_eq!(c.frame_at(0.15, true), 1);
        assert_eq!(c.frame_at(0.25, true), 0);
        assert_eq!(c.frame_at(0.15, false), 0);
        assert_eq!(c.frame_at(f64::NAN, true), 0);
        assert_eq!(c.decode(0).unwrap().dimensions(), (2,1));
        assert!(c.decode(2).is_none());
        assert!(Clip::parse(&bytes[..bytes.len() - 1]).is_none());
        let end = bytes.len() - 1;
        bytes[end] ^= 0xff;
        assert!(Clip::parse(&bytes).unwrap().decode(1).is_none());
        bytes[4] = 0xff;
        bytes[5] = 0xff;
        assert!(Clip::parse(&bytes).is_none());
    }

    #[test]
    fn session_keeps_the_live_option_without_shifting_static_options() {
        use crate::{Desktop, system::DemoSystem};
        let mut d = Desktop::new(DemoSystem::boxed());
        d.settings.wallpaper = Wallpaper::LiveWillow;
        let saved = d.save_session();
        let mut restored = Desktop::new(DemoSystem::boxed());
        restored.restore_session(&saved);
        assert_eq!(restored.settings.wallpaper, Wallpaper::LiveWillow);
        assert_eq!(Wallpaper::from_index(7), Wallpaper::Alpine);
        assert_eq!(Wallpaper::from_index(8), Wallpaper::Rainforest);
        assert_eq!(Wallpaper::from_index(9), Wallpaper::LiveMeadow);
    }

    #[test]
    fn all_bundles_decode_every_frame_and_change_pixels() {
        for variant in [Wallpaper::LiveMeadow, Wallpaper::LiveCastle, Wallpaper::LiveWheat, Wallpaper::LiveWillow] {
            let clip = Clip::parse(variant.live_bytes().unwrap()).unwrap();
            let mut different = 0;
            let mut previous = alloc::vec![0; 32 * 18];
            let mut sampled = alloc::vec![0; 32 * 18];
            for i in 0..clip.frames.len() {
                let bitmap = clip.decode(i).unwrap();
                assert!(bitmap.is_motion());
                bitmap.fill_cover(&mut sampled, 32, 18);
                if i > 0 && sampled != previous {
                    different += 1;
                }
                core::mem::swap(&mut sampled, &mut previous);
            }
            assert!(different >= 3, "a bundled animation must change visible pixels");
        }
    }

    #[test]
    fn keeps_one_frame_then_pauses_to_first_frame() {
        let mut p = Player::default();
        let choice = Wallpaper::LiveMeadow;
        let (first,a) = p.get(choice, 20.0, true).unwrap();
        let (_,b) = p.get(choice, 20.01, true).unwrap();
        assert_eq!(first,0);
        assert!(Arc::ptr_eq(&a,&b));
        let one_and_half = f64::from(p.clip.as_ref().unwrap().frame_ms) * 0.0015;
        let (second,c) = p.get(choice, 20.0 + one_and_half, true).unwrap();
        assert_eq!(second,1);
        assert!(!Arc::ptr_eq(&a,&c));
        assert_eq!(p.get(choice, 23.0, false).unwrap().0,0);
        assert!(p.get(Wallpaper::Alpine, 24.0, true).is_none());
    }
}
