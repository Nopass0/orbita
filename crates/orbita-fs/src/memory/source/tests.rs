use crate::{
    BlockDeviceError, BlockSize, FileOpenOptions, FileSource, FilesystemVolume, FsCapabilities,
    FsError, InodePermissions, MemoryVolume, ProcessFiles, Profile, ReadDescriptorError, VolumeId,
    VolumeInspector, WorkerFiles,
};
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "shared-file-block")]
mod shared;

struct Source {
    calls: AtomicUsize,
    failures: usize,
    bytes: &'static [u8],
}

impl Source {
    fn new(bytes: &'static [u8]) -> Arc<Self> {
        Self::with_failures(bytes, 0)
    }

    fn with_failures(bytes: &'static [u8], failures: usize) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            failures,
            bytes,
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

const IO: FsError = FsError::Device(BlockDeviceError::IoError);

impl FileSource for Source {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        if self.calls.fetch_add(1, Ordering::Relaxed) < self.failures {
            return Err(IO);
        }
        Ok(Arc::new(self.bytes.to_vec()))
    }
}

fn volume() -> MemoryVolume {
    let block_size = BlockSize(512);
    MemoryVolume::new(
        VolumeId(1),
        block_size,
        64,
        FsCapabilities {
            block_size,
            features: &[],
        },
    )
}

#[test]
fn metadata_links_and_source_handles_are_lazy_and_share_only_live_versions() {
    let mut fs = volume();
    let raw = Source::new(&[5; 513]);
    let free = fs.space_stats().free_blocks;
    fs.install_source("/data", 513, raw.clone()).unwrap();
    let meta = fs.metadata_literal_file("/data").unwrap();
    assert_eq!((meta.size_bytes, meta.blocks), (513, 2));
    assert_eq!(fs.list_path("/").unwrap().entries[0].metadata, meta);
    let source = fs.file_source("/data").unwrap();
    fs.create_hard_link_path("/data", "/link").unwrap();
    fs.create_symlink_path("/sym", "/link").unwrap();
    fs.rename_path("/data", "/other").unwrap();
    assert_eq!(fs.stat_path("/sym").unwrap().inode, meta.inode);
    assert_eq!(fs.space_stats().free_blocks, free - 2);
    assert!(Arc::ptr_eq(&source, &fs.file_source("/sym").unwrap()));
    assert_eq!(raw.calls(), 0);

    let rev = fs.revision();
    let version = source.load().unwrap();
    let weak = Arc::downgrade(&version);
    assert!(Arc::ptr_eq(&version, &fs.file_version("/other").unwrap()));
    assert!(Arc::ptr_eq(&version, &fs.file_version("/link").unwrap()));
    assert_eq!(raw.calls(), 1);
    assert_eq!(fs.revision(), rev);
    drop(version);
    assert!(weak.upgrade().is_none());

    fs.remove_path("/other").unwrap();
    assert_eq!(fs.space_stats().free_blocks, free - 2);
    fs.remove_path("/link").unwrap();
    assert_eq!(fs.space_stats().free_blocks, free);
    assert_eq!(raw.calls(), 1);
    assert_eq!(source.load().unwrap().len(), 513);
    assert_eq!(raw.calls(), 2);
}

#[test]
fn handles_borrowed_ranges_and_path_reads_bound_offsets_and_release_buffers() {
    let mut fs = volume();
    let raw = Source::new(b"abcde");
    fs.install_source("/data", 5, raw.clone()).unwrap();
    let root = fs.root_directory().unwrap().handle;
    let f = fs
        .open_file(root, "data", FileOpenOptions::read_only())
        .unwrap();
    let rev = fs.revision();
    let mut dst = [0; 4];
    assert!(fs.read_file(f.handle, 5, &mut dst).unwrap().end_of_file);
    assert!(!fs.read_file(f.handle, 0, &mut []).unwrap().end_of_file);
    assert_eq!(fs.regular_file_range(f.inode, 0, 0).unwrap(), b"");
    assert_eq!(fs.regular_file_range(f.inode, u64::MAX, 1).unwrap(), b"");
    assert_eq!(raw.calls(), 0);
    let result = fs.read_file(f.handle, 3, &mut dst).unwrap();
    assert_eq!((result.bytes_read, result.end_of_file), (2, true));
    assert_eq!(&dst, b"de\0\0");
    assert!(fs.cached_version(f.inode).is_none());
    assert_eq!(fs.read_file_path("/data").unwrap(), b"abcde");
    assert!(fs.cached_version(f.inode).is_none());
    let first = fs.regular_file_range(f.inode, 1, 2).unwrap();
    let tail = fs.regular_file_range(f.inode, 4, usize::MAX).unwrap();
    assert_eq!((first, tail), (&b"bc"[..], &b"e"[..]));
    assert_eq!(raw.calls(), 3);
    let weak = Arc::downgrade(&fs.file_version("/data").unwrap());
    assert!(weak.upgrade().is_some());
    fs.sync_volume().unwrap();
    assert!(weak.upgrade().is_none());
    assert_eq!(fs.revision(), rev);
}

#[test]
fn neither_descriptors_nor_worker_refresh_fault_in_unread_data() {
    let mut fs = volume();
    let raw = Source::new(b"abcd");
    fs.install_source("/data", 4, raw.clone()).unwrap();
    let mut files = ProcessFiles::new();
    let fd = files.open(&fs, "/data").unwrap();
    let dup = files.dup(fd, 0).unwrap();
    let append = files.open_append(&fs, "/data").unwrap();
    assert_eq!(files.write_position(append), Ok(4));
    assert_eq!(files.seek(&fs, fd, 0, 2), Ok(4));
    assert_eq!(files.read(&fs, fd, 2).unwrap(), b"");
    assert_eq!(files.seek(&fs, fd, 0, 0), Ok(0));
    let mut worker = WorkerFiles::default();
    worker.refresh(&files, &fs);
    assert_eq!(worker.read(fd, 1), None);
    assert_eq!(raw.calls(), 0);

    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"a");
    let weak = Arc::downgrade(&fs.file_version("/data").unwrap());
    files.close(fd).unwrap();
    assert!(weak.upgrade().is_some());
    worker.refresh(&files, &fs);
    assert_eq!(worker.read(dup, 1), Some(&b"b"[..]));
    assert_eq!(files.read(&fs, dup, 1).unwrap(), b"c");
    files.close(dup).unwrap();
    assert!(weak.upgrade().is_some());
    worker.clear();
    assert!(weak.upgrade().is_none());
    assert_eq!(raw.calls(), 1);
}

