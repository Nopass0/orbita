//! AAC-LC elementary stream playback. The GUI and mixer only inspect a
//! bounded ring of ready PCM packets. Decode and preroll run in the same
//! offloaded jobs as video. A seek changes indices, never the input bytes.
use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};
use core::{
    ops::Range,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use ruaac::{AacDecoder, AudioSpecificConfig, SbrSignal};
use spin::Mutex;

const UNIT: usize = 1024;
const SLOTS: usize = 128;
const BATCH: usize = 8;
type Frame = [i16; 2];
type Block = Arc<Vec<Frame>>;

struct Slot {
    id: AtomicUsize,
    samples: Mutex<Option<Block>>,
}

/// Validated sample ranges and immutable decoder configuration for one
/// movie. An embedded, silent video never allocates decoded audio blocks.
pub(super) struct Track {
    config: AudioSpecificConfig,
    units: Vec<Range<usize>>,
    slots: Vec<Slot>,
    failed: AtomicBool,
    pub(super) rate: u64,
    pub(super) skip: usize,
    pub(super) silence: usize,
    pub(super) frames: usize,
}

impl Track {
    pub(super) fn new(
        config: AudioSpecificConfig,
        units: Vec<Range<usize>>,
        skip: usize,
        silence: usize,
        frames: usize,
    ) -> Option<Self> {
        if config.object_type() != 2
            || !matches!(config.channels(), 1 | 2)
            || matches!(config.sbr(), SbrSignal::Present { .. })
            || !(8000..=96000).contains(&config.sample_rate())
            || config.frame_length() != UNIT
            || frames <= skip
            || units.is_empty()
            || frames > units.len().checked_mul(UNIT)?
            || units.iter().any(|r| r.is_empty() || r.len() > 8192)
        {
            return None;
        }
        let slots = (0..SLOTS)
            .map(|_| Slot {
                id: AtomicUsize::new(usize::MAX),
                samples: Mutex::new(None),
            })
            .collect();
        Some(Self {
            rate: u64::from(config.sample_rate()),
            config,
            units,
            slots,
            skip,
            silence,
            frames,
            failed: AtomicBool::new(false),
        })
    }

    pub(super) fn playable(&self) -> bool {
        !self.failed.load(Ordering::Acquire)
    }

    /// First missing unit, and whether the presentation clock should
    /// pause for priming. With the target buffer full, no job is sent.
    pub(super) fn request(&self, seconds: f64) -> (Option<usize>, bool) {
        if !self.playable() {
            return (None, false);
        }
        let frame = (seconds * self.rate as f64) as usize;
        let begin = frame.saturating_sub(self.silence) + self.skip;
        if begin >= self.frames {
            return (None, false);
        }
        let first = begin / UNIT;
        let target = (self.rate as usize * 3 / 4).div_ceil(UNIT);
        let last = (first + target).min(self.units.len());
        for id in first..last {
            if self.slots[id % SLOTS].id.load(Ordering::Acquire) != id {
                let ahead = (id * UNIT).saturating_sub(begin);
                return (Some(id), ahead < self.rate as usize / 8);
            }
        }
        (None, false)
    }

    fn publish(&self, id: usize, samples: Block) {
        let slot = &self.slots[id % SLOTS];
        let mut data = slot.samples.lock();
        let old = data.replace(samples);
        slot.id.store(id, Ordering::Release);
        drop(data);
        drop(old);
    }

    fn read(&self, id: usize) -> Option<Block> {
        let slot = &self.slots[id % SLOTS];
        // The mixer never waits for the decoder. Tags protect against
        // reusing a stale ring slot after a large forward or reverse seek.
        let data = slot.samples.try_lock()?;
        if slot.id.load(Ordering::Acquire) != id {
            return None;
        }
        data.clone()
    }
}

/// Owned only by a single worker or its reply ticket.
pub(super) struct Producer {
    decoder: AacDecoder,
    planar: Vec<f32>,
    next: usize,
}

impl Producer {
    pub(super) fn advance(
        cursor: &mut Option<Box<Self>>,
        track: &Track,
        bytes: &[u8],
        first: usize,
    ) {
        if !track.playable() || first >= track.units.len() {
            return;
        }
        if Self::batch(cursor, track, bytes, first).is_none() {
            // A broken soundtrack must not prevent independent video.
            track.failed.store(true, Ordering::Release);
            *cursor = None;
        }
    }

    fn batch(
        cursor: &mut Option<Box<Self>>,
        track: &Track,
        bytes: &[u8],
        first: usize,
    ) -> Option<()> {
        if cursor.is_none() {
            let decoder = AacDecoder::new(&track.config).ok()?;
            *cursor = Some(Box::new(Self {
                decoder,
                planar: vec![0.; UNIT * track.config.channels()],
                next: 0,
            }));
        }
        let state = cursor.as_mut()?;
        if state.next != first {
            state.decoder.reset();
            state.next = first.saturating_sub(state.decoder.seek_preroll());
        }
        let right = (track.config.channels() - 1) * UNIT;
        while state.next < (first + BATCH).min(track.units.len()) {
            let index = state.next;
            let packet = bytes.get(track.units[index].clone())?;
            let info = state.decoder.decode(packet, &mut state.planar).ok()?;
            if info.samples != UNIT {
                return None;
            }
            state.next += 1;
            if index < first {
                continue;
            }
            let mut stereo = Vec::with_capacity(UNIT);
            // Rust float-to-integer conversions saturate, including PCM
            // peaks outside the AAC nominal range of [-1, 1].
            let sample = |i: usize| (state.planar[i] * 32768.) as i16;
            for i in 0..UNIT {
                stereo.push([sample(i), sample(right + i)]);
            }
            track.publish(index, Arc::new(stereo));
        }
        Some(())
    }
}

#[derive(Clone)]
pub(super) struct Reader {
    track: Arc<Track>,
    current: Option<(usize, Block)>,
}

impl PartialEq for Reader {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.track, &other.track)
    }
}

impl Reader {
    pub(super) fn new(track: Arc<Track>) -> Self {
        Self {
            track,
            current: None,
        }
    }

    /// A packet is pinned until playback crosses its last sample. No
    /// allocation, codec call, filesystem access or blocking lock occurs
    /// in this method. Interpolate across packet boundaries at other rates.
    pub(super) fn pair(&mut self, frame: usize) -> [Frame; 2] {
        if frame < self.track.silence {
            return [[0; 2]; 2];
        }
        let offset = frame - self.track.silence + self.track.skip;
        let id = offset / UNIT;
        let i = offset % UNIT;
        if self.current.as_ref().is_none_or(|(n, _)| *n != id) {
            self.current = self.track.read(id).map(|block| (id, block));
        }
        let Some((_, data)) = &self.current else {
            return [[0; 2]; 2];
        };
        let a = data[i];
        let b = if offset + 1 >= self.track.frames {
            a
        } else if i + 1 < UNIT {
            data[i + 1]
        } else {
            self.track.read(id + 1).map_or(a, |next| next[0])
        };
        [a, b]
    }
}
