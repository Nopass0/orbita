//! Size of a regular file and the blocks charged to its inode are distinct.
//! A reservation lives on this volume for the lifetime of the file. Neither
//! a name change, a short write nor detaching the last name should drop it.
use super::{BlockSize, FsError, InodeMetadata};

pub(super) enum FileChange {
    Write(usize),
    Resize(usize),
    Allocate { end: usize, keep_size: bool },
}

pub(super) struct Extent {
    pub size: usize,
    pub updates_mtime: bool,
    capacity: usize,
    retain_up_to: usize,
    pub blocks: u64,
}

impl Extent {
    // A write can reach the last allocated block without consuming its
    // full reservation. Keep that tail on COW, even if EOF and the end
    // of the reservation fall in the same block. Do not round ordinary
    // small files up to a full block or copy past their visible bytes.
    pub fn capacity_for(&self, data: &super::FileData) -> usize {
        match data {
            super::FileData::Resident(old) => {
                self.capacity.max(self.retain_up_to.min(old.capacity()))
            }
            _ => self.capacity,
        }
    }
}

impl FileChange {
    // Dense storage also reserves a possible gap before the requested range.
    // Use existing inode accounting rather than a second table per descriptor.
    pub(super) fn plan(self, old: InodeMetadata, unit: BlockSize) -> Result<Extent, FsError> {
        if !old.is_file() {
            return Err(FsError::IsDirectory);
        }
        let block = unit.as_u64();
        if block == 0 || old.blocks < old.size_bytes.div_ceil(block) {
            return Err(FsError::Corrupted);
        }
        let len = usize::try_from(old.size_bytes).map_err(|_| FsError::NoSpace)?;
        let (size, requested, keep) = match self {
            Self::Write(size) => (size, size, true),
            // Extending consumes the existing allocation. An explicit
            // truncation to the current size or below releases the tail.
            Self::Resize(size) => (size, size, size > len),
            Self::Allocate { end, keep_size } => {
                (if keep_size { len } else { end.max(len) }, end.max(len), true)
            }
        };
        let mut blocks = (requested as u64).div_ceil(block);
        if keep {
            blocks = blocks.max(old.blocks);
        }
        // The vector's length remains exactly the visible EOF. When a
        // snapshot forces COW, preserve the outstanding allocation as well.
        let capacity = if blocks > (size as u64).div_ceil(block) {
            let bytes = blocks.checked_mul(block).ok_or(FsError::NoSpace)?;
            usize::try_from(bytes).map_err(|_| FsError::NoSpace)?
        } else {
            requested
        };
        let retain_up_to = if keep {
            usize::try_from(blocks.saturating_mul(block)).unwrap_or(usize::MAX)
        } else {
            0
        };
        let updates_mtime = matches!(self, Self::Write(_)) || size != len;
        Ok(Extent { size, capacity, retain_up_to, blocks, updates_mtime })
    }
}

impl super::MemoryVolume {
    /// Reserve dense storage up to the exclusive byte offset `end`. A
    /// reservation belongs to this volume, not a persisted file version.
    /// The result is true only if the visible file length increased.
    pub fn allocate_file_at(
        &mut self,
        inode: super::InodeId,
        end: u64,
        keep_size: bool,
    ) -> Result<bool, FsError> {
        let meta = self.stat_inode(inode)?;
        if !meta.is_file() {
            return Err(FsError::IsDirectory);
        }
        if end <= meta.size_bytes {
            self.session_access(inode, true)?;
            return Ok(false);
        }
        let end = usize::try_from(end).map_err(|_| FsError::NoSpace)?;
        let change = FileChange::Allocate { end, keep_size };
        self.edit_file(inode, change, meta.size_bytes != 0, |_| {})?;
        Ok(!keep_size)
    }
}