#[test]
fn a_new_source_supersedes_a_descriptor_pin_and_invalidates_worker_writes() {
    let mut fs = volume();
    let first = Source::new(b"abcd");
    let next = Source::new(b"0123");
    fs.install_source("/data", 4, first.clone()).unwrap();
    let mut files = ProcessFiles::new();
    let fd = files.open_readwrite(&fs, "/data").unwrap();
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"a");
    let weak = Arc::downgrade(&fs.file_version("/data").unwrap());
    let mut worker = WorkerFiles::default();
    worker.refresh(&files, &fs);
    let proposal = worker.prepare(fd, b"patch").unwrap();
    worker.clear();
    fs.install_source("/data", 4, next.clone()).unwrap();
    assert_eq!(files.commit(&mut fs, proposal), None);
    assert_eq!(next.calls(), 0);
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"1");
    assert!(weak.upgrade().is_none());
    assert_eq!(files.write(&mut fs, fd, b"x"), Ok(1));
    assert_eq!(files.seek(&fs, fd, 0, 0), Ok(0));
    assert_eq!(files.read(&fs, fd, 4).unwrap(), b"01x3");
    assert_eq!((first.calls(), next.calls()), (1, 1));
    fs.remove_path("/data").unwrap();
    assert_eq!(
        files.read(&fs, fd, 1),
        Err(ReadDescriptorError::Filesystem(FsError::NotFound))
    );
}

