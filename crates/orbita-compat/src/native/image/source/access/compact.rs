//! A small client selected on the immutable boot volume. The private reader
//! and the linked process borrow the same bytes, never a pathname reopened
//! as a mutable home file. Only activation is allowed to transfer payload.
use super::{Arc, FsError, MemoryVolume, Vec, selected_source};
use orbita_fs::FileSource;

/// Smallest file offered by the USB program catalog. At exactly one MiB
/// the independent large-file reader takes over.
pub const MIN_COMPACT_FILE: usize = 4096;

/// A single-use snapshot tied to the original boot inode and login epoch.
/// No cache, extracted copy or startup record is retained between launches.
pub struct CompactFile {
    file: Arc<dyn FileSource>,
    bytes: Arc<Vec<u8>>,
    epoch: (usize, u64),
    inode: orbita_fs::InodeId,
}

impl CompactFile {
    /// Transfer one exact range only after checking the user's selection
    /// against both the current file and the boot catalog.
    pub fn read(
        fs: &mut MemoryVolume, uid: u32, path: &str, selected: Arc<dyn FileSource>,
        boot: &Arc<dyn FileSource>,
    ) -> Result<Self, FsError> {
        let current = selected_source(fs, uid, path)?;
        if !Arc::ptr_eq(&current, &selected) || !Arc::ptr_eq(&current, boot) {
            return Err(FsError::PermissionDenied);
        }
        let len = current.range_len().ok_or(FsError::Unsupported)?;
        if !(MIN_COMPACT_FILE..crate::MAX_FILE).contains(&len) {
            return Err(FsError::Unsupported);
        }
        let epoch = fs.desktop_epoch();
        let inode = fs.metadata_literal_file(path)?.inode;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| FsError::NoSpace)?;
        bytes.resize(len, 0);
        if current.read_at(0, &mut bytes)? != len || current.range_failed() {
            return Err(FsError::Corrupted);
        }
        Ok(Self { file: selected, bytes: Arc::new(bytes), epoch, inode })
    }

    /// Same immutable allocation for reader input and program pages.
    pub fn bytes(&self) -> Arc<Vec<u8>> {
        self.bytes.clone()
    }

    /// Recheck before and after the isolated reader and at first dispatch.
    /// This is strictly metadata-only, including after a revoked mount.
    pub fn authorize(
        &self, fs: &mut MemoryVolume, uid: u32, path: &str, version: &Arc<Vec<u8>>,
        boot: &Arc<dyn FileSource>,
    ) -> Result<(), FsError> {
        if self.epoch != fs.desktop_epoch()
            || !Arc::ptr_eq(version, &self.bytes)
            || !Arc::ptr_eq(boot, &self.file)
            || fs.metadata_literal_file(path)?.inode != self.inode
            || !Arc::ptr_eq(&selected_source(fs, uid, path)?, &self.file)
            || self.file.range_len() != Some(version.len())
        {
            return Err(FsError::PermissionDenied);
        }
        Ok(())
    }
}
