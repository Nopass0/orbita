//! Bind the system archive and the small authenticated index to the two
//! immutable nodes installed by this boot. Do not load the archive here.
use super::{INDEX, LIBRARIES};
use alloc::sync::{Arc, Weak};
use orbita_fs::{FileSource, FsError, MemoryVolume};
use orbita_linux_abi::{ARCHIVE_INDEX_BYTES, VOLUME_BYTES};
use orbita_platform::log_record_fmt;

type File = Arc<dyn FileSource>;

pub(super) struct System {
    pub(super) archive: Weak<dyn FileSource>,
    pub(super) index: Weak<dyn FileSource>,
}

impl System {
    pub(crate) fn open(&self, fs: &MemoryVolume) -> Result<(File, File), FsError> {
        self.open_pair(fs, (LIBRARIES, VOLUME_BYTES), (INDEX, ARCHIVE_INDEX_BYTES))
    }

    pub(super) fn open_pair(
        &self, fs: &MemoryVolume, tar: (&str, usize), metadata: (&str, usize),
    ) -> Result<(File, File), FsError> {
        let checked = |path: &str, bytes: usize, original: &Weak<dyn FileSource>| {
            let meta = fs.metadata_literal_file(path)?;
            let file = fs.file_source(path)?;
            if meta.uid != 0
                || meta.gid != 0
                || meta.permissions.0 != 0o444
                || meta.size_bytes != bytes as u64
                || file.range_failed()
                || !original.ptr_eq(&Arc::downgrade(&file))
            {
                return Err(FsError::PermissionDenied);
            }
            Ok(file)
        };
        let archive = checked(tar.0, tar.1, &self.archive)?;
        let index = checked(metadata.0, metadata.1, &self.index)?;
        if archive.range_len() != Some(tar.1) {
            return Err(FsError::Corrupted);
        }
        Ok((archive, index))
    }

    pub(super) fn report(&self, stage: &'static str, time: u64) {
        // Only completed commands, including FAT metadata. Never read a
        // byte or infer a zero from an absent or invalid disk clock.
        let Some((wait, sectors)) = self.archive.upgrade().and_then(|file| file.range_usage())
        else {
            return;
        };
        log_record_fmt(format_args!(
            "desktop-archive: stage={stage} time_us={time} sectors={sectors} wait_ns={wait}",
        ));
    }
}