#[test]
fn short_long_and_failed_reads_do_not_poison_a_source_or_mutate_the_file() {
    let mut fs = volume();
    for bytes in [&b"ab"[..], &b"abcd"[..]] {
        let raw = Source::new(bytes);
        fs.install_source("/data", 3, raw.clone()).unwrap();
        let meta = fs.stat_path("/data").unwrap();
        let source = fs.file_source("/data").unwrap();
        assert_eq!(source.load(), Err(FsError::Corrupted));
        assert_eq!(fs.file_version("/data"), Err(FsError::Corrupted));
        assert_eq!(fs.read_file_path("/data"), Err(FsError::Corrupted));
        assert_eq!(
            fs.write_file_at(meta.inode, 1, b"!"),
            Err(FsError::Corrupted)
        );
        assert_eq!(fs.truncate_path("/data", 1), Err(FsError::Corrupted));
        assert_eq!(fs.stat_path("/data").unwrap(), meta);
        assert!(Arc::ptr_eq(&source, &fs.file_source("/data").unwrap()));
        assert_eq!(raw.calls(), 5);
    }
    let raw = Source::with_failures(b"abc", 3);
    fs.install_source("/data", 3, raw.clone()).unwrap();
    let meta = fs.stat_path("/data").unwrap();
    let mut files = ProcessFiles::new();
    let fd = files.open(&fs, "/data").unwrap();
    assert_eq!(
        files.read(&fs, fd, 1),
        Err(ReadDescriptorError::Filesystem(IO))
    );
    assert_eq!(fs.append_file_path("/data", b"!", false), Err(IO));
    assert_eq!(fs.regular_file_range(meta.inode, 0, 1), Err(IO));
    assert_eq!(fs.stat_inode(meta.inode).unwrap(), meta);
    assert_eq!(files.read(&fs, fd, 2).unwrap(), b"ab");
    assert_eq!(fs.regular_file_range(meta.inode, 1, 2).unwrap(), b"bc");
    assert_eq!(raw.calls(), 4);
}

#[test]
fn quota_denials_complete_replacements_and_unlinks_need_no_source() {
    let mut fs = volume();
    let raw = Source::with_failures(b"old", usize::MAX);
    let free = fs.space_stats().free_bytes() as usize;
    assert_eq!(
        fs.install_source("/missing", free + 1, raw.clone()),
        Err(FsError::NoSpace)
    );
    assert_eq!(fs.stat_path("/missing"), Err(FsError::NotFound));
    fs.install_source("/data", 3, raw.clone()).unwrap();
    let meta = fs.stat_path("/data").unwrap();
    assert_eq!(
        fs.install_source("/data", free + 1, raw.clone()),
        Err(FsError::NoSpace)
    );
    assert_eq!(
        fs.resize_file_at(meta.inode, free as u64 + 1),
        Err(FsError::NoSpace)
    );
    assert_eq!(
        fs.write_file_at(meta.inode, free as u64, b"a"),
        Err(FsError::NoSpace)
    );
    assert_eq!(fs.stat_inode(meta.inode).unwrap(), meta);

    fs.write_file_at(meta.inode, 0, b"new").unwrap();
    assert_eq!(fs.read_file_path("/data").unwrap(), b"new");
    assert!(matches!(fs.file_source("/data"), Err(FsError::Unsupported)));
    fs.install_source("/data", 3, raw.clone()).unwrap();
    fs.replace_file_path("/data", b"short").unwrap();
    fs.install_source("/data", 3, raw.clone()).unwrap();
    fs.truncate_path("/data", 0).unwrap();
    assert_eq!(fs.file_version("/data").unwrap().len(), 0);

    let root = fs.root_directory().unwrap().handle;
    fs.install_source("/data", 3, raw.clone()).unwrap();
    let handle = fs
        .open_file(root, "data", FileOpenOptions::read_write())
        .unwrap()
        .handle;
    assert!(fs.write_file(handle, 0, b"longer").unwrap().grew);
    fs.install_source("/data", 3, raw.clone()).unwrap();
    fs.open_file(
        root,
        "data",
        FileOpenOptions {
            truncate: true,
            ..FileOpenOptions::read_write()
        },
    )
    .unwrap();
    fs.install_source("/data", 3, raw.clone()).unwrap();
    let mut files = ProcessFiles::new();
    let fd = files.open_write(&fs, "/data").unwrap();
    assert_eq!(files.write(&mut fs, fd, b"new"), Ok(3));
    fs.install_source("/data", 3, raw.clone()).unwrap();
    fs.remove_path("/data").unwrap();
    assert_eq!(raw.calls(), 0);
}

