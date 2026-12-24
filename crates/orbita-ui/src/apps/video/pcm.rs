//! The mixer reads immutable AVI/MOV PCM bytes directly or pins one
//! of the worker's ready AAC or Opus blocks. All formats share a phase clock.
mod stretch;
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::{
    fmt,
    ops::Range,
    sync::atomic::{AtomicU8, Ordering},
};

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
        Self::linear(stream, rate, channels)
    }

    pub(super) fn linear(stream: [u8; 2], rate: u32, channels: u16) -> Option<Self> {
        if !(8000..=96000).contains(&rate) || !matches!(channels, 1 | 2) {
            return None;
        }
        Some(Self {
            stream,
            rate: u64::from(rate),
            stride: usize::from(channels) * 2,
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

#[derive(Clone)]
pub(super) enum Sound {
    Pcm(Arc<Pcm>),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Aac(Arc<super::aac::Track>),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Opus(Arc<super::opus::Track>),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Mp3(Arc<super::mp3::Track>),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Flac(Arc<super::flac::Track>),
}

impl Sound {
    pub(super) fn format(&self) -> (u64, usize, usize) {
        match self {
            Self::Pcm(p) => (p.rate, p.stride / 2, p.frames),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Self::Aac(t) => (t.rate, t.channels(), t.frames - t.skip + t.silence),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Self::Flac(t) => t.format(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Self::Mp3(t) => t.format(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Self::Opus(t) => (RATE, t.channels, t.frames()),
        }
    }
}

#[derive(Clone, PartialEq)]
enum Samples {
    Linear {
        pcm: Arc<Pcm>,
        bytes: Data,
        block: usize,
    },
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Fixed(super::ring::Reader),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Opus(super::opus::Reader),
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    Flac(super::flac::Reader),
}

// Browser surfaces can disappear during a navigation or while background
// work is in progress. Only their owning UI object has a live binding.
// Dropping it revokes a pending request and a currently mixed track alike.
const STOPPED: u8 = 255;

#[derive(Clone)]
struct Gate(Arc<AtomicU8>);

impl PartialEq for Gate {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub(super) struct Binding(Gate);

impl Binding {
    pub(super) fn volume(&self, value: u8) {
        let _ = self
            .0
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                (old != STOPPED).then_some(value.min(100))
            });
    }
    pub(super) fn owns(&self, track: &AudioTrack) -> bool {
        self.live() && track.gate.as_ref() == Some(&self.0)
    }
    pub(super) fn live(&self) -> bool {
        self.0.0.load(Ordering::Acquire) != STOPPED
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        self.0.0.store(STOPPED, Ordering::Release);
    }
}

/// Seekable producer of 48 kHz stereo for the desktop mixer. Clones
/// share the immutable movie data or its bounded playback cache.
#[derive(Clone, PartialEq)]
pub struct AudioTrack {
    samples: Samples,
    gate: Option<Gate>,
    phase: u64,
    end: u64,
    step: u64,
    stretch: Option<stretch::Stretch>,
}

impl fmt::Debug for AudioTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioTrack")
            .field("phase", &self.phase)
            .field("end", &self.end)
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

impl AudioTrack {
    #[cfg(test)]
    pub(super) fn new(pcm: Arc<Pcm>, bytes: Data, position: f64, end: f64, speed: f64) -> Self {
        Self::from_sound(Sound::Pcm(pcm), bytes, position, end, speed, false)
    }

    pub(super) fn from_sound(
        sound: Sound,
        bytes: Data,
        position: f64,
        end: f64,
        speed: f64,
        preserve_pitch: bool,
    ) -> Self {
        let (rate, _, frames) = sound.format();
        // Playback speeds are exact multiples of 1/4. The phase accumulator
        // avoids cumulative rounding drift, including at 44.1 kHz.
        let scale = PRECISION * rate;
        let phase = (position * scale as f64) as u64;
        let end = ((end * scale as f64) as u64).min(frames as u64 * PRECISION);
        let step = (speed * 4.) as u64 * rate;
        let samples = match sound {
            Sound::Pcm(pcm) => {
                let block = pcm
                    .blocks
                    .partition_point(|b| b.end as u64 * PRECISION <= phase);
                Samples::Linear { pcm, bytes, block }
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Sound::Aac(track) => Samples::Fixed(track.reader()),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Sound::Flac(track) => Samples::Flac(super::flac::Reader::new(track)),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Sound::Mp3(track) => Samples::Fixed(track.reader()),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Sound::Opus(track) => Samples::Opus(super::opus::Reader::new(track)),
        };
        Self {
            samples,
            gate: None,
            phase,
            end,
            step,
            stretch: if preserve_pitch {
                stretch::Stretch::new(phase, end, 4 * rate, step)
            } else {
                None
            },
        }
    }

    pub(super) fn attach(&mut self, percent: u8) -> Binding {
        let gate = Gate(Arc::new(AtomicU8::new(percent.min(100))));
        self.gate = Some(gate.clone());
        Binding(gate)
    }

    pub(crate) fn from_browser(&self) -> bool {
        self.gate.is_some()
    }
    pub(crate) fn live(&self) -> bool {
        self.gate
            .as_ref()
            .is_none_or(|g| g.0.load(Ordering::Acquire) != STOPPED)
    }
    pub(crate) fn disconnect(&self) {
        if let Some(gate) = &self.gate {
            gate.0.store(STOPPED, Ordering::Release);
        }
    }

    /// On a disposable visualization cursor sample every fourth output
    /// frame. The actual mixer cursor is never passed to this operation.
    pub(super) fn coarsen(&mut self) {
        self.stretch = None;
        self.step *= 4;
    }

    /// Produce one signed stereo sample at 48 kHz without allocating,
    /// opening a file or decoding any JPEG data. None ends playback.
    pub fn next_sample(&mut self) -> Option<[i16; 2]> {
        let level = self
            .gate
            .as_ref()
            .map_or(100, |g| g.0.load(Ordering::Acquire));
        if level == STOPPED || self.phase >= self.end {
            return None;
        }
        let phase = self.phase;
        self.phase += self.step;
        let frame = if let Some(stretch) = &mut self.stretch {
            stretch.next(&mut self.samples, phase, self.end, self.step)?
        } else {
            self.samples.sample(phase)?
        };
        Some(if level == 100 {
            frame
        } else {
            frame.map(|value| (i32::from(value) * i32::from(level) / 100) as i16)
        })
    }
}

impl Samples {
    fn sample(&mut self, phase: u64) -> Option<[i16; 2]> {
        let frame = (phase / PRECISION) as usize;
        let frac = (phase % PRECISION) as i64;
        let [a, b] = match self {
            Samples::Linear { pcm, bytes, block } => {
                // An overlap search may rewind across an AVI chunk. The
                // ordinary sequential read still advances a cached index.
                if pcm.blocks.get(*block)?.first > frame {
                    *block = pcm.blocks.partition_point(|b| b.end <= frame);
                }
                while pcm.blocks.get(*block)?.end <= frame {
                    *block += 1;
                }
                let entry = &pcm.blocks[*block];
                let a = entry.offset + (frame - entry.first) * pcm.stride;
                let b = if frame + 1 < entry.end {
                    a + pcm.stride
                } else {
                    pcm.blocks.get(*block + 1).map_or(a, |next| next.offset)
                };
                let read = |i: usize| i16::from_le_bytes([bytes[i], bytes[i + 1]]);
                let pair = |offset| [read(offset), read(offset + pcm.stride - 2)];
                [pair(a), pair(b)]
            }
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Samples::Fixed(reader) => reader.pair(frame),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Samples::Flac(reader) => reader.pair(frame),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            Samples::Opus(reader) => reader.pair(frame),
        };
        let mix = |ch: usize| {
            let sample = i64::from(a[ch]);
            (sample + (i64::from(b[ch]) - sample) * frac / PRECISION as i64) as i16
        };
        Some([mix(0), mix(1)])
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
