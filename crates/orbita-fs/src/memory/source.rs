//! Immutable file bodies. Namespace entries and Live profile references own
//! the loader. Only readers and snapshots of the bytes need to own a buffer.

use super::{FsError, InodeId, MemoryNode, MemoryNodeData, MemoryVolume};
use alloc::{
    boxed::Box,
    sync::{Arc, Weak},
    vec::Vec,
};
use spin::{Mutex, Once};

mod incremental;
pub use incremental::FileRead;

/// Repeatable source of one immutable regular-file version.
///
/// A source may be called again after the last reader drops the buffer. It
/// must identify the same content for its entire lifetime, including after
/// the original name has been replaced or removed from the volume.
pub trait FileSource: Send + Sync {
    /// Read the complete version, propagating any error from the medium.
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError>;

    /// Optionally open a bounded whole-file read on this exact source.
    /// A successful reader may be dropped at any time to cancel the load.
    /// The source enforces the same content identity as [Self::load].
    /// Returning `None` means only the ordinary synchronous API is supported.
    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn FileRead>>, FsError> {
        Ok(None)
    }

    /// Stable length for a source that can serve exact immutable ranges
    /// without first loading the file. This query may not perform I/O.
    /// A transient whole-file cache does not confer this capability.
    fn range_len(&self) -> Option<usize> {
        None
    }

    /// Cumulative device wait in nanoseconds and successfully transferred
    /// 512-byte sectors for this version. No I/O. Return None for an unknown
    /// or in-flight sample, never an invented zero for an unknown counter.
    fn range_usage(&self) -> Option<(u64, u64)> {
        None
    }

    /// Permanent range-source failure, shared by file and mapping views.
    /// A failed version must never rebind to another file. No device I/O.
    /// This revokes new reads, including cache hits. Snapshots already
    /// returned to callers remain immutable.
    fn range_failed(&self) -> bool {
        false
    }

    /// Pin one complete 64 KiB block starting at a page-aligned file offset.
    /// The returned bytes must be from this version. A caller may fall
    /// back to ordinary reads only on `Ok(None)`, before any data I/O.
    /// Never retry an error or a partial transfer. A snapshot grants no
    /// mapping rights and cannot be reused across an ownership change.
    #[cfg(feature = "shared-file-block")]
    fn try_shared_block(&self, _offset: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        Ok(None)
    }

    /// Try one contiguous, exact transfer on this same immutable version.
    /// None means no data I/O was issued and the ordinary read remains
    /// available. A failed or partial transfer must never be retried.
    #[cfg(feature = "archive-batch")]
    fn try_read_batch_at(&self, _offset: usize, _out: &mut [u8]) -> Result<Option<usize>, FsError> {
        Ok(None)
    }

    /// Request exactly one paired 128 KiB command on the original version.
    /// None is only legal before any I/O. Never retry errors or short reads.
    #[cfg(feature = "protected-file-pair")]
    fn try_read_pair_at(&self, _offset: usize, _out: &mut [u8]) -> Result<Option<usize>, FsError> {
        Ok(None)
    }

    /// Request one exact 256 KiB command. Only a pre-I/O refusal may
    /// return None. No retry is valid after an error or partial transfer.
    #[cfg(feature = "protected-file-quad")]
    fn try_read_quad_at(&self, _offset: usize, _out: &mut [u8]) -> Result<Option<usize>, FsError> {
        Ok(None)
    }

    /// As [Self::try_read_quad_at], with the same restrictions as
    /// [Self::try_read_pair_at_with_work]. A backend may skip the work.
    #[cfg(all(feature = "protected-file-quad", feature = "protected-file-work"))]
    fn try_read_quad_at_with_work(
        &self, offset: usize, out: &mut [u8], _work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.try_read_quad_at(offset, out)
    }

    /// Read exactly 512 KiB from a validated run on the original version.
    /// Only a refusal before any I/O permits retrying with a smaller command.
    #[cfg(feature = "protected-file-512k")]
    fn try_read_512k_at(&self, _offset: usize, _out: &mut [u8]) -> Result<Option<usize>, FsError> {
        Ok(None)
    }