#[test]
fn edits_keep_suffixes_zero_holes_and_detach_only_the_mutated_inode() {
    let mut fs = volume();
    let raw = Source::new(b"abcde");
    fs.install_source("/data", 5, raw.clone()).unwrap();
    fs.create_hard_link_path("/data", "/link").unwrap();
    let id = fs.resolve_regular_file("/link").unwrap();
    let old = fs.file_version("/data").unwrap();
    fs.write_file_at(id, 1, b"XY").unwrap();
    fs.append_file_path("/data", b"!", false).unwrap();
    assert_eq!(fs.read_file_path("/link").unwrap(), b"aXYde!");
    assert_eq!(old.as_slice(), b"abcde");
    assert_eq!(raw.calls(), 1);
    for (size, expected) in [(2, &b"ab"[..]), (7, &b"abcde\0\0"[..])] {
        fs.install_source("/link", 5, raw.clone()).unwrap();
        fs.resize_file_at(id, size).unwrap();
        assert_eq!(fs.read_file_path("/data").unwrap(), expected);
        assert!(matches!(fs.file_source("/link"), Err(FsError::Unsupported)));
    }
    fs.install_source("/data", 5, raw.clone()).unwrap();
    fs.write_file_at(id, 7, b"!").unwrap();
    assert_eq!(fs.read_file_path("/link").unwrap(), b"abcde\0\0!");
    assert_eq!(raw.calls(), 4);
}

#[test]
fn profile_round_trip_preserves_lazy_stock_and_hard_link_identity() {
    let mut fs = volume();
    let raw = Source::new(&[7; 4096]);
    fs.create_dir_all("/home").unwrap();
    fs.create_dir_all("/system").unwrap();
    fs.install_source("/system/tool", 4096, raw.clone())
        .unwrap();
    fs.install_source("/home/data", 4096, raw.clone()).unwrap();
    let profile = Profile::capture(&fs);
    fs.create_hard_link_path("/home/data", "/home/twin")
        .unwrap();
    fs.set_permissions_path("/home/data", InodePermissions(0o600))
        .unwrap();
    let bytes = profile.encode(&fs, b"", 512).unwrap();
    profile.restore(&mut fs, &bytes, |_| Some(())).unwrap();
    assert_eq!(raw.calls(), 0);
    assert!(fs.file_source("/system/tool").is_ok());
    assert!(fs.file_source("/home/data").is_ok());
    assert_eq!(
        fs.metadata_single_file("/home/data"),
        Err(FsError::PermissionDenied)
    );
    fs.remove_path("/home/data").unwrap();
    let meta = fs.metadata_single_file("/home/twin").unwrap();
    assert_eq!(meta.permissions, InodePermissions(0o600));
    assert_eq!(raw.calls(), 0);

    // A moved file cannot use the old path reference. Serialize its bytes
    // once and keep that snapshot independent of the next replacement.
    assert_eq!(profile.encode(&fs, b"", 512), Err("USB profile full"));
    assert_eq!(raw.calls(), 0);
    let bytes = profile.encode(&fs, b"", 8192).unwrap();
    fs.replace_file_path("/home/twin", b"edited").unwrap();
    profile.restore(&mut fs, &bytes, |_| Some(())).unwrap();
    assert_eq!(fs.read_file_path("/home/twin").unwrap(), &[7; 4096]);
    assert_eq!(raw.calls(), 1);
}

