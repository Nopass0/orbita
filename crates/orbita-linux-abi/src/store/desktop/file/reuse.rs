//! Temporary bytes from the identity scan already being performed for
//! admission. The immutable source remains the authority for every access.
use super::{Arc, FileSource, Range, Vec};
use alloc::sync::Weak;

// Dynamic link metadata often starts in R. Every initialized byte of RW
// will be needed when binding the private mapping. The prefix policy skips RX.
const READ_ONLY: usize = 16 << 20;
const WRITABLE: usize = 8 << 20;
const MIN_FREE: usize = 8 * (READ_ONLY + WRITABLE);

#[cfg(feature = "source-tcp-cache")]
mod blocks;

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
    #[cfg(feature = "source-tcp-cache")]
    blocks: Option<blocks::Blocks>,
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
            #[cfg(feature = "source-tcp-cache")]
            blocks: None,
        })
    }

    #[cfg(feature = "source-tcp-cache")]
    pub(crate) fn enable_blocks(&mut self, free: usize) {
        self.blocks = self
            .file
            .upgrade()
            .and_then(|file| blocks::Blocks::new(file.range_len()?, free));
    }

    #[cfg(feature = "source-tcp-cache")]
    pub(crate) fn under_pressure(free: usize) -> bool {
        free < MIN_FREE
    }

    #[cfg(all(feature = "source-tcp-cache", any(test, feature = "source-r128")))]
    pub(super) fn has_blocks(&self) -> bool {
        self.blocks.is_some()
    }

    #[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn keep_recent(&mut self, budget: usize) -> usize {
        self.blocks.as_mut().map_or(0, |blocks| blocks.keep_recent(budget))
    }

    #[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn same_length(&self, len: usize) -> bool {
        self.blocks.as_ref().is_some_and(|blocks| blocks.length() == len)
    }

    #[cfg(all(feature = "source-tcp-cache", feature = "source-r128"))]
    pub(super) fn touches_blocks(&self, _span: &Range<usize>) -> bool {
        #[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(blocks) = &self.blocks {
            return blocks.resident(_span);
        }
        self.has_blocks()
    }

    pub(crate) fn collect(&mut self, at: usize, bytes: &[u8]) -> Option<()> {
        #[cfg(feature = "source-tcp-cache")]
        if let Some(blocks) = &mut self.blocks {
            return blocks.append(at, bytes);
        }
        let end = at.checked_add(bytes.len())?;
        for piece in &mut self.pieces {
            piece.collect(at, end, bytes)?;
        }
        Some(())
    }

    // The caller consumes the successful identity check before publishing
    // any bytes. A different Arc, even with the same digest, is ineligible.
    pub(crate) fn matches(&self, file: &Arc<dyn FileSource>) -> bool {
        if !self.file.ptr_eq(&Arc::downgrade(file)) {
            return false;
        }
        #[cfg(feature = "source-tcp-cache")]
        if let Some(blocks) = &self.blocks {
            return blocks.complete();
        }
        self.pieces.iter().all(|p| p.range.len() == p.bytes.len())
    }

    pub(super) fn copy(&self, offset: usize, out: &mut [u8]) -> bool {
        #[cfg(feature = "source-tcp-cache")]
        if let Some(blocks) = &self.blocks {
            return blocks.copy(offset, out);
        }
        let Some(end) = offset.checked_add(out.len()) else {
            return false;
        };
        let Some(hit) = self.get(&(offset..end)) else {
            return false;
        };
        out.copy_from_slice(hit);
        true
    }

    pub(super) fn get(&self, span: &Range<usize>) -> Option<&[u8]> {
        #[cfg(feature = "source-tcp-cache")]
        if let Some(blocks) = &self.blocks {
            return blocks.get(span);
        }
        self.pieces.iter().find_map(|p| p.get(span))
    }
}

#[cfg(test)]
mod tests;