    /// Like [Self::try_read_pair_at], with optional work on an earlier,
    /// disjoint buffer. Work may run once even on error, never on None.
    /// It must not allocate, perform I/O or publish any result. A source
    /// without an in-flight hook retains its ordinary pair semantics.
    #[cfg(feature = "protected-file-work")]
    fn try_read_pair_at_with_work(
        &self, offset: usize, out: &mut [u8], _work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.try_read_pair_at(offset, out)
    }

    /// Read a range of the same immutable version as [Self::load].
    ///
    /// Sources must opt in only when they can guarantee both the version
    /// and its length without fetching the complete file. An unsupported
    /// request must not fall back to an implicit full-file allocation.
    /// The checked handle rejects short transfers. Discard `out` on error.
    fn read_at(&self, _offset: usize, _out: &mut [u8]) -> Result<usize, FsError> {
        Err(FsError::Unsupported)
    }
}

/// Both a pinned source handle and the inode use this same length check
/// and cache. Failed reads leave the source available for a later retry.
pub(super) struct CheckedSource {
    size: usize,
    source: Arc<dyn FileSource>,
    cache: Mutex<Weak<Vec<u8>>>,
}

impl FileSource for CheckedSource {
    fn range_len(&self) -> Option<usize> {
        self.source.range_len().filter(|&len| len == self.size)
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        self.range_len()?;
        self.source.range_usage()
    }

    fn range_failed(&self) -> bool {
        self.source.range_failed() || self.source.range_len().is_some_and(|len| len != self.size)
    }

    #[cfg(feature = "shared-file-block")]
    fn try_shared_block(&self, offset: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        const SIZE: usize = 64 << 10;
        if !offset.is_multiple_of(4096)
            || offset.checked_add(SIZE).is_none_or(|end| end > self.size)
        {
            return Err(FsError::Corrupted);
        }
        if self.range_len() != Some(self.size) || self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        let bytes = self.source.try_shared_block(offset)?;
        if self.range_len() != Some(self.size) || self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        if bytes.as_ref().is_some_and(|block| block.len() != SIZE) {
            return Err(FsError::Corrupted);
        }
        Ok(bytes)
    }

    #[cfg(feature = "archive-batch")]
    fn try_read_batch_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.checked_transfer(offset, out, |source, at, dst| source.try_read_batch_at(at, dst))
    }

    #[cfg(feature = "protected-file-pair")]
    fn try_read_pair_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.checked_window::<128>(offset, out, |source, dst| source.try_read_pair_at(offset, dst))
    }

    #[cfg(feature = "protected-file-quad")]
    fn try_read_quad_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.checked_window::<256>(offset, out, |source, dst| source.try_read_quad_at(offset, dst))
    }

    #[cfg(feature = "protected-file-512k")]
    fn try_read_512k_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.checked_window::<512>(offset, out, |source, dst| source.try_read_512k_at(offset, dst))
    }

    #[cfg(all(feature = "protected-file-quad", feature = "protected-file-work"))]
    fn try_read_quad_at_with_work(
        &self, offset: usize, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.checked_window::<256>(offset, out, |source, dst| {
            source.try_read_quad_at_with_work(offset, dst, work)
        })
    }

    #[cfg(feature = "protected-file-work")]
    fn try_read_pair_at_with_work(
        &self, offset: usize, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.checked_window::<128>(offset, out, |source, dst| {
            source.try_read_pair_at_with_work(offset, dst, work)
        })
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        let end = offset.checked_add(out.len()).ok_or(FsError::Corrupted)?;
        if end > self.size {
            return Err(FsError::Corrupted);
        }
        if let Err(error) = self.ensure_live() {
            out.fill(0);
            return Err(error);
        }
        if out.is_empty() {
            return Ok(0);
        }
        let pinned = self.cache.lock().upgrade();
        if let Some(data) = pinned {
            out.copy_from_slice(&data[offset..end]);
        } else if self.source.read_at(offset, out)? != out.len() {
            return Err(FsError::Corrupted);
        }
        Ok(out.len())
    }

    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.ensure_live()?;
        if let Some(data) = self.cache.lock().upgrade() {
            return Ok(data);
        }
        // Never hold the cache lock over device I/O. If another reader
        // published first, share its version even on concurrent cold reads.
        self.publish(self.source.load()?)
    }

    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn FileRead>>, FsError> {
        incremental::open(self)
    }
}