#[test]
fn inaccessible_system_data_cannot_be_loaded_by_a_denied_read_or_partial_write() {
    let mut fs = volume();
    let raw = Source::new(b"abc");
    fs.create_dir_all("/system").unwrap();
    fs.create_dir_all("/root").unwrap();
    fs.create_dir_all("/home/user").unwrap();
    fs.install_source("/root/private", 3, raw.clone()).unwrap();
    fs.install_source("/system/file", 3, raw.clone()).unwrap();
    fs.create_hard_link_path("/system/file", "/home/user/link")
        .unwrap();
    let mut files = ProcessFiles::new();
    let fd = files.open(&fs, "/root/private").unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(matches!(
        fs.file_source("/root/private"),
        Err(FsError::PermissionDenied)
    ));
    assert_eq!(
        files.read(&fs, fd, 1),
        Err(ReadDescriptorError::Filesystem(FsError::PermissionDenied))
    );
    let id = fs.resolve_regular_file("/home/user/link").unwrap();
    assert_eq!(
        fs.write_file_at(id, 1, b"x"),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(fs.resize_file_at(id, 1), Err(FsError::PermissionDenied));
    assert_eq!(
        fs.install_source("/home/user/link", 3, raw.clone()),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(raw.calls(), 0);
}

#[test]
fn stale_descriptor_pins_drop_even_if_the_new_read_fails_or_is_at_eof() {
    let mut fs = volume();
    let mut files = ProcessFiles::new();
    fs.install_source("/data", 3, Source::new(b"abc")).unwrap();
    let fd = files.open(&fs, "/data").unwrap();
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"a");
    let old = Arc::downgrade(&fs.file_version("/data").unwrap());
    fs.install_source("/data", 3, Source::with_failures(b"def", 1))
        .unwrap();
    assert_eq!(
        files.read(&fs, fd, 1),
        Err(ReadDescriptorError::Filesystem(IO))
    );
    assert!(old.upgrade().is_none());
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"e");
    let second = Arc::downgrade(&fs.file_version("/data").unwrap());
    let last = Source::new(b"?");
    fs.install_source("/data", 1, last.clone()).unwrap();
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"");
    assert_eq!(last.calls(), 0);
    assert!(second.upgrade().is_none());
    files.seek(&fs, fd, 0, 0).unwrap();
    assert_eq!(files.read(&fs, fd, 1).unwrap(), b"?");
    let removed = Arc::downgrade(&fs.file_version("/data").unwrap());
    fs.remove_path("/data").unwrap();
    assert_eq!(
        files.read(&fs, fd, 1),
        Err(ReadDescriptorError::Filesystem(FsError::NotFound))
    );
    assert!(removed.upgrade().is_none());
}

#[test]
fn checked_ranges_are_exact_versioned_and_never_trigger_a_full_load() {
    struct Parts(AtomicUsize);
    impl FileSource for Parts {
        fn range_len(&self) -> Option<usize> {
            Some(6)
        }

        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("a range request must not load a whole file");
        }

        fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            out.copy_from_slice(&b"abcdef"[offset..offset + out.len()]);
            match offset {
                0 => Ok(out.len() - 1),
                1 => Ok(out.len() + 1),
                2 => Err(IO),
                _ => Ok(out.len()),
            }
        }
    }
    let mut fs = volume();
    let file = Arc::new(Parts(AtomicUsize::new(0)));
    fs.install_source("/wrong", 5, file.clone()).unwrap();
    assert_eq!(fs.file_source("/wrong").unwrap().range_len(), None);
    fs.install_source("/s", 6, file.clone()).unwrap();
    let source = fs.file_source("/s").unwrap();
    let mut out = [0; 2];
    assert_eq!(source.range_len(), Some(6));
    assert_eq!(source.range_usage(), None);
    assert!(!source.range_failed());
    assert_eq!(source.read_at(6, &mut []), Ok(0));
    for at in [5, 6, usize::MAX] {
        assert_eq!(source.read_at(at, &mut out), Err(FsError::Corrupted));
    }
    assert_eq!(file.0.load(Ordering::Relaxed), 0);
    for at in [0, 1] {
        assert_eq!(source.read_at(at, &mut out), Err(FsError::Corrupted));
    }
    assert_eq!(source.read_at(2, &mut out), Err(IO));
    fs.replace_file_path("/s", b"uvwxyz").unwrap();
    assert_eq!(source.read_at(4, &mut out), Ok(2));
    assert_eq!(&out, b"ef");
    assert_eq!(file.0.load(Ordering::Relaxed), 4);
}

