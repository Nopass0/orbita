//! Private, bounded copies of ranges from one installed verifying version.
//! Never populate the cache from the raw medium or a caller's old buffer.
//! A miss goes through Verified exactly as it would without retention.
use super::{Arc, FileSource, FsError, GROUP, Ordering, PAGE, Vec, Verified};
use orbita_sync::Mutex;

// Payload only. At most 4096 descriptors in the sorted directory, with
// the same 192 MiB of heap headroom as the desktop startup capture.
const BUDGET: usize = 128 << 20;
const LIMIT: usize = 4096;
const HEADROOM: usize = 192 << 20;
const GRACE_MS: u64 = 30_000;

struct Span {
    start: usize,
    #[cfg(not(feature = "source-shared-block"))]
    bytes: Vec<u8>,
    #[cfg(feature = "source-shared-block")]
    bytes: Arc<Vec<u8>>,
}

// Budget directory entries and any shared allocation headers in addition
// to the payload. The cache cannot grow by pinning overlapping ranges.
const DIRECTORY_BYTES: usize = LIMIT
    * (core::mem::size_of::<Span>()
        + if cfg!(feature = "source-shared-block") {
            5 * core::mem::size_of::<usize>()
        } else {
            0
        });

impl Span {
    fn end(&self) -> usize {
        self.start + self.bytes.len()
    }
}

#[derive(Default)]
struct Cache {
    spans: Vec<Span>,
    used: usize,
    touched: bool,
    idle_since: Option<u64>,
}

impl Cache {
    // All spans are disjoint and entirely inside the verified file.
    fn first(&self, at: usize) -> usize {
        self.spans.partition_point(|s| s.end() <= at)
    }

    fn covers(&self, mut at: usize, end: usize) -> bool {
        for span in &self.spans[self.first(at)..] {
            if span.start > at {
                return false;
            }
            if span.end() >= end {
                return true;
            }
            at = span.end();
        }
        false
    }

    fn copy(&mut self, mut at: usize, mut out: &mut [u8]) -> bool {
        if !self.covers(at, at + out.len()) {
            return false;
        }
        for span in &self.spans[self.first(at)..] {
            let bytes = &span.bytes[at - span.start..];
            let n = bytes.len().min(out.len());
            out[..n].copy_from_slice(&bytes[..n]);
            out = &mut out[n..];
            if out.is_empty() {
                self.touched = true;
                return true;
            }
            at += n;
        }
        false
    }

    fn vacancy(&mut self, at: usize, len: usize) -> Option<usize> {
        if len < PAGE || len > BUDGET - self.used || self.spans.len() >= LIMIT {
            return None;
        }
        let end = at.checked_add(len)?;
        let index = self.first(at);
        if self.spans.get(index).is_some_and(|s| s.start < end) {
            return None;
        }
        self.spans.try_reserve(1).ok()?;
        Some(index)
    }

    fn insert(&mut self, at: usize, bytes: &[u8]) {
        let Some(index) = self.vacancy(at, bytes.len()) else {
            return;
        };
        let mut data = Vec::new();
        if data.try_reserve_exact(bytes.len()).is_err() || data.capacity() > BUDGET - self.used {
            return;
        }
        data.extend_from_slice(bytes);
        self.used += data.capacity();
        #[cfg(feature = "source-shared-block")]
        let data = Arc::new(data);
        self.spans.insert(
            index,
            Span {
                start: at,
                bytes: data,
            },
        );
        self.touched = true;
    }

    fn expired(&mut self, now: u64) -> bool {
        if self.touched {
            self.touched = false;
            self.idle_since = Some(now);
            return false;
        }
        self.idle_since.is_some_and(|start| {
            now.checked_sub(start)
                .is_none_or(|elapsed| elapsed >= GRACE_MS)
        })
    }
}

pub(super) struct File {
    source: Verified,
    free: fn() -> usize,
    cache: Mutex<Cache>,
}

impl File {
    pub(super) fn new(source: Verified, free: fn() -> usize) -> Self {
        Self {
            source,
            free,
            cache: Mutex::new(Cache::default()),
        }
    }

    fn clear(&self) {
        // Deallocate the payload outside the cache lock.
        let discarded = core::mem::take(&mut *self.cache.lock());
        drop(discarded);
    }

    pub(super) fn collect(&self, now: u64) {
        if self.range_failed() {
            return;
        }
        let low = (self.free)() < HEADROOM;
        let mut cache = self.cache.lock();
        if low || cache.expired(now) {
            let discarded = core::mem::take(&mut *cache);
            drop(cache);
            #[cfg(feature = "source-verified-meter")]
            if let Some(meter) = self.source.meter {
                meter.released(discarded.used, low);
            }
            drop(discarded);
        }
    }