impl CheckedSource {
    #[cfg(feature = "protected-file-pair")]
    fn checked_window<const KIB: usize>(
        &self, offset: usize, out: &mut [u8],
        read: impl FnOnce(&dyn FileSource, &mut [u8]) -> Result<Option<usize>, FsError>,
    ) -> Result<Option<usize>, FsError> {
        self.checked_transfer(offset, out, |source, at, dst| {
            if dst.len() != KIB << 10 || !at.is_multiple_of(512) {
                return Ok(None);
            }
            read(source, dst)
        })
    }

    #[cfg(any(feature = "archive-batch", feature = "protected-file-pair"))]
    fn checked_transfer(
        &self, offset: usize, out: &mut [u8],
        transfer: impl FnOnce(&dyn FileSource, usize, &mut [u8]) -> Result<Option<usize>, FsError>,
    ) -> Result<Option<usize>, FsError> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.size) {
            return Err(FsError::Corrupted);
        }
        // No lock, weak-buffer promotion or whole-file fallback over DMA.
        let read = || {
            self.ensure_live()?;
            if out.is_empty() || self.range_len().is_none() {
                return Ok(None);
            }
            let result = transfer(self.source.as_ref(), offset, out)?;
            self.ensure_live()?;
            if self.range_len() != Some(self.size) || result.is_some_and(|n| n != out.len()) {
                return Err(FsError::Corrupted);
            }
            Ok(result)
        };
        let result = read();
        if result.is_err() {
            out.fill(0);
        }
        result
    }
    // Ask the source outside the weak-cache lock. A revoked mount can
    // stay allocated while a snapshot or descriptor still owns its bytes.
    fn ensure_live(&self) -> Result<(), FsError> {
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }

    fn publish(&self, data: Arc<Vec<u8>>) -> Result<Arc<Vec<u8>>, FsError> {
        if data.len() != self.size {
            return Err(FsError::Corrupted);
        }
        self.ensure_live()?;
        let mut cache = self.cache.lock();
        if let Some(existing) = cache.upgrade() {
            return Ok(existing);
        }
        *cache = Arc::downgrade(&data);
        Ok(data)
    }
}

pub(super) enum FileData {
    Resident(Arc<Vec<u8>>),
    Deferred {
        source: Arc<CheckedSource>,
        // Only regular_file_range lends a slice tied to the volume itself.
        // Cloning a node for a profile must never extend such a borrow.
        borrowed: Once<Arc<Vec<u8>>>,
    },
}

impl Clone for FileData {
    fn clone(&self) -> Self {
        match self {
            Self::Resident(bytes) => Self::Resident(bytes.clone()),
            Self::Deferred { source, .. } => Self::Deferred {
                source: source.clone(),
                borrowed: Once::new(),
            },
        }
    }
}

impl FileData {
    pub(super) fn deferred(size: usize, source: Arc<dyn FileSource>) -> Self {
        Self::Deferred {
            source: Arc::new(CheckedSource {
                size,
                source,
                cache: Mutex::new(Weak::new()),
            }),
            borrowed: Once::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Resident(data) => data.len(),
            Self::Deferred { source, .. } => source.size,
        }
    }

