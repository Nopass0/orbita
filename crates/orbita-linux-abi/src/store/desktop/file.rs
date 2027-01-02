//! One stopped desktop family's read-only handle to the admitted main.
//! Guest file I/O uses physical file offsets. Executable VMAs use their
//! already validated span translations, including the 64-byte exclusion.
use super::{BAD, DesktopSystem, Store, delivery_name};
use crate::{memory::Result, store::pending::{Member, Reader}};
use alloc::{rc::Rc, sync::Arc, vec::Vec};
use core::{cell::Cell, ops::Range};
use orbita_compat::native::image::source::MAX_DESKTOP_FILE;
use orbita_fs::FileSource;

#[cfg(feature = "source-resources")]
pub(crate) mod resources;

#[cfg(feature = "source-tcp-reuse")]
pub(crate) mod reuse;

pub(crate) const CHUNK: usize = 64 << 10;
const MAX_COPY: usize = 1 << 20;
const IO: i32 = 5;
const NO_MEMORY: i32 = 12;

#[cfg(all(test, not(target_os = "uefi")))]
std::thread_local! {
    pub(crate) static TEST_ROOT: Cell<Option<u64>> = const { Cell::new(Some(4096)) };
}

fn owner() -> Option<u64> {
    #[cfg(all(test, not(target_os = "uefi")))]
    return TEST_ROOT.get();
    #[cfg(not(all(test, not(target_os = "uefi"))))]
    (crate::kernel::services()?.desktop_disk_owner)()
}

pub(crate) struct DesktopFile {
    source: Arc<dyn FileSource>,
    root: u64,
    len: usize,
    failed: Cell<bool>,
    scratch: Cell<Vec<u8>>,
    #[cfg(feature = "source-tcp-reuse")]
    pub(crate) startup: Option<alloc::sync::Weak<reuse::Startup>>,
}

