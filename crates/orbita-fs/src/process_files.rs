//! Bounded, session-scoped read cursors over the live in-memory volume.

use crate::{FsError, InodeId, MemoryVolume};

/// Number of simultaneously open read descriptors in one execution session.
pub const READ_DESCRIPTOR_LIMIT: usize = 16;

#[derive(Clone, Copy)]
struct ReadEntry {
    token: u64,
    inode: InodeId,
    offset: u64,
}

/// Why a read-descriptor operation failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadDescriptorError {
    /// The descriptor is closed, stale or not in the current session.
    BadDescriptor,
    /// All slots are in use, or the token space is exhausted.
    Limit,
    /// The backing filesystem rejected the operation.
    Filesystem(FsError),
}

/// One active execution session's descriptors and a non-reused token source.
///
/// The kernel currently runs one synchronous ring-3 guest at a time. It
/// must clear this table whenever ownership of the active guest changes.
/// The table is volume-local; clearing it does not reset token allocation.
pub struct ProcessFiles {
    entries: [Option<ReadEntry>; READ_DESCRIPTOR_LIMIT],
    next: u64,
}

impl ProcessFiles {
    /// Start with all slots free and the first positive token unused.
    pub const fn new() -> Self {
        Self { entries: [None; READ_DESCRIPTOR_LIMIT], next: 1 }
    }

    /// Close every descriptor. Retired tokens are never returned again.
    pub fn clear(&mut self) {
        self.entries.fill(None);
    }

    /// Open an existing regular file at offset zero without retaining its path.
    ///
    /// Returns a positive token, or an error without consuming a slot.
    pub fn open(&mut self, volume: &MemoryVolume, path: &str) -> Result<u64, ReadDescriptorError> {
        let inode = volume.resolve_regular_file(path).map_err(ReadDescriptorError::Filesystem)?;
        let Some(slot) = self.entries.iter_mut().find(|entry| entry.is_none()) else {
            return Err(ReadDescriptorError::Limit);
        };
        if self.next > i64::MAX as u64 {
            return Err(ReadDescriptorError::Limit);
        }
        let token = self.next;
        self.next += 1;
        *slot = Some(ReadEntry { token, inode, offset: 0 });
        Ok(token)
    }

    /// Return up to `capacity` bytes from the descriptor's current offset.
    ///
    /// EOF is an empty slice, a failure leaves the offset unchanged, and
    /// each positive read advances exactly by the returned byte count. As
    /// the volume does not retain unlinked objects, unlink invalidates reads.
    pub fn read<'a>(
        &mut self, volume: &'a MemoryVolume, token: u64, capacity: usize,
    ) -> Result<&'a [u8], ReadDescriptorError> {
        let entry = self.entries.iter_mut().flatten().find(|entry| entry.token == token)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        let bytes = volume.regular_file_range(entry.inode, entry.offset, capacity)
            .map_err(ReadDescriptorError::Filesystem)?;
        // A positive read is bounded by the length of the backing byte slice.
        entry.offset = entry.offset.checked_add(bytes.len() as u64)
            .ok_or(ReadDescriptorError::Filesystem(FsError::Unsupported))?;
        Ok(bytes)
    }

    /// Reposition a live read descriptor relative to start, cursor or EOF.
    /// Invalid offsets preserve its previous position.
    pub fn seek(&mut self, volume: &MemoryVolume, token: u64, delta: i64, origin: u64) -> Result<u64, ReadDescriptorError> {
        let entry = self.entries.iter_mut().flatten().find(|entry| entry.token == token)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        let invalid = ReadDescriptorError::Filesystem(FsError::InvalidPath);
        let base = match origin {
            0 => 0,
            1 => entry.offset,
            2 => volume.regular_file_range(entry.inode, 0, usize::MAX)
                .map_err(ReadDescriptorError::Filesystem)?.len() as u64,
            _ => return Err(invalid),
        };
        let next = base.checked_add_signed(delta).filter(|v| *v <= i64::MAX as u64).ok_or(invalid)?;
        entry.offset = next;
        Ok(next)
    }

    /// Close an open token and release its slot; repeated close is an error.
    pub fn close(&mut self, token: u64) -> Result<(), ReadDescriptorError> {
        let entry = self.entries.iter_mut().find(|slot| slot.is_some_and(|entry| entry.token == token))
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        *entry = None;
        Ok(())
    }
}

impl Default for ProcessFiles {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockSize, FsCapabilities, VolumeId};

    #[test]
    fn descriptors_have_independent_positions_and_reset_without_reusing_tokens() {
        let mut volume = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        volume.replace_file_path("/source", &[0, 255, 7, 42]).unwrap();
        let mut table = ProcessFiles::new();
        let tokens: alloc::vec::Vec<_> = (0..READ_DESCRIPTOR_LIMIT)
            .map(|_| table.open(&volume, "/source").unwrap()).collect();
        assert_eq!(table.open(&volume, "/source"), Err(ReadDescriptorError::Limit));
        assert_eq!(table.read(&volume, tokens[0], 2).unwrap(), &[0, 255]);
        assert_eq!(table.read(&volume, tokens[1], 3).unwrap(), &[0, 255, 7]);
        assert_eq!(table.read(&volume, tokens[0], 18).unwrap(), &[7, 42]);
        assert!(table.read(&volume, tokens[0], 1).unwrap().is_empty());
        assert_eq!(table.seek(&volume, tokens[0], -2, 2), Ok(2));
        assert!(table.seek(&volume, tokens[0], i64::MIN, 1).is_err());
        assert_eq!(table.seek(&volume, tokens[0], 0, 1), Ok(2));
        assert_eq!(table.read(&volume, tokens[0], 1).unwrap(), &[7]);
        table.close(tokens[0]).unwrap();
        assert_eq!(table.seek(&volume, tokens[0], 0, 0), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(table.close(tokens[0]), Err(ReadDescriptorError::BadDescriptor));
        let reopened = table.open(&volume, "/source").unwrap();
        assert!(!tokens.contains(&reopened));
        assert_eq!(table.read(&volume, reopened, 1).unwrap(), &[0]);
        table.clear();
        let next = table.open(&volume, "/source").unwrap();
        assert!(next > reopened);
        assert_eq!(table.read(&volume, tokens[1], 1), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(table.read(&volume, next, 1).unwrap(), &[0]);
    }
}