    pub(super) fn same_version(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Resident(a), Self::Resident(b)) => Arc::ptr_eq(a, b),
            (Self::Deferred { source: a, .. }, Self::Deferred { source: b, .. }) => {
                Arc::ptr_eq(a, b)
            }
            _ => false,
        }
    }

    pub(super) fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        match self {
            Self::Resident(data) => Ok(data.clone()),
            Self::Deferred { source, .. } => source.load(),
        }
    }

    // Reserve before committing a change. A cold read typically has a
    // single owner, so even a large partial write can reuse its allocation.
    pub(super) fn editable(
        &mut self, size: usize, capacity: usize, preserve: bool,
    ) -> Result<&mut [u8], FsError> {
        debug_assert!(capacity >= size);
        let unique = match self {
            Self::Resident(data) => Arc::get_mut(data).is_some(),
            Self::Deferred { .. } => false,
        };
        if !unique {
            let bytes = if preserve {
                owned_bytes(self.load()?, capacity)?
            } else {
                let mut bytes = Vec::new();
                bytes
                    .try_reserve_exact(capacity)
                    .map_err(|_| FsError::NoSpace)?;
                bytes
            };
            *self = Self::Resident(Arc::new(bytes));
        }
        let Self::Resident(data) = self else {
            unreachable!()
        };
        let data = Arc::get_mut(data).unwrap();
        if capacity == 0 {
            *data = Vec::new();
            return Ok(data);
        }
        let additional = capacity.saturating_sub(data.len());
        if capacity > size {
            data.try_reserve_exact(additional)
        } else {
            data.try_reserve(additional)
        }.map_err(|_| FsError::NoSpace)?;
        data.resize(size, 0);
        Ok(data)
    }
}

// Reuse a uniquely held loader result. Otherwise copy only the prefix
// that survives a truncation and reserve the complete destination up front.
pub(super) fn owned_bytes(data: Arc<Vec<u8>>, size: usize) -> Result<Vec<u8>, FsError> {
    match Arc::try_unwrap(data) {
        Ok(mut bytes) => {
            bytes
                .try_reserve(size.saturating_sub(bytes.len()))
                .map_err(|_| FsError::NoSpace)?;
            Ok(bytes)
        }
        Err(shared) => {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(size)
                .map_err(|_| FsError::NoSpace)?;
            bytes.extend_from_slice(&shared[..size.min(shared.len())]);
            Ok(bytes)
        }
    }
}

impl MemoryVolume {
    /// Install a regular file without reading its contents. The declared
    /// size counts against the same quota as a resident file. Every cold
    /// load must return exactly this many bytes or fail with
    /// [`FsError::Corrupted`]. A replacement preserves the inode and links.
    pub fn install_source(
        &mut self,
        path: &str,
        size: usize,
        source: Arc<dyn FileSource>,
    ) -> Result<(), FsError> {
        self.replace_version(path, size, || {
            Ok(FileData::deferred(size, source))
        })
        .map(|_| ())
    }

    /// Retain the checked source without loading or pinning its contents.
    /// Reads through this handle and [`Self::file_version`] share live
    /// buffers. The handle still refers to the original source after a
    /// replacement or unlink. Resident files return [`FsError::Unsupported`].
    pub fn file_source(&self, path: &str) -> Result<Arc<dyn FileSource>, FsError> {
        match self.file_data(self.resolve_regular_file(path)?)? {
            FileData::Deferred { source, .. } => Ok(source.clone()),
            FileData::Resident(_) => Err(FsError::Unsupported),
        }
    }

    fn file_data(&self, inode: InodeId) -> Result<&FileData, FsError> {
        match &self.node(inode)?.data {
            MemoryNodeData::File(data) => Ok(data),
            _ => Err(FsError::IsDirectory),
        }
    }

    /// Pin a file version for package parsing without copying its contents.
    /// Replacements or unlinking do not change or invalidate this snapshot.
    /// For deferred files the last reader releases the payload buffer.
    pub fn file_version(&self, path: &str) -> Result<Arc<Vec<u8>>, FsError> {
        self.file_data(self.resolve_regular_file(path)?)?.load()
    }

