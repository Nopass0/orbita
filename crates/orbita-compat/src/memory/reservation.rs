//! One Windows allocation. Reserved addresses alone cannot be read, captured,
//! or released through the page mapper. All extents are page aligned.
use super::{Error, PAGE, Result};
use alloc::vec::Vec;
use core::{ops::Range, slice};

pub(crate) struct Reservation {
    pub range: Range<u64>,
    // None is the common case: the whole allocation is committed. A sparse
    // reservation starts with an empty vector and needs no backing pages.
    parts: Option<Vec<Range<u64>>>,
}

impl Reservation {
    pub fn new(range: Range<u64>, committed: bool) -> Self {
        Self {
            range,
            parts: (!committed).then(Vec::new),
        }
    }

    pub fn blocks(&self) -> &[Range<u64>] {
        self.parts
            .as_deref()
            .unwrap_or_else(|| slice::from_ref(&self.range))
    }

    pub fn allows(&self, address: u64, len: usize) -> bool {
        let ranges = self.blocks();
        let i = ranges.partition_point(|r| r.end <= address);
        ranges
            .get(i)
            .is_some_and(|r| r.start <= address && len as u64 <= r.end - address)
    }

    // Round both ends around the original byte request. Validate the entire
    // request and preallocate all bookkeeping before installing the first PTE.
    // A failed install (Error::Service) requires teardown of the private root.
    pub fn commit(
        &mut self,
        address: u64,
        len: u64,
        mut install: impl FnMut(u64, u64) -> bool,
    ) -> Result<u64> {
        let start = address & !(PAGE - 1);
        let end = address
            .checked_add(len)
            .and_then(|n| n.checked_next_multiple_of(PAGE))
            .ok_or(Error::Address)?;
        if len == 0 || start < self.range.start || end > self.range.end {
            return Err(Error::Address);
        }
        let Some(parts) = &mut self.parts else {
            return Ok(start);
        };
        // Adjacent spans belong in the merged interval too, but must never
        // be reinstalled: their bytes may already contain application data.
        let first = parts.partition_point(|r| r.end < start);
        let last = first + parts[first..].partition_point(|r| r.start <= end);
        let mut merged = start..end;
        if first != last {
            merged.start = start.min(parts[first].start);
            merged.end = end.max(parts[last - 1].end);
        } else if merged != self.range {
            parts.try_reserve(1).map_err(|_| Error::Limit)?;
        }

        let mut cursor = start;
        for prior in &parts[first..last] {
            if cursor < prior.start && !install(cursor, prior.start - cursor) {
                return Err(Error::Service);
            }
            cursor = prior.end;
        }
        if cursor < end && !install(cursor, end - cursor) {
            return Err(Error::Service);
        }

        if merged == self.range {
            self.parts = None;
        } else if first == last {
            parts.insert(first, merged);
        } else {
            parts[first] = merged;
            parts.drain(first + 1..last);
        }
        Ok(start)
    }
}
