//! Shared AAC and Opus PCM packet cache. Producers publish a whole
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
        Self(
            (0..SLOTS)
                .map(|_| Slot {
                    id: AtomicUsize::new(usize::MAX),
                    samples: Mutex::new(None),
                })
                .collect(),
        )
    }
    pub(super) fn ready(&self, id: usize) -> bool {
        self.0[id % SLOTS].id.load(Ordering::Acquire) == id
    }
    pub(super) fn publish(&self, id: usize, samples: Block) {
        let slot = &self.0[id % SLOTS];
        let mut data = slot.samples.lock();
        let old = data.replace(samples);
        slot.id.store(id, Ordering::Release);
        drop(data);
        drop(old);
    }
    pub(super) fn read(&self, id: usize) -> Option<Block> {
        let slot = &self.0[id % SLOTS];
        let data = slot.samples.try_lock()?;
        if !self.ready(id) {
            return None;
        }
        data.clone()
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