    // A worker refresh or a stale write check must never trigger I/O.
    // Uncached reads fall through to the ordinary descriptor dispatcher.
    pub(crate) fn cached_version(&self, inode: InodeId) -> Option<Arc<Vec<u8>>> {
        match self.file_data(inode).ok()? {
            FileData::Resident(data) => Some(data.clone()),
            FileData::Deferred { source, .. } => {
                source.ensure_live().ok()?;
                source.cache.lock().upgrade()
            }
        }
    }

    /// Borrow at most `limit` bytes of a regular file at `offset`.
    ///
    /// An empty request or an offset at or beyond EOF needs no I/O. An
    /// unlinked inode returns [`FsError::NotFound`]. Resident files are
    /// borrowed directly. For a deferred file the slice pins its buffer
    /// until the next mutation of the volume. Use [`Self::file_version`]
    /// to control the lifetime of a large buffer explicitly.
    pub fn regular_file_range(
        &self,
        inode: InodeId,
        offset: u64,
        limit: usize,
    ) -> Result<&[u8], FsError> {
        self.read_range(inode, offset, limit, None)
    }

    // A descriptor or a single read_file call can own the pin instead of
    // the whole volume. Always look up the current inode and source first.
    pub(crate) fn read_range<'a>(
        &'a self,
        inode: InodeId,
        offset: u64,
        limit: usize,
        mut pin: Option<&'a mut Option<Arc<Vec<u8>>>>,
    ) -> Result<&'a [u8], FsError> {
        let file = self.file_data(inode);
        if let Some(slot) = pin.as_deref_mut()
            && slot.is_some()
        {
            // Upgrade before dropping the old pin. This preserves a live
            // version across reads and releases a stale one before loading
            // a replacement, even after unlink or at the new EOF.
            *slot = match &file {
                Ok(FileData::Deferred { source, .. }) if !source.range_failed() => {
                    source.cache.lock().upgrade()
                }
                _ => None,
            };
        }
        self.borrow_file_range(inode, file?, offset, limit, pin)
    }

    // The desktop has already validated this leaf and its ancestry under
    // an immutable borrow. No descriptor pin may bypass source validation.
    pub(super) fn read_node_range<'a>(
        &'a self,
        node: &'a MemoryNode,
        offset: u64,
        limit: usize,
    ) -> Result<&'a [u8], FsError> {
        let MemoryNodeData::File(file) = &node.data else {
            return Err(FsError::IsDirectory);
        };
        self.borrow_file_range(node.metadata.inode, file, offset, limit, None)
    }

    fn borrow_file_range<'a>(
        &'a self,
        inode: InodeId,
        file: &'a FileData,
        offset: u64,
        limit: usize,
        pin: Option<&'a mut Option<Arc<Vec<u8>>>>,
    ) -> Result<&'a [u8], FsError> {
        if limit == 0 || offset >= file.len() as u64 {
            return Ok(&[]);
        }
        let bytes: &Arc<Vec<u8>> = match file {
            FileData::Resident(data) => data,
            FileData::Deferred { source, borrowed } => {
                source.ensure_live()?;
                match pin {
                    Some(Some(data)) => data,
                    Some(slot) => slot.insert(source.load()?),
                    None => borrowed.try_call_once(|| {
                        let data = source.load()?;
                        let mut pins = self.borrowed.lock();
                        pins.try_reserve(1).map_err(|_| FsError::NoSpace)?;
                        pins.push(inode);
                        Ok::<_, FsError>(data)
                    })?,
                }
            }
        };
        let start = offset as usize;
        Ok(&bytes[start..start + limit.min(bytes.len() - start)])
    }

    // An exclusive volume borrow proves that all slices returned directly
    // by regular_file_range have expired. Touch only the inodes it pinned.
    pub(super) fn release_borrows(&mut self) {
        for inode in self.borrowed.get_mut().drain(..) {
            if let Some(node) = self.nodes.get_mut(&inode)
                && let MemoryNodeData::File(FileData::Deferred { borrowed, .. }) = &mut node.data
            {
                *borrowed = Once::new();
            }
        }
    }
}

#[cfg(test)]
mod tests;
