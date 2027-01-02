//! One fully zero-initialized, private RW section of a foreground Win64
//! command. Only whole groups in its first leaf table may be deferred.
//! A remaining suffix follows the unchanged image installation path.
use super::{BLOCK, Gate, Pages, SIZE, Ticket};
use core::{cell::Cell, ops::Range, sync::atomic::Ordering};

const PAGE: u64 = 4096;

pub(crate) struct Bss {
    base: u64,
    span: u64,
    original: u64,
    pages: Pages,
}

impl Bss {
    pub(crate) fn section(
        image: Range<u64>,
        base: u64,
        length: u64,
        rights: u32,
        offset: u64,
        initialized: usize,
    ) -> Option<Self> {
        // Derive the range from the validated plan, never the section name.
        // A single commit must never span two leaf tables.
        if rights != 3
            || offset != 0
            || initialized != 0
            || base == 0
            || !base.is_multiple_of(PAGE)
            || !length.is_multiple_of(PAGE)
            || base < image.start
            || base.checked_add(length)? > image.end
        {
            return None;
        }
        let available = length.min(SIZE - base % SIZE);
        let span = available / BLOCK * BLOCK;
        if span < 2 * BLOCK {
            return None;
        }
        Some(Self {
            base,
            span,
            original: length,
            pages: Pages {
                live: Cell::new(0),
                faults: Cell::new(0),
                #[cfg(feature = "test-v2-stack-extent")]
                extended: false,
            },
        })
    }

    pub(crate) fn span(&self) -> u64 {
        self.span
    }

    pub(crate) fn skip(&self, base: u64) -> u64 {
        if base == self.base { self.span } else { 0 }
    }

    /// Original, installed before entry, installed by exit, user faults.
    pub(crate) fn profile(&self) -> (u64, u64, u64, u32) {
        let eager = self.original - self.span;
        (
            self.original,
            eager,
            eager + self.pages.bytes(),
            self.pages.faults(),
        )
    }

    /// Kernel transfers are authorized against the original image first.
    /// Prepare only their intersection with the deferred portion.
    pub(crate) fn transfer(
        &self,
        at: u64,
        len: usize,
        mut publish: impl FnMut(u64, u64) -> bool,
    ) -> bool {
        let Some(end) = at.checked_add(len as u64) else {
            return false;
        };
        let lo = at.max(self.base);
        let hi = end.min(self.base + self.span);
        lo >= hi
            || self
                .pages
                .transfer(lo - self.base, (hi - lo) as usize, |offset, bytes| {
                    publish(self.base + offset, bytes)
                })
    }

    pub(crate) fn fault(&self, offset: u64, mut publish: impl FnMut(u64, u64) -> bool) -> bool {
        offset < self.span
            && self
                .pages
                .fault(offset, |start, len| publish(self.base + start, len))
    }
}

impl Ticket<'_> {
    /// The stopped owner holds the unique ticket until all pending misses
    /// have been processed. Install these bounds before activating ring 3.
    pub(crate) fn bind_bss(&self, section: &Bss) {
        self.0.bss_base.store(section.base, Ordering::Relaxed);
        self.0
            .bss_end
            .store(section.base + section.span, Ordering::Release);
    }
}

impl Gate {
    /// Stack and zero-section misses share the existing one-shot handoff.
    /// The second offset range starts immediately after the entire stack.
    pub(crate) fn capture_bss(&self, root: u64, address: u64, error: u64) -> bool {
        let end = self.bss_end.load(Ordering::Acquire);
        if address >= end {
            return false;
        }
        let base = self.bss_base.load(Ordering::Relaxed);
        base != 0
            && address >= base
            && address - base < SIZE
            && self.post(root, SIZE + (address - base), error)
    }
}

#[cfg(test)]
#[path = "bss/tests.rs"]
mod tests;