#[test]
fn ranges_of_a_load_only_source_share_an_existing_pin_or_fail_without_io() {
    let mut fs = volume();
    let raw = Source::new(b"fresh");
    fs.install_source("/s", 5, raw.clone()).unwrap();
    let source = fs.file_source("/s").unwrap();
    let mut out = [0; 3];
    assert_eq!(source.read_at(1, &mut out), Err(FsError::Unsupported));
    assert_eq!(raw.calls(), 0);
    assert_eq!(source.range_len(), None);
    let pin = source.load().unwrap();
    assert_eq!(source.range_len(), None);
    assert_eq!(source.read_at(1, &mut out), Ok(3));
    assert_eq!(&out, b"res");
    drop(pin);
    assert_eq!(source.read_at(1, &mut out), Err(FsError::Unsupported));
    assert_eq!(raw.calls(), 1);
}

#[test]
fn range_accounting_is_pinned_to_the_checked_version_without_io() {
    struct Fixed(usize);
    impl FileSource for Fixed {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("accounting must not load the file")
        }
        fn range_len(&self) -> Option<usize> { Some(512) }
        fn range_usage(&self) -> Option<(u64, u64)> { Some((77, self.0 as u64)) }
        fn range_failed(&self) -> bool { self.0 == 2 }
    }
    let mut fs = volume();
    fs.install_source("/s", 512, Arc::new(Fixed(1))).unwrap();
    let old = fs.file_source("/s").unwrap();
    fs.install_source("/s", 512, Arc::new(Fixed(2))).unwrap();
    let next = fs.file_source("/s").unwrap();
    assert_eq!(old.range_usage(), Some((77, 1)));
    assert!(!old.range_failed());
    assert_eq!(next.range_usage(), Some((77, 2)));
    assert!(next.range_failed());
    fs.install_source("/s", 511, Arc::new(Fixed(1))).unwrap();
    let mismatch = fs.file_source("/s").unwrap();
    assert!(mismatch.range_failed());
    assert_eq!(mismatch.range_usage(), None);
    assert_eq!(old.range_usage(), Some((77, 1)));
}

