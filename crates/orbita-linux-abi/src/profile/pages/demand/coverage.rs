//! Coverage counts logical file pages, not installations in different
//! address spaces. Only an opt-in block launch allocates this bitmap.
use super::{LibraryTraffic, PAGE, Range, Vec};
use core::cell::Cell;

pub(super) struct Coverage {
    first: u64,
    len: u64,
    bits: Vec<Cell<u64>>,
    unique: Cell<u64>,
}

impl Coverage {
    pub(super) fn new(data: Range<usize>) -> Option<Self> {
        let bytes = data.end.checked_sub(data.start)?;
        if bytes == 0 || !(data.start | bytes).is_multiple_of(PAGE as usize) {
            return None;
        }
        let len = bytes as u64 / PAGE;
        let words = usize::try_from(len.div_ceil(64)).ok()?;
        let mut bits = Vec::new();
        bits.try_reserve_exact(words).ok()?;
        bits.resize_with(words, Cell::default);
        Some(Self {
            first: data.start as u64 / PAGE,
            len,
            bits,
            unique: Cell::default(),
        })
    }

    /// Count only successfully installed leaves. An impossible span poisons
    /// this measurement permanently without changing the process or its PTEs.
    pub(super) fn record(&self, first: u64, count: u64) {
        let Some(mut page) = first.checked_sub(self.first) else {
            self.unique.set(u64::MAX);
            return;
        };
        if count == 0 || page.checked_add(count).is_none_or(|end| end > self.len) {
            self.unique.set(u64::MAX);
            return;
        }
        let end = page + count;
        let mut fresh = 0;
        while page < end {
            let word = &self.bits[(page / 64) as usize];
            let offset = page % 64;
            let width = (64 - offset).min(end - page);
            let mask = (u64::MAX >> (64 - width)) << offset;
            let old = word.get();
            fresh += (mask & !old).count_ones() as u64;
            word.set(old | mask);
            page += width;
        }
        self.unique.set(self.unique.get().saturating_add(fresh));
    }
}

impl LibraryTraffic {
    /// Number of distinct read-only file pages installed since this launch.
    /// Repeated exec and immutable aliases share a single file-page index.
    pub fn distinct_readonly_pages(&self) -> Option<u64> {
        self.2.coverage.get().map(|c| c.unique.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_reloaded_pages_do_not_inflate_the_file_coverage() {
        let bitmap = Coverage::new(5 * PAGE as usize..(5 + 23427) * PAGE as usize).unwrap();
        assert_eq!(bitmap.bits.len(), 367);
        bitmap.record(5, 64);
        bitmap.record(5 + 63, 63);
        bitmap.record(5 + 120, 10);
        assert_eq!(bitmap.unique.get(), 130);
        bitmap.record(5, 23427);
        bitmap.record(5, 23427);
        bitmap.record(5 + 23426, 1);
        assert_eq!(bitmap.unique.get(), 23427);
    }

    #[test]
    fn misalignment_and_out_of_file_spans_cannot_pass_as_valid_coverage() {
        let page = PAGE as usize;
        assert!(Coverage::new(0..0).is_none());
        assert!(Coverage::new(1..page + 1).is_none());
        assert!(Coverage::new(0..page - 1).is_none());
        for (at, n) in [(1, 1), (2, 0), (4, 2), (5, 1), (u64::MAX, 2), (3, u64::MAX)] {
            let bitmap = Coverage::new(2 * page..5 * page).unwrap();
            bitmap.record(at, n);
            bitmap.record(2, 3);
            assert_eq!(bitmap.unique.get(), u64::MAX);
        }
    }
}
