//! Bounded, session-scoped regular-file cursors over the live in-memory volume.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};
use crate::{FsError, InodeId, InodeMetadata, InodePermissions, MemoryVolume};

/// Shared number of open descriptors in one execution session.
/// The existing name preserves the C/Rust read descriptor limit.
pub const READ_DESCRIPTOR_LIMIT: usize = 16;

/// First token reserved by the C SDK for encoded pipe descriptors.
/// File tokens stay below this bound so `poll` can tell the two apart.
const SOCKET_FD_BASE: u64 = 0x3000_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    Append,
    ReadWrite,
}

/// One open file description shared by every descriptor returned from
/// [`ProcessFiles::dup`]. The cursor and access mode live here, so a
/// duplicate observes and moves the same position, as POSIX requires.
#[derive(Clone)]
struct Description {
    inode: InodeId,
    offset: Arc<AtomicU64>,
    access: Access,
    refs: u16,
}

/// A descriptor-scoped token that names one shared description.
#[derive(Clone, Copy)]
struct Entry {
    token: u64,
    description: usize,
    cloexec: bool,
}

/// Why a regular-file descriptor operation failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadDescriptorError {
    /// The descriptor is closed, stale, or not authorized for this operation.
    BadDescriptor,
    /// All slots are in use, or the token space is exhausted.
    Limit,
    /// The backing filesystem rejected the operation.
    Filesystem(FsError),
}

/// One active execution session's descriptors and a non-reused token source.
///
/// Fork clones the slots and shares cursors. The BSP serializes I/O.
#[derive(Clone)]
pub struct ProcessFiles {
    entries: [Option<Entry>; READ_DESCRIPTOR_LIMIT],
    descriptions: [Option<Description>; READ_DESCRIPTOR_LIMIT],
    next: u64,
}

impl ProcessFiles {
    /// Start with all slots free and the first positive token unused.
    pub const fn new() -> Self {
        Self {
            entries: [None; READ_DESCRIPTOR_LIMIT],
            descriptions: [const { None }; READ_DESCRIPTOR_LIMIT],
            next: 1,
        }
    }

    /// Close every descriptor. Retired tokens are never returned again.
    pub fn clear(&mut self) {
        self.entries.fill(None);
        self.descriptions.fill(None);
    }

    /// Open an existing regular file at offset zero without retaining its path.
    ///
    /// Returns a positive token, or an error without consuming a slot.
    pub fn open(&mut self, volume: &MemoryVolume, path: &str) -> Result<u64, ReadDescriptorError> {
        let inode = volume.resolve_regular_file(path).map_err(ReadDescriptorError::Filesystem)?;
        let (slot, description) = self.free_slots()?;
        Ok(self.install(slot, description, inode, Access::Read))
    }

    /// Create or truncate a regular file and start a write cursor at zero.
    ///
    /// A free descriptor and a fresh token are required before any mutation.
    /// Path failure consumes neither; an existing file keeps its inode, so
    /// pre-existing readers observe the truncation through their own cursor.
    pub fn create(
        &mut self, volume: &mut MemoryVolume, path: &str,
    ) -> Result<u64, ReadDescriptorError> {
        let (slot, description) = self.free_slots()?;
        let inode = volume.replace_regular_file(path, &[]).map_err(ReadDescriptorError::Filesystem)?;
        Ok(self.install(slot, description, inode, Access::Write))
    }

    /// Exclusively create a regular file and return a write descriptor at zero.
    ///
    /// If read_back is true, the descriptor also reads and seeks. An existing
    /// entry of any type is rejected without reopening or truncating it. Slot
    /// and token availability are checked before the filesystem can change.
    pub fn create_new_regular(
        &mut self, volume: &mut MemoryVolume, path: &str, read_back: bool,
    ) -> Result<u64, ReadDescriptorError> {
        self.create_new_regular_as(volume, path, read_back, (0, 0, 0))
    }

    /// Like [`Self::create_new_regular`], with trusted caller uid, gid and
    /// effective capabilities for the parent traversal and new inode owner.
    pub fn create_new_regular_as(
        &mut self, volume: &mut MemoryVolume, path: &str, read_back: bool,
        (uid, gid, caps): (u32, u32, u64),
    ) -> Result<u64, ReadDescriptorError> {
        let (slot, description) = self.free_slots()?;
        let inode = volume.create_regular_file_exclusive(path, uid, gid, caps)
            .map_err(ReadDescriptorError::Filesystem)?;
        let access = if read_back { Access::ReadWrite } else { Access::Write };
        Ok(self.install(slot, description, inode, access))
    }

