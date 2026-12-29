//! Optional clock for the active volume. Restoring, reading or looking up a
//! file must not dirty the mirror. Explicit dates are independent of this hook.
use super::{InodeMetadata, MemoryVolume};

impl MemoryVolume {
    /// Attach a trusted wall clock after importing the initial filesystem.
    /// The callback returns Unix nanoseconds and must not reenter this volume.
    pub fn set_file_clock(&mut self, clock: fn() -> Option<u64>) {
        self.file_clock = Some(clock);
    }
}

pub(super) fn stamp(
    clock: Option<fn() -> Option<u64>>,
    metadata: &mut InodeMetadata,
    created: bool,
) {
    let Some(now) = clock
        .and_then(|read| read())
        .and_then(|t| i64::try_from(t).ok())
    else {
        return;
    };
    if created {
        metadata.times.accessed_ns = Some(now);
    }
    metadata.times.modified_ns = Some(now);
    metadata.times.changed_ns = now;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockSize, FileTimes, FsCapabilities, FsError, VolumeId};

    fn empty() -> MemoryVolume {
        let block_size = BlockSize(512);
        MemoryVolume::new(
            VolumeId(97),
            block_size,
            512,
            FsCapabilities {
                block_size,
                features: &[],
            },
        )
    }

    fn expected(access: i64, written: i64) -> FileTimes {
        FileTimes {
            accessed_ns: Some(access),
            modified_ns: Some(written),
            changed_ns: written,
        }
    }

    #[test]
    fn attach_after_import_and_stamp_visible_changes_only() {
        let mut fs = empty();
        fs.create_file_path("/imported", b"first").unwrap();
        fs.set_file_clock(|| Some(10));
        assert_eq!(
            fs.stat_path("/imported").unwrap().times,
            FileTimes::default()
        );
        fs.create_dir_all("/new").unwrap();
        fs.create_file_path("/new/data", b"a").unwrap();
        let meta = fs.stat_path("/new/data").unwrap();
        assert_eq!(meta.times, expected(10, 10));
        assert_eq!(fs.stat_path("/new").unwrap().times, expected(10, 10));
        fs.set_file_clock(|| Some(20));
        assert!(!fs.allocate_file_at(meta.inode, 1024, true).unwrap());
        fs.append_file_path("/new/data", b"", false).unwrap();
        assert_eq!(fs.stat_inode(meta.inode).unwrap().times, meta.times);
        assert!(fs.allocate_file_at(meta.inode, 3, false).unwrap());
        assert_eq!(fs.stat_inode(meta.inode).unwrap().times, expected(10, 20));
        fs.set_file_clock(|| Some(30));
        fs.write_file_at(meta.inode, 0, b"a").unwrap();
        assert_eq!(fs.stat_inode(meta.inode).unwrap().times, expected(10, 30));
        fs.set_file_clock(|| Some(40));
        fs.replace_file_path("/new/data", b"x").unwrap();
        assert_eq!(fs.stat_inode(meta.inode).unwrap().times, expected(10, 40));
    }

    #[test]
    fn absent_clock_overflow_and_failed_writes_do_not_erase_explicit_dates() {
        let mut fs = empty();
        fs.create_file_path("/file", b"saved").unwrap();
        let id = fs.stat_path("/file").unwrap().inode;
        fs.set_times_inode(id, 0, Some([Some(-1), Some(0)]))
            .unwrap();
        fs.set_file_clock(|| None);
        fs.append_file_path("/file", b"x", false).unwrap();
        fs.set_file_clock(|| Some(u64::MAX));
        fs.append_file_path("/file", b"y", false).unwrap();
        fs.set_file_clock(|| Some(80));
        assert_eq!(fs.write_file_at(id, 1 << 23, b"x"), Err(FsError::NoSpace));
        assert_eq!(fs.stat_inode(id).unwrap().times, expected(-1, 0));
    }
}
