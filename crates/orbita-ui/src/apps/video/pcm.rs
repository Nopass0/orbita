//! The mixer reads the in-memory AVI payload directly. The per-playback
//! cursor contains neither a second copy of the movie nor decoded samples.
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::{fmt, ops::Range};

type Data = Arc<Cow<'static, [u8]>>;
const RATE: u64 = 48_000;
const PRECISION: u64 = RATE * 4;

#[derive(Debug, PartialEq)]
struct Block {
    offset: usize,
    first: usize,
    end: usize,
}

#[derive(Debug, PartialEq)]
pub(super) struct Pcm {
    stream: [u8; 2],
    rate: u64,
    stride: usize,
    blocks: Vec<Block>,
    frames: usize,
}

impl Pcm {
    pub(super) fn new(stream: [u8; 2], fmt: &[u8]) -> Option<Self> {
        if fmt.len() < 16 || fmt[..2] != [1, 0] || fmt[14..16] != [16, 0] {
            return None;
        }
        let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
        let rate = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
        let bps = u32::from_le_bytes(fmt[8..12].try_into().ok()?);
        let stride = u16::from_le_bytes([fmt[12], fmt[13]]);
        if !matches!(channels, 1 | 2)
            || !(8000..=96000).contains(&rate)
            || stride != channels * 2
            || bps != rate * u32::from(stride)
        {
            return None;
        }
        Some(Self {
            stream,
            rate: u64::from(rate),
            stride: usize::from(stride),
            blocks: Vec::new(),
            frames: 0,
        })
    }

    pub(super) fn push(&mut self, tag: [u8; 4], bytes: Range<usize>) -> bool {
        if tag[..2] != self.stream || &tag[2..] != b"wb" || bytes.is_empty() {
            return true;
        }
        if !bytes.len().is_multiple_of(self.stride) || self.blocks.len() >= 8192 {
            return false;
        }
        let first = self.frames;
        self.frames += bytes.len() / self.stride;
        self.blocks.push(Block {
            offset: bytes.start,
            first,
            end: self.frames,
        });
        true
    }

    pub(super) fn ready(&self) -> bool {
        self.frames > 0
    }
}

/// A seekable AVI audio cursor for the desktop mixer. Construction validates
/// all packet offsets. Clones share the same immutable compressed movie.
#[derive(Clone, PartialEq)]
pub struct AudioTrack {
    pcm: Arc<Pcm>,
    bytes: Data,
    block: usize,
    phase: u64,
    end: u64,
    step: u64,
}

impl fmt::Debug for AudioTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioTrack")
            .field("rate", &self.pcm.rate)
            .field("frames", &self.pcm.frames)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl AudioTrack {
    pub(super) fn new(pcm: Arc<Pcm>, bytes: Data, position: f64, end: f64, speed: f64) -> Self {
        // Playback speeds are exact multiples of 1/4. The phase accumulator
        // avoids cumulative rounding drift, including at 44.1 kHz.
        let scale = PRECISION * pcm.rate;
        let phase = (position * scale as f64) as u64;
        let end = ((end * scale as f64) as u64).min(pcm.frames as u64 * PRECISION);
        let step = (speed * 4.) as u64 * pcm.rate;
        let block = pcm
            .blocks
            .partition_point(|b| b.end as u64 * PRECISION <= phase);
        Self {
            pcm,
            bytes,
            phase,
            block,
            end,
            step,
        }
    }

    /// Produce one signed stereo sample at 48 kHz without allocating,
    /// opening a file or decoding any JPEG data. None ends playback.
    pub fn next_sample(&mut self) -> Option<[i16; 2]> {
        if self.phase >= self.end {
            return None;
        }
        let frame = (self.phase / PRECISION) as usize;
        let frac = (self.phase % PRECISION) as i64;
        self.phase += self.step;
        let pcm = &self.pcm;
        while pcm.blocks.get(self.block)?.end <= frame {
            self.block += 1;
        }
        let block = &pcm.blocks[self.block];
        let a = block.offset + (frame - block.first) * pcm.stride;
        let b = if frame + 1 < block.end {
            a + pcm.stride
        } else {
            pcm.blocks.get(self.block + 1).map_or(a, |next| next.offset)
        };
        let read = |i: usize| i64::from(i16::from_le_bytes([self.bytes[i], self.bytes[i + 1]]));
        let mix = |ch| {
            let sample = read(a + ch);
            (sample + (read(b + ch) - sample) * frac / PRECISION as i64) as i16
        };
        Some([mix(0), mix(pcm.stride - 2)])
    }
}

#[cfg(test)]
impl AudioTrack {
    pub(crate) fn test_track() -> Self {
        let bytes = 1024i16.to_le_bytes().repeat(256);
        let mut pcm = Pcm::new(
            *b"01",
            &[1, 0, 1, 0, 128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0],
        )
        .unwrap();
        assert!(pcm.push(*b"01wb", 0..bytes.len()));
        Self::new(Arc::new(pcm), Arc::new(Cow::Owned(bytes)), 0., 1., 1.)
    }
}