    /// Open an existing regular file for sequential writing at offset zero.
    /// Does not create or truncate it and does not use append semantics.
    pub fn open_write(
        &mut self, volume: &MemoryVolume, path: &str,
    ) -> Result<u64, ReadDescriptorError> {
        let inode = volume.resolve_regular_file(path).map_err(ReadDescriptorError::Filesystem)?;
        let (slot, description) = self.free_slots()?;
        Ok(self.install(slot, description, inode, Access::Write))
    }

    /// Open an existing regular file for reading and writing at offset zero.
    pub fn open_readwrite(
        &mut self, volume: &MemoryVolume, path: &str,
    ) -> Result<u64, ReadDescriptorError> {
        let inode = volume.resolve_regular_file(path).map_err(ReadDescriptorError::Filesystem)?;
        let (slot, description) = self.free_slots()?;
        Ok(self.install(slot, description, inode, Access::ReadWrite))
    }

    /// Open an existing regular file for writing at its current end.
    ///
    /// Resolves the path once without creating or truncating it.
    /// Returns a token from the existing session budget.
    pub fn open_append(
        &mut self, volume: &MemoryVolume, path: &str,
    ) -> Result<u64, ReadDescriptorError> {
        let inode = volume.resolve_regular_file(path).map_err(ReadDescriptorError::Filesystem)?;
        let (slot, description) = self.free_slots()?;
        let offset = volume.regular_file_range(inode, 0, usize::MAX)
            .map_err(ReadDescriptorError::Filesystem)?.len() as u64;
        Ok(self.install_at(slot, description, inode, Access::Append, offset))
    }

    /// Open a regular file for append, creating an empty file if missing.
    ///
    /// The parent directory must exist. The operation never truncates an
    /// existing file, and a descriptor or token limit cannot create a new one.
    /// Returns a positive session token. Each write through it uses the
    /// current end of the same inode, not a saved path or opening length.
    pub fn open_append_or_create(
        &mut self, volume: &mut MemoryVolume, path: &str,
    ) -> Result<u64, ReadDescriptorError> {
        let (slot, description) = self.free_slots()?;
        let (inode, offset) = volume.open_or_create_regular_file(path)
            .map_err(ReadDescriptorError::Filesystem)?;
        Ok(self.install_at(slot, description, inode, Access::Append, offset))
    }