impl DesktopFile {
    pub(crate) fn open(source: Arc<dyn FileSource>) -> Result<Self> {
        let root = owner().filter(|r| *r != 0).ok_or(IO)?;
        let len = source.range_len().filter(|n| (1 << 20..=MAX_DESKTOP_FILE).contains(n)).ok_or(22)?;
        Ok(Self {
            source, root, len, failed: Cell::new(false), scratch: Cell::default(),
            #[cfg(feature = "source-tcp-reuse")]
            startup: None,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[cfg(feature = "source-tcp-reuse")]
    fn retained(&self) -> Option<Arc<reuse::Startup>> {
        self.startup.as_ref()?.upgrade().filter(|data| data.matches(&self.source))
    }

    // Release all borrows before the source can issue a sector read.
    // Check the exact same stopped root and version on both sides.
    pub(super) fn read(&self, mut offset: usize, mut out: &mut [u8]) -> Result<()> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.len) || !self.authorized() {
            return Err(IO);
        }
        #[cfg(feature = "source-tcp-reuse")]
        if let Some(data) = self.retained()
            && data.copy(offset, out)
        {
            if !self.authorized() {
                out.fill(0);
                return Err(IO);
            }
            return Ok(());
        }
        while !out.is_empty() {
            // Keep subsequent chunks sector aligned even after an unaligned
            // pread. Full 64 KiB groups fit a single ordinary DMA window.
            let n = out.len().min(CHUNK - offset % 512);
            let (chunk, rest) = out.split_at_mut(n);
            let result = self.source.read_at(offset, chunk);
            if !self.authorized() || result != Ok(n) {
                self.failed.set(true);
                return Err(IO);
            }
            offset += n;
            out = rest;
        }
        Ok(())
    }

    // One exact range on the archive only. No read-ahead. Both paths
    // return after a single group so the caller can check every page
    // before we touch the next one. Never retry a transfer that was issued.
    #[cfg(feature = "source-desktop-index")]
    pub(super) fn archive_group(&self, offset: usize, out: &mut [u8]) -> Result<usize> {
        #[cfg(feature = "archive-batch")]
        if out.len() > CHUNK {
            let n = out.len().min(4 * CHUNK);
            if offset.checked_add(n).is_none_or(|end| end > self.len) || !self.authorized() {
                return Err(IO);
            }
            let status = self.source.try_read_batch_at(offset, &mut out[..n]);
            if !self.authorized() {
                return Err(IO);
            }
            match status {
                Ok(None) => {}
                Ok(Some(done)) if done == n => return Ok(n),
                _ => {
                    self.failed.set(true);
                    return Err(IO);
                }
            }
        }
        let n = out.len().min(CHUNK);
        self.read(offset, &mut out[..n])?;
        Ok(n)
    }

    // One reusable scratch buffer per primary, never a segment-sized copy.
    // The callback sees the complete range only after a successful read.
    pub(crate) fn visit<T>(
        &self, span: Range<usize>, prefix: usize, install: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<T> {
        if span.is_empty() || prefix >= 4096 || span.len() > CHUNK - prefix {
            return Err(IO);
        }
        // A single retained interval is already immutable and pinned for
        // this call. Copy straight into the target leaves. A mixed leading
        // page needs zero padding, and a seam needs both blocks in scratch.
        #[cfg(feature = "source-tcp-reuse")]
        if prefix == 0 && let Some(data) = self.retained() {
            if span.end > self.len || !self.authorized() {
                return Err(IO);
            }
            if let Some(hit) = data.get(&span) {
                if !self.authorized() {
                    return Err(IO);
                }
                return install(hit);
            }
        }
        #[cfg(feature = "source-shared-block")]
        if prefix == 0 && span.len() == CHUNK && span.start.is_multiple_of(4096) {
            if span.end > self.len || !self.authorized() {
                return Err(IO);
            }
            // Pin only the requested block. The underlying cache lock is
            // released before checking ownership and publishing user pages.
            let result = self.source.try_shared_block(span.start);
            if !self.authorized() {
                return Err(IO);
            }
            match result {
                Ok(Some(block)) if block.len() == CHUNK => return install(&block),
                Ok(None) => {}
                _ => {
                    self.failed.set(true);
                    return Err(IO);
                }
            }
        }
        let mut bytes = self.scratch.take();
        if bytes.is_empty() {
            bytes.try_reserve_exact(CHUNK).map_err(|_| NO_MEMORY)?;
            bytes.resize(CHUNK, 0);
        }
        let n = span.len() + prefix;
        bytes[..prefix].fill(0);
        let result = self.read(span.start, &mut bytes[prefix..n]).and_then(|()| install(&bytes[..n]));
        self.scratch.set(bytes);
        result
    }

    // Never issue a speculative device read. Only data already received
    // by the owner's successful verification can supply this larger range.
    #[cfg(feature = "source-cache-r256")]
    pub(crate) fn visit_cached_data<T>(
        &self, span: Range<usize>, install: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<Option<T>> {
        if span.len() != 4 * CHUNK || span.end > self.len || !self.authorized() {
            return Err(IO);
        }
        let Some(data) = self.retained().filter(|v| v.has_blocks()) else { return Ok(None) };
        let Some(hit) = data.get(&span) else { return Ok(None) };
        if !self.authorized() {
            return Err(IO);
        }
        install(hit).map(Some)
    }

    // No output slice escapes before the complete command, status and
    // stopped owner have all been checked. The scratch allocation can fail
    // before transport, but no issued command permits a second attempt.
    #[cfg(feature = "source-r128")]
    pub(crate) fn visit_primary_pair<T>(
        &self, span: Range<usize>, install: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<Option<T>> {
        const WIDE: usize = 2 * CHUNK;
        if span.len() != WIDE || span.end > self.len || !self.authorized() {
            return Err(IO);
        }
        if !span.start.is_multiple_of(512) {
            return Ok(None);
        }
        #[cfg(feature = "source-tcp-reuse")]
        if let Some(data) = self.retained() {
            if let Some(hit) = data.get(&span) {
                if !self.authorized() {
                    return Err(IO);
                }
                return install(hit).map(Some);
            }
            // Two ordinary faults can copy across a cache block boundary
            // without issuing a second physical read of the program.
            #[cfg(feature = "source-tcp-cache")]
            if data.touches_blocks(&span) {
                return Ok(None);
            }
        }
        let mut bytes = self.scratch.take();
        if bytes.len() < WIDE {
            if bytes.try_reserve_exact(WIDE - bytes.len()).is_err() {
                self.scratch.set(bytes);
                return Ok(None);
            }
            bytes.resize(WIDE, 0);
        }
        let dst = &mut bytes[..WIDE];
        let read = self.source.try_read_pair_at(span.start, dst);
        let result = match (self.authorized(), read) {
            (true, Ok(None)) => Ok(None),
            (true, Ok(Some(WIDE))) => install(dst).map(Some),
            _ => {
                self.failed.set(true);
                dst.fill(0);
                Err(IO)
            }
        };
        self.scratch.set(bytes);
        result
    }

    // read/pread and logical copyin are capped like the ABI's MAX_IO.
    pub(crate) fn copy(&self, range: Range<usize>) -> Result<Vec<u8>> {
        if range.start > range.end || range.end > self.len || range.len() > MAX_COPY {
            return Err(IO);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(range.len()).map_err(|_| NO_MEMORY)?;
        out.resize(range.len(), 0);
        self.read(range.start, &mut out)?;
        Ok(out)
    }
}

impl Reader for DesktopFile {
    #[cfg(any(feature = "source-reexec", feature = "source-crashpad"))]
    fn owns_source(&self, source: &Arc<dyn FileSource>) -> bool {
        Arc::ptr_eq(source, &self.source) && self.authorized()
    }

    fn io_usage(&self) -> Option<(u64, u64)> {
        // File and image reads use the very same source. Retain charges
        // for completed commands even on an eventual publication failure.
        if self.source.range_len() != Some(self.len) {
            return None;
        }
        self.source.range_usage()
    }

    fn failed(&self) -> bool {
        if self.source.range_failed() || self.source.range_len() != Some(self.len) {
            self.failed.set(true);
        }
        self.failed.get()
    }

    fn authorized(&self) -> bool {
        if owner() == Some(self.root) && !self.failed() {
            return true;
        }
        self.failed.set(true);
        false
    }

    fn allows_full(&self) -> bool {
        false
    }

    fn load(&self, _: &str, range: Range<usize>, rights: Option<u32>) -> Result<Option<Vec<u8>>> {
        // Only the admitted main plan can create mappings. A descriptor,
        // including /proc/self/exe, confers no independent mmap permission.
        if rights.is_some() {
            return Err(13);
        }
        self.copy(range).map(Some)
    }
}

impl DesktopSystem {
    /// Publish this version for stat, read and pread in the private tree.
    /// The interpreter remains the only executable command object.
    pub(crate) fn mount_file(
        self, path: &str, main: Arc<dyn FileSource>,
    ) -> core::result::Result<Store, &'static str> {
        let valid = path.strip_prefix("/usr/bin/").is_some_and(delivery_name);
        #[cfg(feature = "source-resources")]
        let valid = valid || resources::main_path(path);
        if !valid { return Err(BAD); }
        let file = Rc::new(DesktopFile::open(main).map_err(|_| BAD)?);
        let mut store = self.into_store()?;
        store.attach_desktop_file(path, file)?;
        Ok(store)
    }
}

impl Store {
    fn attach_desktop_file(
        &mut self, path: &str, file: Rc<DesktopFile>,
    ) -> core::result::Result<(), &'static str> {
        if self.dirs.contains(path) || self.has_file(path) || self.links.contains_key(path)
            || self.pending.owner.is_some() || !file.authorized()
        {
            return Err(BAD);
        }
        self.mkdir_all(crate::store::parent(path));
        let member = Rc::new(Member::new(path.into(), file.len(), file.clone()));
        self.pending.files.insert(path.into(), member);
        self.pending.owner = Some(file);
        self.modes.insert(path.into(), 0o555);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
