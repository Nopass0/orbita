//! Each backing store has its own family-wide budget. Allocation still
//! requires the live, stopped owner's authority before trying either pool.
#[cfg(all(
    feature = "source-outcome",
    feature = "source-tools",
    not(feature = "tools")
))]
use super::Store;
use super::{BLOCK_PAGES, Chunk, FileBlock, FrameRefusal, MAX, PAGE, Pool, Result, SIZE};
use alloc::{boxed::Box, rc::Rc, vec::Vec};
use core::cell::Cell;

// Match the desktop's minimum free heap for optional data. One allocation
// also leaves room for its bookkeeping and any split-page descriptors.
const HEADROOM: usize = 192 << 20;
const COST: usize = SIZE + PAGE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) peaks: [u16; 2],
    // Closed order shared with scripts/desktop_failure.py.
    pub(crate) counts: [u16; 9],
}

#[repr(usize)]
enum Event {
    PhysicalLimit,
    ReservedFrames,
    ShortBatch,
    HeapLimit,
    HeapReserve,
    HeapAllocation,
    MissingOwner,
    SplitHeap,
    #[cfg(all(
        feature = "source-outcome",
        feature = "source-tools",
        not(feature = "tools")
    ))]
    Other,
}

impl Sample {
    fn observe_peaks(&mut self, peaks: [u16; 2]) {
        for (peak, n) in self.peaks.iter_mut().zip(peaks) {
            *peak = (*peak).max(n);
        }
    }

    fn note(&mut self, event: Event) {
        let n = &mut self.counts[event as usize];
        *n = n.saturating_add(1);
    }

    #[cfg(all(
        feature = "source-outcome",
        feature = "source-tools",
        not(feature = "tools")
    ))]
    pub(crate) fn merge(&mut self, other: Self) {
        self.observe_peaks(other.peaks);
        for (count, n) in self.counts.iter_mut().zip(other.counts) {
            *count = count.saturating_add(n);
        }
    }
}

impl Pool {
    fn note(&self, event: Event) {
        let mut sample = self.sample.get();
        sample.observe_peaks([self.live.get() as u16, self.heap.get() as u16]);
        sample.note(event);
        self.sample.set(sample);
    }

    fn free(&self) -> usize {
        #[cfg(test)]
        if let Some((_, free)) = self.test_heap {
            return free;
        }
        #[cfg(not(feature = "tools"))]
        return crate::kernel::services().map_or(0, |s| (s.free_heap)());
        #[cfg(feature = "tools")]
        0
    }

    fn attach(&self, pages: Box<dyn FileBlock>, live: &Rc<Cell<usize>>) -> Rc<Chunk> {
        live.set(live.get() + 1);
        let mut sample = self.sample.get();
        sample.observe_peaks([self.live.get() as u16, self.heap.get() as u16]);
        self.sample.set(sample);
        Rc::new(Chunk {
            pages,
            live: live.clone(),
        })
    }

    pub(super) fn take(&self) -> Result<Rc<Chunk>> {
        // A missing owner is never permission to fall back to the heap.
        let Some(allocate) = self.allocator() else {
            self.note(Event::MissingOwner);
            return Err(12);
        };
        let direct = MAX / SIZE;
        let heap = MAX / SIZE;
        #[cfg(test)]
        let direct = self.limit.unwrap_or(direct).min(direct);
        #[cfg(test)]
        let heap = self.test_heap.map_or(0, |(n, _)| n.min(heap));
        if self.live.get() >= direct {
            self.note(Event::PhysicalLimit);
        } else {
            match allocate() {
                Ok(pages) => return Ok(self.attach(pages, &self.live)),
                Err(FrameRefusal::Reserve) => self.note(Event::ReservedFrames),
                Err(FrameRefusal::Short) => self.note(Event::ShortBatch),
            }
        }

        if self.heap.get() >= heap {
            self.note(Event::HeapLimit);
            return Err(12);
        }
        if self.free() < HEADROOM + COST {
            self.note(Event::HeapReserve);
            return Err(12);
        }
        let Some(pages) = HeapBlock::new(zeroed) else {
            self.note(Event::HeapAllocation);
            return Err(12);
        };
        // A different kernel allocation could have intervened. Dropping
        // the local block here releases all of it before attaching a charge.
        if self.free() < HEADROOM + PAGE {
            self.note(Event::HeapReserve);
            return Err(12);
        }
        if matches!(pages, HeapBlock::Split(_)) {
            self.note(Event::SplitHeap);
        }
        Ok(self.attach(Box::new(pages), &self.heap))
    }
}

#[cfg(all(
    feature = "source-outcome",
    feature = "source-tools",
    not(feature = "tools")
))]
impl Store {
    pub(crate) fn block_sample(&self, failed: bool) -> Sample {
        let mut sample = self.pool.sample.get();
        if failed
            && sample.counts[Event::HeapLimit as usize..=Event::MissingOwner as usize]
                .iter()
                .all(|n| *n == 0)
        {
            sample.note(Event::Other);
        }
        sample
    }
}

fn zeroed(bytes: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(bytes).ok()?;
    data.resize(bytes, 0);
    Some(data)
}

enum HeapBlock {
    Whole(Vec<u8>),
    Split(Vec<Vec<u8>>),
}

impl HeapBlock {
    // A fragmented heap may have 16 pages without a single 64 KiB span.
    // A partial set stays local until every allocation has succeeded.
    fn new(mut reserve: impl FnMut(usize) -> Option<Vec<u8>>) -> Option<Self> {
        if let Some(data) = reserve(SIZE) {
            return Some(Self::Whole(data));
        }
        let mut parts = Vec::new();
        parts.try_reserve_exact(BLOCK_PAGES).ok()?;
        for _ in 0..BLOCK_PAGES {
            parts.push(reserve(PAGE)?);
        }
        Some(Self::Split(parts))
    }
}

impl FileBlock for HeapBlock {
    fn page(&self, index: usize) -> &[u8; PAGE] {
        match self {
            Self::Whole(data) => &data[index * PAGE..][..PAGE],
            Self::Split(parts) => parts[index].as_slice(),
        }
        .try_into()
        .unwrap()
    }
    fn page_mut(&mut self, index: usize) -> &mut [u8; PAGE] {
        match self {
            Self::Whole(data) => &mut data[index * PAGE..][..PAGE],
            Self::Split(parts) => parts[index].as_mut_slice(),
        }
        .try_into()
        .unwrap()
    }
}

#[cfg(test)]
mod tests;