    fn remember(&self, at: usize, bytes: &[u8]) {
        if bytes.len() < PAGE {
            return;
        }
        if (self.free)() < HEADROOM + DIRECTORY_BYTES + bytes.len() {
            #[cfg(feature = "source-verified-meter")]
            if let Some(meter) = self.source.meter {
                meter.refused(bytes.len());
            }
            return;
        }
        let mut cache = self.cache.lock();
        if !self.source.failed.load(Ordering::Acquire) {
            #[cfg(feature = "source-verified-meter")]
            let previous = cache.used;
            cache.insert(at, bytes);
            #[cfg(feature = "source-verified-meter")]
            if let Some(meter) = self.source.meter {
                meter.stored(cache.used - previous);
            }
        }
    }

    fn live(&self, out: &mut [u8]) -> Result<(), FsError> {
        if self.range_failed() {
            out.fill(0);
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }
}

impl FileSource for File {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.source.load()
    }

    fn range_len(&self) -> Option<usize> {
        self.source.range_len()
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        self.source.range_usage()
    }

    fn range_failed(&self) -> bool {
        if !self.source.range_failed() {
            return false;
        }
        // Even a length change that is later reversed retires this owner.
        self.source.failed.store(true, Ordering::Release);
        self.clear();
        true
    }

    #[cfg(feature = "source-shared-block")]
    fn try_shared_block(&self, at: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        if !at.is_multiple_of(PAGE)
            || at
                .checked_add(GROUP)
                .is_none_or(|end| end > self.source.size)
        {
            return Err(FsError::Corrupted);
        }
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }

        // A hit pins the exact range, never an adjacent group or padding.
        // A seam or a subrange of a pair still uses the ordinary copy path.
        let hit = {
            let mut cache = self.cache.lock();
            let index = cache.first(at);
            if let Some(span) = cache.spans.get(index).filter(|s| s.start < at + GROUP) {
                if span.start != at || span.bytes.len() != GROUP {
                    return Ok(None);
                }
                let bytes = span.bytes.clone();
                cache.touched = true;
                Some(bytes)
            } else if cache.used > BUDGET - GROUP || cache.spans.len() >= LIMIT {
                return Ok(None);
            } else {
                None
            }
        };
        if let Some(hit) = hit {
            if self.range_failed() {
                return Err(FsError::InvalidHandle);
            }
            #[cfg(feature = "source-verified-meter")]
            if let Some(meter) = self.source.meter {
                meter.served(GROUP);
            }
            return Ok(Some(hit));
        }

        // Decline before transport if the copy would not fit. After a
        // transfer only this checked block or an error can be returned.
        let mut data = Vec::new();
        if (self.free)() < HEADROOM + DIRECTORY_BYTES + GROUP
            || data.try_reserve_exact(GROUP).is_err()
            || data.capacity() != GROUP
        {
            return Ok(None);
        }
        data.resize(GROUP, 0);
        if let Err(error) = self.source.read_at(at, &mut data) {
            self.clear();
            return Err(error);
        }
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        let bytes = Arc::new(data);
        if (self.free)() >= HEADROOM + DIRECTORY_BYTES {
            let mut cache = self.cache.lock();
            if !self.source.failed.load(Ordering::Acquire) {
                if let Some(index) = cache.vacancy(at, GROUP) {
                    cache.used += GROUP;
                    cache.spans.insert(
                        index,
                        Span {
                            start: at,
                            bytes: bytes.clone(),
                        },
                    );
                    cache.touched = true;
                    #[cfg(feature = "source-verified-meter")]
                    if let Some(meter) = self.source.meter {
                        meter.stored(GROUP);
                    }
                }
            }
        }
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        Ok(Some(bytes))
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        self.live(out)?;
        if out.len() > GROUP
            || at
                .checked_add(out.len())
                .is_none_or(|end| end > self.source.size)
        {
            out.fill(0);
            return Err(FsError::Corrupted);
        }
        if !out.is_empty() && self.cache.lock().copy(at, out) {
            self.live(out)?;
            #[cfg(feature = "source-verified-meter")]
            if let Some(meter) = self.source.meter {
                meter.served(out.len());
            }
            return Ok(out.len());
        }
        let result = self.source.read_at(at, out);
        if result == Ok(out.len()) {
            self.live(out)?;
            self.remember(at, out);
        }
        // Preserve the verifier's precise error on a failed transport.
        if let Err(error) = result {
            self.clear();
            return Err(error);
        }
        self.live(out)?;
        result
    }

    #[cfg(feature = "source-verified-pair")]
    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.live(out)?;
        // A memory hit is not a paired device command. Decline before
        // transport so the normal 64 KiB path serves the resident groups.
        if out.len() == 2 * GROUP
            && at.is_multiple_of(PAGE)
            && let Some(end) = at
                .checked_add(out.len())
                .filter(|&end| end <= self.source.size)
        {
            let held = {
                let cache = self.cache.lock();
                cache.covers(at, at + GROUP) || cache.covers(at + GROUP, end)
            };
            if held {
                self.live(out)?;
                return Ok(None);
            }
        }
        let result = self.source.try_read_pair_at(at, out);
        if result == Ok(Some(out.len())) {
            self.live(out)?;
            self.remember(at, out);
        }
        if let Err(error) = result {
            self.clear();
            return Err(error);
        }
        self.live(out)?;
        result
    }
}

#[cfg(test)]
mod tests;
