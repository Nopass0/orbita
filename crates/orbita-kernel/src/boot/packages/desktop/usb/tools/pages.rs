//! Authenticate every original page before exposing any part to a range
//! reader. Hash the short last page without padding. Never load the file.
use super::{Arc, FileSource, FsError, Vec};
use core::sync::atomic::{AtomicBool, Ordering};
use sha2::{Digest, Sha256};

const PAGE: usize = 4096;
const GROUP: usize = 64 << 10;

pub(super) struct Verified {
    source: Arc<dyn FileSource>,
    pages: &'static [u8],
    size: usize,
    failed: AtomicBool,
}

impl Verified {
    pub(super) fn new(
        source: Arc<dyn FileSource>, pages: &'static [u8], size: usize,
    ) -> Result<Self, FsError> {
        if size == 0 || source.range_len() != Some(size) || source.range_failed()
            || pages.len() != size.div_ceil(PAGE) * 32
        {
            return Err(FsError::Corrupted);
        }
        Ok(Self { source, pages, size, failed: AtomicBool::new(false) })
    }

    // Both the reader's four-byte probes and the process's full pages use
    // exactly this source. No bytes are published after a failed command.
    fn read(&self, base: usize, bytes: &mut [u8]) -> Result<(), FsError> {
        if self.range_failed() || self.source.read_at(base, bytes) != Ok(bytes.len())
            || self.range_failed()
        {
            return Err(FsError::InvalidHandle);
        }
        self.verify(base, bytes)
    }

    fn verify(&self, base: usize, bytes: &[u8]) -> Result<(), FsError> {
        for (i, page) in bytes.chunks(PAGE).enumerate() {
            let pos = (base / PAGE + i) * 32;
            if self.pages.get(pos..pos + 32) != Some(&Sha256::digest(page)[..]) {
                return Err(FsError::Corrupted);
            }
        }
        Ok(())
    }

    fn copy(&self, mut at: usize, mut out: &mut [u8]) -> Result<(), FsError> {
        let mut scratch = Vec::new();
        while !out.is_empty() {
            let prefix = at % PAGE;
            let base = at - prefix;
            let size = PAGE.min(self.size - base);
            let n = if prefix == 0 && out.len() >= size {
                // Keep full pages in the caller's buffer and issue a
                // single read for an aligned group, including a final tail.
                let n = if out.len() == self.size - base { out.len() } else { out.len() / PAGE * PAGE };
                self.read(base, &mut out[..n])?;
                n
            } else {
                if scratch.is_empty() {
                    scratch.try_reserve_exact(PAGE).map_err(|_| FsError::NoSpace)?;
                    scratch.resize(PAGE, 0);
                }
                self.read(base, &mut scratch[..size])?;
                let n = out.len().min(size - prefix);
                out[..n].copy_from_slice(&scratch[prefix..prefix + n]);
                n
            };
            out = &mut out[n..];
            at += n;
        }
        if self.range_failed() { return Err(FsError::InvalidHandle); }
        Ok(())
    }
}

impl FileSource for Verified {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { Err(FsError::Unsupported) }
    fn range_len(&self) -> Option<usize> { Some(self.size) }
    fn range_usage(&self) -> Option<(u64, u64)> { self.source.range_usage() }
    fn range_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire) || self.source.range_len() != Some(self.size)
            || self.source.range_failed()
    }

    // Forward only an existing request from the immutable mapping path.
    // No read-ahead. None is legal only before a device command. A partial
    // transfer, revocation or one bad page retires both views of this file.
    #[cfg(feature = "desktop-tool-pair")]
    fn try_read_pair_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.size) {
            out.fill(0);
            return Err(FsError::Corrupted);
        }
        let result = (|| {
            if self.range_failed() { return Err(FsError::InvalidHandle); }
            if !offset.is_multiple_of(PAGE) || out.len() != 2 * GROUP {
                return Ok(None);
            }
            let count = self.source.try_read_pair_at(offset, out)?;
            if let Some(n) = count {
                if n != out.len() { return Err(FsError::Corrupted); }
                self.verify(offset, out)?;
            }
            if self.range_failed() { return Err(FsError::InvalidHandle); }
            Ok(count)
        })();
        if result.is_err() {
            self.failed.store(true, Ordering::Release);
            out.fill(0);
        }
        result
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if out.len() > GROUP || offset.checked_add(out.len()).is_none_or(|end| end > self.size) {
            out.fill(0);
            return Err(FsError::Corrupted);
        }
        if let Err(error) = self.copy(offset, out) {
            self.failed.store(true, Ordering::Release);
            out.fill(0);
            return Err(error);
        }
        Ok(out.len())
    }
}

#[cfg(test)]
mod tests;
