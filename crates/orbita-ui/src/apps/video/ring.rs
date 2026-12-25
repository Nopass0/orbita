//! Shared AAC, MPEG Layer III, FLAC and Opus PCM packet cache. Producers publish a whole
//! immutable packet and tag it atomically. The audio thread only tries a
//! lock when crossing a packet boundary. It never waits for the producer.
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};
use spin::Mutex;

const SLOTS: usize = 128;
pub(super) type Frame = [i16; 2];
pub(super) type Block = Arc<Vec<Frame>>;

struct Slot {
    id: AtomicUsize,
    samples: Mutex<Option<Block>>,
}

pub(super) struct Ring(Vec<Slot>);
impl Ring {
    pub(super) fn new() -> Self {
        Self::bounded(1024)
    }

    /// Keep decoded blocks below 2 MiB even for 16K-sample FLAC frames.
    pub(super) fn bounded(block: usize) -> Self {
        let count = (524_288 / block.max(1).next_power_of_two()).clamp(16, SLOTS);
        Self(
            (0..count)
                .map(|_| Slot {
                    id: AtomicUsize::new(usize::MAX),
                    samples: Mutex::new(None),
                })
                .collect(),
        )
    }
    pub(super) fn capacity(&self) -> usize {
        self.0.len()
    }

    /// At least an eighth of a second before starting. Keep up to
    /// three quarters of a second ahead in fixed-size packet formats.
    pub(super) fn request(
        &self,
        seconds: f64,
        rate: u64,
        unit: usize,
        skip: usize,
        silence: usize,
        frames: usize,
    ) -> (Option<usize>, bool) {
        let frame = (seconds * rate as f64) as usize;
        let begin = frame.saturating_sub(silence).saturating_add(skip);
        if begin >= frames {
            return (None, false);
        }
        let first = begin / unit;
        let target = (rate as usize * 3 / 4).div_ceil(unit);
        let last = (first + target).min(frames.div_ceil(unit));
        for id in first..last {
            if !self.ready(id) {
                let ahead = (id * unit).saturating_sub(begin);
                return (Some(id), ahead < rate as usize / 8);
            }
        }
        (None, false)
    }

    pub(super) fn ready(&self, id: usize) -> bool {
        self.0[id & (self.capacity() - 1)]
            .id
            .load(Ordering::Acquire)
            == id
    }
    pub(super) fn publish(&self, id: usize, samples: Block) {
        let slot = &self.0[id & (self.capacity() - 1)];
        let mut data = slot.samples.lock();
        let old = data.replace(samples);
        slot.id.store(id, Ordering::Release);
        drop(data);
        drop(old);
    }
    pub(super) fn read(&self, id: usize) -> Option<Block> {
        let slot = &self.0[id & (self.capacity() - 1)];
        let data = slot.samples.try_lock()?;
        if !self.ready(id) {
            return None;
        }
        data.clone()
    }
}

#[derive(Clone)]
pub(super) struct Reader {
    slots: Arc<Ring>,
    unit: usize,
    skip: usize,
    silence: usize,
    frames: usize,
    current: Option<(usize, Block)>,
}

impl PartialEq for Reader {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slots, &other.slots)
    }
}

impl Reader {
    pub(super) fn new(
        slots: Arc<Ring>,
        unit: usize,
        skip: usize,
        silence: usize,
        frames: usize,
    ) -> Self {
        Self {
            slots,
            unit,
            skip,
            silence,
            frames,
            current: None,
        }
    }

    /// A packet is pinned until playback crosses its last sample. No
    /// allocation, codec call, filesystem access or blocking lock occurs
    /// in this method. Interpolate across packet boundaries at other rates.
    pub(super) fn pair(&mut self, frame: usize) -> [Frame; 2] {
        if frame < self.silence {
            return [[0; 2]; 2];
        }
        let offset = frame - self.silence + self.skip;
        let id = offset / self.unit;
        let i = offset % self.unit;
        if self.current.as_ref().is_none_or(|(n, _)| *n != id) {
            self.current = self.slots.read(id).map(|block| (id, block));
        }
        let Some((_, data)) = &self.current else {
            return [[0; 2]; 2];
        };
        let a = data[i];
        let b = if offset + 1 >= self.frames {
            a
        } else if i + 1 < self.unit {
            data[i + 1]
        } else {
            self.slots.read(id + 1).map_or(a, |next| next[0])
        };
        [a, b]
    }
}

/// A prevalidated stream of variable-duration PCM packets. A track
/// supplies its compressed stream's offsets without copying the index.
pub(super) trait PacketTrack {
    fn ring(&self) -> &Ring;
    fn end(&self) -> usize;
    fn packet(&self, offset: usize) -> (usize, usize);
    fn offset(&self, frame: usize) -> Option<usize> {
        Some(frame)
    }
}

pub(super) struct Variable<T> {
    track: Arc<T>,
    current: Option<(usize, usize, Block)>,
}

impl<T> Clone for Variable<T> {
    fn clone(&self) -> Self {
        Self {
            track: self.track.clone(),
            current: self.current.clone(),
        }
    }
}

impl<T> PartialEq for Variable<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.track, &other.track)
    }
}

impl<T: PacketTrack> Variable<T> {
    pub(super) fn new(track: Arc<T>) -> Self {
        Self {
            track,
            current: None,
        }
    }

    pub(super) fn pair(&mut self, frame: usize) -> [Frame; 2] {
        let Some(offset) = self.track.offset(frame) else {
            return [[0; 2]; 2];
        };
        if self
            .current
            .as_ref()
            .is_none_or(|(_, start, data)| offset < *start || offset - *start >= data.len())
        {
            let (id, start) = self.track.packet(offset);
            self.current = self.track.ring().read(id).map(|pcm| (id, start, pcm));
        }
        let Some((id, start, data)) = &self.current else {
            return [[0; 2]; 2];
        };
        let i = offset - *start;
        let Some(&a) = data.get(i) else {
            return [[0; 2]; 2];
        };
        let b = if offset + 1 >= self.track.end() {
            a
        } else if i + 1 < data.len() {
            data[i + 1]
        } else {
            self.track.ring().read(*id + 1).map_or(a, |next| next[0])
        };
        [a, b]
    }
}

#[test]
fn only_the_current_tag_is_visible_and_pinned_blocks_survive_reuse() {
    let ring = Ring::new();
    assert!(ring.read(3).is_none());
    ring.publish(3, Arc::new(alloc::vec![[1, 2]]));
    let held = ring.read(3).unwrap();
    let lock = ring.0[3].samples.lock();
    assert!(ring.read(3).is_none());
    drop(lock);
    ring.publish(SLOTS + 3, Arc::new(alloc::vec![[5, 6]]));
    assert!(ring.read(3).is_none());
    assert!(!ring.ready(3));
    assert_eq!(held[0], [1, 2]);
    assert_eq!(ring.read(SLOTS + 3).unwrap()[0], [5, 6]);
}