#[test]
fn a_revoked_medium_cannot_issue_new_reads_from_cached_or_borrowed_bytes() {
    struct Media(AtomicUsize);
    impl FileSource for Media {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            assert_eq!(self.0.fetch_add(1, Ordering::SeqCst), 0);
            Ok(Arc::new(b"frozen".to_vec()))
        }

        fn range_failed(&self) -> bool {
            self.0.load(Ordering::SeqCst) > 1
        }
    }

    let mut fs = volume();
    let media = Arc::new(Media(AtomicUsize::new(0)));
    fs.install_source("/s", 6, media.clone()).unwrap();
    let inode = fs.resolve_regular_file("/s").unwrap();
    let handle = fs.file_source("/s").unwrap();
    let snapshot = handle.load().unwrap();
    let mut reader = handle.clone().begin().unwrap().unwrap();
    let mut pin = None;
    assert_eq!(fs.read_range(inode, 2, 2, Some(&mut pin)).unwrap(), b"oz");
    assert_eq!(fs.regular_file_range(inode, 0, 3).unwrap(), b"fro");
    assert!(fs.cached_version(inode).is_some());
    let mut data = [1; 3];
    assert_eq!(handle.read_at(3, &mut data), Ok(3));
    assert_eq!(&data, b"zen");

    media.0.store(2, Ordering::SeqCst);
    assert_eq!(handle.load(), Err(FsError::InvalidHandle));
    assert_eq!(fs.file_version("/s"), Err(FsError::InvalidHandle));
    assert!(matches!(handle.clone().begin(), Err(FsError::InvalidHandle)));
    assert_eq!(reader.step(1), Err(FsError::InvalidHandle));
    assert!(fs.cached_version(inode).is_none());
    assert_eq!(handle.read_at(3, &mut data), Err(FsError::InvalidHandle));
    assert_eq!(data, [0; 3]);
    assert_eq!(handle.read_at(0, &mut []), Err(FsError::InvalidHandle));
    assert_eq!(fs.regular_file_range(inode, 0, 2), Err(FsError::InvalidHandle));
    assert_eq!(fs.read_range(inode, 0, 2, Some(&mut pin)), Err(FsError::InvalidHandle));
    assert!(pin.is_none());
    assert_eq!(media.0.load(Ordering::SeqCst), 2);
    // A snapshot legitimately returned before removal is independent.
    assert_eq!(snapshot.as_slice(), b"frozen");
}

#[test]
fn revocation_during_a_load_prevents_the_first_cache_publication() {
    struct Interrupted(AtomicUsize);
    impl FileSource for Interrupted {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            self.0.store(1, Ordering::SeqCst);
            Ok(Arc::new(b"gone".to_vec()))
        }

        fn range_failed(&self) -> bool {
            self.0.load(Ordering::SeqCst) != 0
        }
    }

    let mut fs = volume();
    fs.install_source("/s", 4, Arc::new(Interrupted(AtomicUsize::new(0)))).unwrap();
    let inode = fs.resolve_regular_file("/s").unwrap();
    assert_eq!(fs.file_version("/s"), Err(FsError::InvalidHandle));
    assert!(fs.cached_version(inode).is_none());
}

mod incremental;

#[test]
fn desktop_range_retries_a_failed_load_and_tracks_the_live_inode() {
    use crate::{AccessRequest, DesktopFiles};

    let mut fs = volume();
    fs.create_dir_all("/home/user/docs").unwrap();
    let path = "/home/user/docs/file";
    let old = Source::with_failures(b"original", 1);
    fs.install_source(path, old.bytes.len(), old.clone())
        .unwrap();
    let (file, first) = {
        let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let file = view
            .open(path, AccessRequest::READ, None, false, false, false)
            .unwrap();
        assert_eq!(view.read(file, u64::MAX, usize::MAX).unwrap(), b"");
        assert_eq!(view.read(file, 0, 0).unwrap(), b"");
        assert_eq!(old.calls(), 0);
        assert_eq!(view.read(file, 0, 1), Err(IO));
        let bytes = view.read(file, 2, usize::MAX).unwrap();
        assert_eq!(bytes, b"iginal");
        let first = view.version(file).unwrap();
        assert_eq!(bytes.as_ptr(), first[2..].as_ptr());
        assert_eq!(old.calls(), 2);
        (file, first)
    };
    let next = Source::new(b"new");
    fs.install_source(path, next.bytes.len(), next.clone())
        .unwrap();
    fs.rename_path("/home/user/docs", "/home/user/.browser-engine")
        .unwrap();
    {
        let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        assert_eq!(view.read(file, 0, 0), Err(FsError::PermissionDenied));
        assert_eq!(view.read(file, 0, 1), Err(FsError::PermissionDenied));
        assert_eq!(view.version(file), Err(FsError::PermissionDenied));
        assert_eq!(next.calls(), 0);
    }
    fs.rename_path("/home/user/.browser-engine", "/home/user/docs")
        .unwrap();
    {
        let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        assert_eq!(view.read(file, 0, 50).unwrap(), b"new");
        assert_eq!(first.as_slice(), b"original");
        assert_eq!(next.calls(), 1);
    }
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(file, 0, 10), Err(FsError::InvalidHandle));
    assert_eq!(view.version(file), Err(FsError::InvalidHandle));
    assert_eq!(next.calls(), 1);
}

