//! A brk page starts above the whole anonymous mmap window. Independent
//! high-water marks avoid materializing one byte per unused mmap page.
use super::MAX_ANON;
use alloc::vec::Vec;
use core::ops::Range;

#[derive(Default)]
pub(super) struct Ledger {
    pub(super) low: Vec<u8>,
    #[cfg(feature = "split-brk")]
    high: Vec<u8>,
}

impl Ledger {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        #[cfg(feature = "split-brk")]
        if !self.high.is_empty() {
            return false;
        }
        self.low.is_empty()
    }

    /// mmap and brk never publish or release a range straddling BRK.
    /// Preserve global page indices in the mapping and rollback callbacks.
    pub(super) fn vacant(&self, r: &Range<usize>) -> bool {
        let (pages, base) = self.section(r.start);
        let start = r.start - base;
        start >= pages.len()
            || pages[start..(r.end - base).min(pages.len())]
                .iter()
                .all(|p| *p == 0)
    }

    fn section(&self, _first: usize) -> (&[u8], usize) {
        #[cfg(feature = "split-brk")]
        if _first >= MAX_ANON {
            return (&self.high, MAX_ANON);
        }
        (&self.low, 0)
    }

    pub(super) fn section_mut(&mut self, r: &Range<usize>) -> (&mut Vec<u8>, usize) {
        debug_assert!(!cfg!(feature = "split-brk") || r.end <= MAX_ANON || r.start >= MAX_ANON);
        #[cfg(feature = "split-brk")]
        if r.start >= MAX_ANON {
            return (&mut self.high, MAX_ANON);
        }
        (&mut self.low, 0)
    }

    /// A buffer, protection request or madvise may span the boundary.
    /// Validate both halves before any change. An empty aligned slice
    /// keeps its former logical high-water semantics even across a hole.
    pub(super) fn all(&self, r: Range<usize>, accepts: impl Fn(&[u8]) -> bool) -> bool {
        #[cfg(feature = "split-brk")]
        {
            if r.is_empty() {
                let end = if self.high.is_empty() {
                    self.low.len()
                } else {
                    MAX_ANON + self.high.len()
                };
                return r.start <= end && accepts(&[]);
            }
            if r.start < MAX_ANON && r.end > MAX_ANON {
                return self.low.get(r.start..MAX_ANON).is_some_and(&accepts)
                    && self.high.get(..r.end - MAX_ANON).is_some_and(accepts);
            }
        }
        let (pages, base) = self.section(r.start);
        pages.get(r.start - base..r.end - base).is_some_and(accepts)
    }

    /// Only used for chunks already validated by all() and successfully
    /// protected in the active root. Do not split the backend operation.
    pub(super) fn protect(&mut self, r: Range<usize>, value: u8) {
        #[cfg(feature = "split-brk")]
        if r.start < MAX_ANON && r.end > MAX_ANON {
            self.low[r.start..MAX_ANON].fill(value);
            self.high[..r.end - MAX_ANON].fill(value);
            return;
        }
        let (pages, base) = self.section_mut(&r);
        pages[r.start - base..r.end - base].fill(value);
    }

    #[cfg(feature = "brk-profile")]
    pub(super) fn usage(&self) -> (usize, usize, usize) {
        #[cfg(feature = "split-brk")]
        return (
            self.high.len(),
            self.low.len() + self.high.len(),
            self.low.capacity() + self.high.capacity(),
        );
        #[cfg(not(feature = "split-brk"))]
        (
            self.low.len().saturating_sub(MAX_ANON),
            self.low.len(),
            self.low.capacity(),
        )
    }
}
