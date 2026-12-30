//! A temporary copy of two bounded ranges that are already being read for
//! admission. The immutable source remains the authority for every access.
use super::{Arc, FileSource, Range, Vec};
use alloc::sync::Weak;

// Dynamic link metadata often starts in R. Every initialized byte of RW
// will be needed when binding the private mapping. Never retain RX.
const READ_ONLY: usize = 16 << 20;
const WRITABLE: usize = 8 << 20;
const MIN_FREE: usize = 8 * (READ_ONLY + WRITABLE);

struct Piece {
    range: Range<usize>,
    bytes: Vec<u8>,
}

impl Piece {
    fn new(range: Range<usize>, max: usize) -> Self {
        let end = range.end.min(range.start.saturating_add(max));
        Self {
            range: range.start..end,
            bytes: Vec::new(),
        }
    }

    // Chunks arrive in file order, not necessarily aligned to a span.
    // Allocate only on the first overlap, never on the UI thread.
    fn collect(&mut self, at: usize, end: usize, bytes: &[u8]) -> Option<()> {
        let start = self.range.start.max(at);
        let stop = self.range.end.min(end);
        if start >= stop {
            return Some(());
        }
        if start - self.range.start != self.bytes.len() {
            return None;
        }
        if self.bytes.is_empty() {
            self.bytes.try_reserve_exact(self.range.len()).ok()?;
        }
        self.bytes
            .extend_from_slice(bytes.get(start - at..stop - at)?);
        Some(())
    }

    fn get(&self, span: &Range<usize>) -> Option<&[u8]> {
        if span.start < self.range.start || span.end > self.range.end {
            return None;
        }
        self.bytes
            .get(span.start - self.range.start..span.end - self.range.start)
    }
}

/// Bytes are private to one admission. There is no file lookup, global
/// table or implicit fallback to another version.
pub(crate) struct Startup {
    file: Weak<dyn FileSource>,
    pieces: [Piece; 2],
}

impl Startup {
    pub(crate) fn new(
        file: &Arc<dyn FileSource>,
        read: Range<usize>,
        write: Range<usize>,
        free: usize,
    ) -> Option<Self> {
        if free < MIN_FREE
            || read.is_empty()
            || write.is_empty()
            || read.end > write.start
            || write.end > file.range_len()?
            || file.range_failed()
        {
            return None;
        }
        Some(Self {
            file: Arc::downgrade(file),
            pieces: [Piece::new(read, READ_ONLY), Piece::new(write, WRITABLE)],
        })
    }

    pub(crate) fn collect(&mut self, at: usize, bytes: &[u8]) -> Option<()> {
        let end = at.checked_add(bytes.len())?;
        for piece in &mut self.pieces {
            piece.collect(at, end, bytes)?;
        }
        Some(())
    }

    // The caller consumes the successful identity check before publishing
    // any bytes. A different Arc, even with the same digest, is ineligible.
    pub(crate) fn matches(&self, file: &Arc<dyn FileSource>) -> bool {
        self.file.ptr_eq(&Arc::downgrade(file))
            && self.pieces.iter().all(|p| p.range.len() == p.bytes.len())
    }

    pub(super) fn get(&self, span: &Range<usize>) -> Option<&[u8]> {
        self.pieces.iter().find_map(|p| p.get(span))
    }
}

#[cfg(test)]
mod tests;