#[cfg(feature = "archive-batch")]
#[test]
fn exact_batches_never_retry_after_a_short_transfer_or_revocation() {
    struct Medium {
        state: AtomicUsize,
        mode: usize,
    }
    impl FileSource for Medium {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("no full load")
        }

        fn range_len(&self) -> Option<usize> {
            Some(512)
        }

        fn range_failed(&self) -> bool {
            self.mode == 3 && self.state.load(Ordering::Relaxed) != 0
        }

        fn try_read_batch_at(&self, _: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
            assert_eq!(self.state.fetch_add(1, Ordering::Relaxed), 0);
            if self.mode == 0 {
                return Ok(None);
            }
            out.fill(0x7a);
            if self.mode == 4 {
                return Err(IO);
            }
            Ok(Some(out.len() - usize::from(self.mode == 2)))
        }
    }
    for mode in 0..=4 {
        let medium = Arc::new(Medium { state: AtomicUsize::new(0), mode });
        let mut fs = volume();
        fs.install_source("/data", 512, medium.clone()).unwrap();
        let handle = fs.file_source("/data").unwrap();
        let mut out = [0; 512];
        assert!(handle.try_read_batch_at(1, &mut out).is_err());
        assert!(handle.try_read_batch_at(usize::MAX, &mut out).is_err());
        assert_eq!(medium.state.load(Ordering::Relaxed), 0);
        let result = handle.try_read_batch_at(0, &mut out);
        match mode {
            0 => assert_eq!(result, Ok(None)),
            1 => assert_eq!(result, Ok(Some(512))),
            _ => assert!(result.is_err()),
        }
        assert!(out.iter().all(|&b| b == if mode == 1 { 0x7a } else { 0 }));
        assert_eq!(medium.state.load(Ordering::Relaxed), 1);
    }
}

#[cfg(feature = "protected-file-pair")]
#[test]
fn checked_pair_rejects_short_transfer_revocation_and_length_change() {
    const SIZE: usize = 128 << 10;
    struct Fault(usize, AtomicUsize);
    impl FileSource for Fault {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { panic!("whole-file fallback") }
        fn range_len(&self) -> Option<usize> {
            Some(SIZE - usize::from(self.0 == 1 && self.1.load(Ordering::Relaxed) > 0))
        }
        fn range_failed(&self) -> bool {
            self.0 == 2 && self.1.load(Ordering::Relaxed) > 0
        }
        fn try_read_pair_at(&self, _: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
            self.1.fetch_add(1, Ordering::Relaxed);
            out.fill(9);
            Ok(Some(SIZE - usize::from(self.0 == 0)))
        }
    }
    for kind in 0..4 {
        let source = Arc::new(Fault(kind, AtomicUsize::new(0)));
        let handle = super::CheckedSource { size: SIZE, source: source.clone(), cache: Default::default() };
        let mut out = alloc::vec![1; SIZE];
        assert_eq!(handle.try_read_pair_at(0, &mut out[..SIZE / 2]), Ok(None));
        assert_eq!(handle.try_read_pair_at(1, &mut out), Err(FsError::Corrupted));
        assert_eq!(source.1.load(Ordering::Relaxed), 0);
        let result = handle.try_read_pair_at(0, &mut out);
        if kind == 3 {
            assert_eq!(result, Ok(Some(SIZE)));
            assert!(out.iter().all(|&b| b == 9));
        } else {
            assert!(result.is_err());
            assert!(out.iter().all(|&b| b == 0));
        }
        assert_eq!(source.1.load(Ordering::Relaxed), 1);
    }
}