    /// Return the saved absolute position of an open write or append descriptor.
    ///
    /// This is initially zero for a truncating descriptor and the opening EOF
    /// for an append descriptor. Each successful write updates it
    /// to the end of that write; activity on other descriptors does not move it.
    /// This does not seek, inspect the backing inode, or change the cursor.
    pub fn write_position(&self, token: u64) -> Result<u64, ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (_, offset, access) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        if access == Access::Read {
            return Err(ReadDescriptorError::BadDescriptor);
        }
        Ok(offset)
    }

    /// Duplicate `token`, returning a token at least `minimum`.
    ///
    /// The new descriptor names the same open file description, so both
    /// share the cursor and access mode. Closing either one leaves the other
    /// usable; the description is released with its last descriptor.
    pub fn dup(&mut self, token: u64, minimum: u64) -> Result<u64, ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        if self.next >= SOCKET_FD_BASE || minimum >= SOCKET_FD_BASE {
            return Err(ReadDescriptorError::Limit);
        }
        let slot = self.entries.iter().position(Option::is_none)
            .ok_or(ReadDescriptorError::Limit)?;
        // Tokens are never reused, so any value at or above `next` is free.
        let next_token = self.next.max(minimum).max(1);
        if next_token > i64::MAX as u64 {
            return Err(ReadDescriptorError::Limit);
        }
        self.descriptions[description].as_mut()
            .ok_or(ReadDescriptorError::BadDescriptor)?.refs += 1;
        self.entries[slot] = Some(Entry { token: next_token, description, cloexec: false });
        self.next = next_token + 1;
        Ok(next_token)
    }

    /// Find the entry index and description index for a live token.
    fn locate(&self, token: u64) -> Result<(usize, usize), ReadDescriptorError> {
        let entry = self.entries.iter().position(|slot| slot.is_some_and(|entry| entry.token == token))
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        Ok((entry, self.entries[entry].map_or(0, |entry| entry.description)))
    }

    /// Read the shared cursor and access mode for a description index.
    fn description(&self, index: usize) -> Option<(InodeId, u64, Access)> {
        self.descriptions.get(index).and_then(Option::as_ref)
            .map(|description| (description.inode, description.offset.load(Ordering::Relaxed), description.access))
    }

    /// Store a new cursor for a description index.
    fn set_offset(&mut self, index: usize, offset: u64) {
        if let Some(description) = self.descriptions.get_mut(index).and_then(Option::as_mut) {
            description.offset.store(offset, Ordering::Relaxed);
        }
    }

    /// Find reusable entry/description slots without consuming anything.
    fn free_slots(&self) -> Result<(usize, usize), ReadDescriptorError> {
        if self.next >= SOCKET_FD_BASE {
            return Err(ReadDescriptorError::Limit);
        }
        let entry = self.entries.iter().position(Option::is_none).ok_or(ReadDescriptorError::Limit)?;
        let description = self.descriptions.iter().position(Option::is_none)
            .ok_or(ReadDescriptorError::Limit)?;
        Ok((entry, description))
    }

    /// Install a descriptor in already checked vacant slots.
    fn install(&mut self, slot: usize, description: usize, inode: InodeId, access: Access) -> u64 {
        self.install_at(slot, description, inode, access, 0)
    }

    /// Install at an initial absolute offset after open succeeds.
    fn install_at(
        &mut self, slot: usize, description: usize, inode: InodeId, access: Access, offset: u64,
    ) -> u64 {
        let token = self.next;
        self.next += 1;
        self.descriptions[description] = Some(Description { inode, offset: Arc::new(AtomicU64::new(offset)), access, refs: 1 });
        self.entries[slot] = Some(Entry { token, description, cloexec: false });
        token
    }

    /// Write bytes at the sequential cursor, or at current EOF for append.
    /// A successful call returns the byte count; errors preserve file and cursor.
    ///
    /// Read-only and retired tokens are rejected. Errors leave the cursor
    /// and bytes unchanged. This first mode allows no sparse writes or seek.
    pub fn write(
        &mut self, volume: &mut MemoryVolume, token: u64, bytes: &[u8],
    ) -> Result<usize, ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, saved_offset, access) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        if access == Access::Read {
            return Err(ReadDescriptorError::BadDescriptor);
        }
        let offset = if access == Access::Append {
            volume.regular_file_range(inode, 0, usize::MAX)
                .map_err(ReadDescriptorError::Filesystem)?.len() as u64
        } else {
            saved_offset
        };
        let next = offset.checked_add(bytes.len() as u64)
            .filter(|next| *next <= i64::MAX as u64)
            .ok_or(ReadDescriptorError::Filesystem(FsError::InvalidPath))?;
        volume.write_regular_file(inode, offset, bytes)
            .map_err(ReadDescriptorError::Filesystem)?;
        self.set_offset(description, next);
        Ok(bytes.len())
    }

    /// Return up to `capacity` bytes from the descriptor's current offset.
    ///
    /// EOF is an empty slice, a failure leaves the offset unchanged, and
    /// each positive read advances exactly by the returned byte count. As
    /// the volume does not retain unlinked objects, unlink invalidates reads.
    pub fn read<'a>(
        &mut self, volume: &'a MemoryVolume, token: u64, capacity: usize,
    ) -> Result<&'a [u8], ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, offset, access) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        if !matches!(access, Access::Read | Access::ReadWrite) {
            return Err(ReadDescriptorError::BadDescriptor);
        }
        let bytes = volume.regular_file_range(inode, offset, capacity)
            .map_err(ReadDescriptorError::Filesystem)?;
        // A positive read is bounded by the length of the backing byte slice.
        let next = offset.checked_add(bytes.len() as u64)
            .ok_or(ReadDescriptorError::Filesystem(FsError::Unsupported))?;
        self.set_offset(description, next);
        Ok(bytes)
    }

    /// Reposition a live read descriptor relative to start, cursor or EOF.
    /// Invalid offsets preserve its previous position.
    pub fn seek(&mut self, volume: &MemoryVolume, token: u64, delta: i64, origin: u64) -> Result<u64, ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, offset, access) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        if !matches!(access, Access::Read | Access::ReadWrite) {
            return Err(ReadDescriptorError::BadDescriptor);
        }
        let invalid = ReadDescriptorError::Filesystem(FsError::InvalidPath);
        let base = match origin {
            0 => 0,
            1 => offset,
            2 => volume.regular_file_range(inode, 0, usize::MAX)
                .map_err(ReadDescriptorError::Filesystem)?.len() as u64,
            _ => return Err(invalid),
        };
        let next = base.checked_add_signed(delta).filter(|v| *v <= i64::MAX as u64).ok_or(invalid)?;
        self.set_offset(description, next);
        Ok(next)
    }

    /// Resize the regular file behind a writable descriptor.
    ///
    /// Read-only tokens are rejected. The descriptor cursor is not clamped:
    /// a later write beyond EOF grows the file again, matching POSIX.
    pub fn truncate(
        &mut self, volume: &mut MemoryVolume, token: u64, size: u64,
    ) -> Result<(), ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, _, access) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        if access == Access::Read {
            return Err(ReadDescriptorError::BadDescriptor);
        }
        volume.truncate_inode(inode, size).map_err(ReadDescriptorError::Filesystem)
    }

    /// Flush the regular file behind any live descriptor.
    pub fn flush(
        &mut self, volume: &mut MemoryVolume, token: u64,
    ) -> Result<(), ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, _, _) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        volume.flush_inode(inode).map_err(ReadDescriptorError::Filesystem)
    }

    /// Metadata of the file behind any live descriptor.
    pub fn stat(
        &self, volume: &MemoryVolume, token: u64,
    ) -> Result<InodeMetadata, ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, _, _) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        volume.stat_inode(inode).map_err(ReadDescriptorError::Filesystem)
    }

    /// Change permissions through any live descriptor.
    pub fn chmod(
        &mut self, volume: &mut MemoryVolume, token: u64, mode: u32,
    ) -> Result<(), ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, _, _) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        volume.set_permissions_inode(inode, InodePermissions(mode as u16))
            .map_err(ReadDescriptorError::Filesystem)
    }

    /// Store owner/group ids through any live descriptor.
    pub fn chown(
        &mut self, volume: &mut MemoryVolume, token: u64, uid: u32, gid: u32,
    ) -> Result<(), ReadDescriptorError> {
        let (_, description) = self.locate(token)?;
        let (inode, _, _) = self.description(description)
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        volume.set_owner_inode(inode, uid, gid)
            .map_err(ReadDescriptorError::Filesystem)
    }

    /// Return close-on-exec and POSIX access flags, optionally updating the former.
    pub fn flags(&mut self, token: u64, set: Option<bool>) -> Result<u64, ReadDescriptorError> {
        let (i, d) = self.locate(token)?;
        let entry = self.entries[i].as_mut().unwrap();
        if let Some(value) = set { entry.cloexec = value; }
        let mode = match self.descriptions[d].as_ref().unwrap().access {
            Access::Read => 0, Access::Write => 1, Access::Append => 0x401, Access::ReadWrite => 2,
        };
        Ok(mode | if entry.cloexec { 0x80000 } else { 0 })
    }

    /// Close marked descriptors after successful image replacement.
    pub fn exec(&mut self, mut closed: impl FnMut(InodeId)) {
        for entry in self.entries.into_iter().flatten().filter(|e| e.cloexec) {
            closed(self.descriptions[entry.description].as_ref().unwrap().inode);
            let _ = self.close(entry.token);
        }
    }

    /// Close an open token and release its slot; repeated close is an error.
    /// The shared description survives while another duplicate still uses it.
    pub fn close(&mut self, token: u64) -> Result<(), ReadDescriptorError> {
        let index = self.entries.iter().position(|slot| slot.is_some_and(|entry| entry.token == token))
            .ok_or(ReadDescriptorError::BadDescriptor)?;
        let entry = self.entries[index].take().ok_or(ReadDescriptorError::BadDescriptor)?;
        let last = if let Some(description) = self.descriptions[entry.description].as_mut() {
            description.refs = description.refs.saturating_sub(1);
            description.refs == 0
        } else {
            true
        };
        if last {
            self.descriptions[entry.description] = None;
        }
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
    fn exec_retains_shared_offset_and_independent_descriptor_flags() {
        let mut volume = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        volume.replace_file_path("/source", b"abc").unwrap();
        let mut parent = ProcessFiles::new();
        let fd = parent.open_readwrite(&volume, "/source").unwrap();
        parent.flags(fd, Some(true)).unwrap();
        let mut child = parent.clone();
        let copy = child.dup(fd, 0).unwrap();
        assert_eq!(child.flags(copy, None), Ok(2));
        let mut n = 0;
        child.exec(|_| n += 1);
        assert_eq!(n, 1);
        assert_eq!(child.read(&volume, fd, 1), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(child.read(&volume, copy, 1).unwrap(), b"a");
        assert_eq!(parent.read(&volume, fd, 1).unwrap(), b"b");
        assert_eq!(parent.flags(fd, Some(false)), Ok(2));
        parent.exec(|_| panic!());
    }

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
    fn volume() -> MemoryVolume {
        MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] })
    }

    #[test]
    fn truncate_and_flush_follow_descriptor_access() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        volume.replace_file_path("/source", b"abcdef").unwrap();
        let reader = files.open(&volume, "/source").unwrap();
        let writer = files.open_append(&volume, "/source").unwrap();
        assert_eq!(files.truncate(&mut volume, reader, 2),
                   Err(ReadDescriptorError::BadDescriptor));
        files.truncate(&mut volume, writer, 3).unwrap();
        assert_eq!(volume.read_file_path("/source").unwrap(), b"abc");
        files.flush(&mut volume, reader).unwrap();
        files.flush(&mut volume, writer).unwrap();
        files.close(reader).unwrap();
        assert_eq!(files.flush(&mut volume, reader), Err(ReadDescriptorError::BadDescriptor));
    }

    #[test]
    fn create_truncates_in_place_and_writes_at_an_independent_cursor() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        volume.replace_file_path("/file", b"previous").unwrap();
        let inode = volume.resolve_regular_file("/file").unwrap();
        let reader = files.open(&volume, "/file").unwrap();
        assert_eq!(files.read(&volume, reader, 2).unwrap(), b"pr");

        let writer = files.create(&mut volume, "/file").unwrap();
        assert_eq!(volume.resolve_regular_file("/file"), Ok(inode));
        assert!(files.read(&volume, reader, 64).unwrap().is_empty());
        assert_eq!(files.write(&mut volume, writer, &[b'a', 0]), Ok(2));
        assert_eq!(files.write(&mut volume, writer, &[]), Ok(0));
        assert_eq!(files.write(&mut volume, writer, &[0xff, b'z']), Ok(2));
        assert_eq!(files.read(&volume, reader, 64).unwrap(), &[0xff, b'z']);
        let fresh = files.create(&mut volume, "/new").unwrap();
        assert_eq!(files.write(&mut volume, fresh, b"new"), Ok(3));
        assert_eq!(volume.read_file_path("/new").unwrap(), b"new");

        assert_eq!(files.write(&mut volume, reader, b"denied"), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(files.seek(&volume, writer, 0, 0), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(files.read(&volume, writer, 1), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(volume.read_file_path("/file").unwrap(), &[b'a', 0, 0xff, b'z']);
    }

    #[test]
    fn failed_write_preserves_bytes_and_position_and_never_retargets_unlinked_inode() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        let writer = files.create(&mut volume, "/file").unwrap();
        assert_eq!(files.write(&mut volume, writer, b"abcd"), Ok(4));
        volume.append_file_path("/file", b"TAIL", false).unwrap();
        assert_eq!(files.write(&mut volume, writer, &[7; 16 * 1024]),
            Err(ReadDescriptorError::Filesystem(FsError::NoSpace)));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"abcdTAIL");
        // Writes at the same cursor after the failure, without replacing the suffix.
        assert_eq!(files.write(&mut volume, writer, b"xx"), Ok(2));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"abcdxxIL");
        volume.replace_file_path("/file", b"cut").unwrap();
        assert_eq!(files.write(&mut volume, writer, b"y"),
            Err(ReadDescriptorError::Filesystem(FsError::InvalidPath)));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"cut");
        volume.replace_file_path("/file", b"12345678").unwrap();
        assert_eq!(files.write(&mut volume, writer, b"z"), Ok(1));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"123456z8");

        volume.rename_path("/file", "/moved").unwrap();
        assert_eq!(files.write(&mut volume, writer, b"!"), Ok(1));
        assert_eq!(volume.read_file_path("/moved").unwrap(), b"123456z!");
        volume.remove_path("/moved").unwrap();
        let replacement = files.create(&mut volume, "/moved").unwrap();
        assert_eq!(files.write(&mut volume, writer, b"lost"),
            Err(ReadDescriptorError::Filesystem(FsError::NotFound)));
        assert_eq!(files.write(&mut volume, replacement, b"ok"), Ok(2));
        assert_eq!(volume.read_file_path("/moved").unwrap(), b"ok");
        files.clear();
        assert_eq!(files.write(&mut volume, replacement, &[]), Err(ReadDescriptorError::BadDescriptor));
    }

    #[test]
    fn append_uses_current_eof_and_never_reopens_a_name() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        assert_eq!(files.open_append(&volume, "/absent"), Err(ReadDescriptorError::Filesystem(FsError::NotFound)));
        assert_eq!(files.open_append(&volume, "/"), Err(ReadDescriptorError::Filesystem(FsError::IsDirectory)));
        volume.replace_file_path("/file", b"base").unwrap();
        let a = files.open_append(&volume, "/file").unwrap();
        let b = files.open_append(&volume, "/file").unwrap();
        assert_eq!(files.write(&mut volume, a, b""), Ok(0));
        assert_eq!(files.write(&mut volume, a, b"A"), Ok(1));
        assert_eq!(files.write(&mut volume, b, b"B"), Ok(1));
        assert_eq!(files.write(&mut volume, a, b"C"), Ok(1));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"baseABC");
        assert_eq!(files.seek(&volume, a, 0, 0), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(files.read(&volume, a, 1), Err(ReadDescriptorError::BadDescriptor));
        volume.replace_file_path("/file", b"short").unwrap();
        assert_eq!(files.write(&mut volume, b, &[7; 16384]), Err(ReadDescriptorError::Filesystem(FsError::NoSpace)));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"short");
        volume.rename_path("/file", "/moved").unwrap();
        assert_eq!(files.write(&mut volume, a, b"D"), Ok(1));
        assert_eq!(volume.read_file_path("/moved").unwrap(), b"shortD");
        volume.remove_path("/moved").unwrap();
        volume.replace_file_path("/moved", b"replacement").unwrap();
        assert_eq!(files.write(&mut volume, a, b"E"), Err(ReadDescriptorError::Filesystem(FsError::NotFound)));
        assert_eq!(volume.read_file_path("/moved").unwrap(), b"replacement");
        files.clear();
        assert_eq!(files.write(&mut volume, b, b""), Err(ReadDescriptorError::BadDescriptor));
    }

    #[test]
    fn append_or_create_preserves_existing_inode_and_obeys_current_eof() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        assert_eq!(files.open_append_or_create(&mut volume, "/absent/file"),
            Err(ReadDescriptorError::Filesystem(FsError::NotFound)));
        volume.create_dir_all("/dir").unwrap();
        assert_eq!(files.open_append_or_create(&mut volume, "/dir"),
            Err(ReadDescriptorError::Filesystem(FsError::IsDirectory)));
        assert_eq!(files.next, 1);

        let first = files.open_append_or_create(&mut volume, "/new").unwrap();
        let inode = volume.resolve_regular_file("/new").unwrap();
        assert_eq!(volume.read_file_path("/new").unwrap(), b"");
        assert_eq!(files.write_position(first), Ok(0));
        assert_eq!(files.write(&mut volume, first, b"first"), Ok(5));
        let second = files.open_append_or_create(&mut volume, "/new").unwrap();
        assert_eq!(volume.resolve_regular_file("/new").unwrap(), inode);
        assert_eq!(volume.read_file_path("/new").unwrap(), b"first");
        assert_eq!(files.write_position(second), Ok(5));
        assert_eq!(files.write(&mut volume, second, b"+second"), Ok(7));
        assert_eq!(files.write_position(first), Ok(5));
        assert_eq!(files.write_position(second), Ok(12));
        assert_eq!(files.write(&mut volume, first, &[7; 16384]),
            Err(ReadDescriptorError::Filesystem(FsError::NoSpace)));
        assert_eq!(files.write_position(first), Ok(5));
        assert_eq!(files.write(&mut volume, first, b"!"), Ok(1));
        assert_eq!(files.write_position(first), Ok(13));
        assert_eq!(files.write_position(second), Ok(12));
        assert_eq!(volume.read_file_path("/new").unwrap(), b"first+second!");
        assert_eq!(files.read(&volume, second, 1), Err(ReadDescriptorError::BadDescriptor));
        let reader = files.open(&volume, "/new").unwrap();
        assert_eq!(files.write_position(reader), Err(ReadDescriptorError::BadDescriptor));
        files.close(second).unwrap();
        assert_eq!(files.write_position(second), Err(ReadDescriptorError::BadDescriptor));
    }

    #[test]
    fn invalid_path_and_descriptor_limit_cannot_truncate_or_create() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        volume.create_dir_all("/dir").unwrap();
        volume.replace_file_path("/file", b"keep").unwrap();
        assert_eq!(files.create(&mut volume, "/absent/file"),
            Err(ReadDescriptorError::Filesystem(FsError::NotFound)));
        assert_eq!(files.create(&mut volume, "/dir"),
            Err(ReadDescriptorError::Filesystem(FsError::IsDirectory)));
        assert_eq!(files.next, 1);
        let token = files.open(&volume, "/file").unwrap();
        for _ in 1..READ_DESCRIPTOR_LIMIT {
            files.open(&volume, "/file").unwrap();
        }
        assert_eq!(files.create(&mut volume, "/file"), Err(ReadDescriptorError::Limit));
        assert_eq!(files.create(&mut volume, "/new"), Err(ReadDescriptorError::Limit));
        assert_eq!(files.open_append_or_create(&mut volume, "/new"), Err(ReadDescriptorError::Limit));
        assert_eq!(volume.read_file_path("/file").unwrap(), b"keep");
        assert_eq!(volume.resolve_regular_file("/new"), Err(FsError::NotFound));
        files.close(token).unwrap();
        let writer = files.create(&mut volume, "/file").unwrap();
        assert!(writer > token);
        assert_eq!(volume.read_file_path("/file").unwrap(), b"");
        files.close(writer).unwrap();
        files.next = i64::MAX as u64 + 1;
        assert_eq!(files.create(&mut volume, "/new"), Err(ReadDescriptorError::Limit));
        assert_eq!(volume.resolve_regular_file("/new"), Err(FsError::NotFound));
        files.next = SOCKET_FD_BASE;
        assert_eq!(files.open(&volume, "/file"), Err(ReadDescriptorError::Limit));
        assert_eq!(volume.resolve_regular_file("/new"), Err(FsError::NotFound));
    }

    #[test]
    fn exclusive_create_never_reopens_an_existing_entry() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        volume.create_dir_all("/folder").unwrap();
        volume.replace_file_path("/saved", b"unchanged").unwrap();
        volume.create_symlink_path("/link", "/missing").unwrap();
        for path in ["/folder", "/saved", "/link"] {
            assert_eq!(files.create_new_regular(&mut volume, path, false),
                Err(ReadDescriptorError::Filesystem(FsError::AlreadyExists)));
        }
        assert_eq!(files.next, 1);
        assert_eq!(volume.read_file_path("/saved").unwrap(), b"unchanged");
        assert_eq!(volume.read_link_path("/link").unwrap(), "/missing");
        assert_eq!(volume.resolve_regular_file("/missing"), Err(FsError::NotFound));

        let writer = files.create_new_regular(&mut volume, "/new", true).unwrap();
        assert_eq!(writer, 1);
        assert_eq!(files.write_position(writer), Ok(0));
        files.write(&mut volume, writer, b"\x00\x7f\xff").unwrap();
        assert_eq!(files.seek(&volume, writer, 0, 0), Ok(0));
        assert_eq!(files.read(&volume, writer, 8).unwrap(), b"\x00\x7f\xff");
        assert_eq!(files.create_new_regular(&mut volume, "/new", false),
            Err(ReadDescriptorError::Filesystem(FsError::AlreadyExists)));
        files.close(writer).unwrap();
        assert_eq!(volume.read_file_path("/new").unwrap(), b"\x00\x7f\xff");
    }

    #[test]
    fn exclusive_creation_uses_parent_permissions_and_caller_ownership() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        volume.create_dir_all("/owned").unwrap();
        volume.set_owner_path("/owned", 1000, 31).unwrap();
        volume.set_permissions_path("/owned", InodePermissions(0o700)).unwrap();
        let lack = files.create_new_regular_as(&mut volume, "/owned/record", false, (2000, 77, 0));
        assert_eq!(lack, Err(ReadDescriptorError::Filesystem(FsError::PermissionDenied)));
        assert_eq!(volume.resolve_regular_file("/owned/record"), Err(FsError::NotFound));
        let token = files.create_new_regular_as(&mut volume, "/owned/record", true, (1000, 31, 0)).unwrap();
        let metadata = volume.stat_path("/owned/record").unwrap();
        assert_eq!((metadata.uid, metadata.gid), (1000, 31));
        assert_eq!(files.write_position(token), Ok(0));
    }

    #[test]
    fn exclusive_create_does_not_allocate_when_descriptors_are_full() {
        let mut volume = volume();
        let mut files = ProcessFiles::new();
        let first = files.create_new_regular(&mut volume, "/owned", false).unwrap();
        assert_eq!(files.read(&volume, first, 1), Err(ReadDescriptorError::BadDescriptor));
        for _ in 1..READ_DESCRIPTOR_LIMIT { files.open(&volume, "/owned").unwrap(); }
        assert_eq!(files.create_new_regular(&mut volume, "/other", true), Err(ReadDescriptorError::Limit));
        assert_eq!(volume.resolve_regular_file("/other"), Err(FsError::NotFound));
    }

    #[test]
    fn duplicate_shares_one_cursor_and_survives_the_original_close() {
        let mut volume = volume();
        volume.replace_file_path("/source", b"abcdef").unwrap();
        let mut files = ProcessFiles::new();
        let reader = files.open(&volume, "/source").unwrap();
        assert_eq!(files.read(&volume, reader, 2).unwrap(), b"ab");
        let duplicate = files.dup(reader, 0).unwrap();
        assert!(duplicate > reader);
        assert_eq!(files.read(&volume, duplicate, 1).unwrap(), b"c");
        assert_eq!(files.read(&volume, reader, 1).unwrap(), b"d");
        assert_eq!(files.seek(&volume, reader, 0, 0), Ok(0));
        assert_eq!(files.read(&volume, duplicate, 1).unwrap(), b"a");
        files.close(duplicate).unwrap();
        assert_eq!(files.read(&volume, reader, 1).unwrap(), b"b");
        assert_eq!(files.close(duplicate), Err(ReadDescriptorError::BadDescriptor));

        let far = files.dup(reader, 100).unwrap();
        assert!(far >= 100);
        assert_eq!(files.dup(reader, SOCKET_FD_BASE), Err(ReadDescriptorError::Limit));
        assert_eq!(files.dup(reader, u64::MAX), Err(ReadDescriptorError::Limit));
        files.close(reader).unwrap();
        assert_eq!(files.read(&volume, far, 1).unwrap(), b"c");
        assert_eq!(files.read(&volume, reader, 1), Err(ReadDescriptorError::BadDescriptor));
        assert_eq!(files.dup(reader, 0), Err(ReadDescriptorError::BadDescriptor));
        files.close(far).unwrap();
    }

    #[test]
    fn chown_records_owner_and_leaves_unspecified_fields() {
        let mut volume = volume();
        volume.replace_file_path("/source", b"x").unwrap();
        assert_eq!((volume.stat_path("/source").unwrap().uid,
                    volume.stat_path("/source").unwrap().gid), (0, 0));
        let mut files = ProcessFiles::new();
        let token = files.open(&volume, "/source").unwrap();
        files.chown(&mut volume, token, 7, 9).unwrap();
        let metadata = files.stat(&volume, token).unwrap();
        assert_eq!((metadata.uid, metadata.gid), (7, 9));
        files.chown(&mut volume, token, u32::MAX, 11).unwrap();
        let metadata = files.stat(&volume, token).unwrap();
        assert_eq!((metadata.uid, metadata.gid), (7, 11));
        files.chown(&mut volume, token, 3, u32::MAX).unwrap();
        let metadata = volume.stat_path("/source").unwrap();
        assert_eq!((metadata.uid, metadata.gid), (3, 11));
        volume.set_owner_path("/source", 5, 6).unwrap();
        let metadata = volume.stat_path("/source").unwrap();
        assert_eq!((metadata.uid, metadata.gid), (5, 6));
        assert_eq!(files.chown(&mut volume, token + 100, 1, 1),
                   Err(ReadDescriptorError::BadDescriptor));
    }

    #[test]
    fn duplicate_shares_the_write_cursor_and_consumes_an_entry() {
        let mut volume = volume();
        volume.replace_file_path("/source", b"abcdef").unwrap();
        let mut files = ProcessFiles::new();
        let writer = files.open_readwrite(&volume, "/source").unwrap();
        let duplicate = files.dup(writer, 3).unwrap();
        assert!(duplicate >= 3);
        assert_eq!(files.write(&mut volume, writer, b"XY"), Ok(2));
        assert_eq!(files.write_position(writer), Ok(2));
        assert_eq!(files.write_position(duplicate), Ok(2));
        assert_eq!(volume.read_file_path("/source").unwrap(), b"XYcdef");
        assert_eq!(files.read(&volume, duplicate, 1).unwrap(), b"c");
        assert_eq!(files.write_position(writer), Ok(3));

        // writer and its first duplicate already occupy two of the sixteen slots.
        for _ in 2..READ_DESCRIPTOR_LIMIT {
            files.dup(writer, 0).unwrap();
        }
        assert_eq!(files.dup(writer, 0), Err(ReadDescriptorError::Limit));
        files.clear();
        assert_eq!(files.write_position(writer), Err(ReadDescriptorError::BadDescriptor));
    }

}
