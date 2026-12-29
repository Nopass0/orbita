use super::super::file::{TEST_ROOT, tests::Synthetic};
use super::*;
use alloc::vec;
use core::sync::atomic::Ordering::Relaxed;

#[test]
fn only_the_pinned_index_and_size_can_cross_the_queue() {
    fn share<T: Send + Sync>() {}
    share::<DesktopArchive>();
    share::<DesktopSystem>();
    let source = Synthetic::new(VOLUME_BYTES);
    for len in [0, HEADER, ARCHIVE_INDEX_BYTES - 1, ARCHIVE_INDEX_BYTES] {
        assert!(DesktopArchive::new(source.clone(), Arc::new(vec![0; len])).is_err());
    }
    assert_eq!(source.totals(), (0, 0));
}

// Exercise individual digest boundaries without needing the optional real
// system fixture. Only these tests can construct an unpinned internal reader.
fn synthetic() -> (Arc<Synthetic>, Indexed) {
    let source = Synthetic::new(VOLUME_BYTES);
    let mut index = vec![0; TABLE_END];
    for i in 0..20 {
        let mut page = [i as u8 + 1; PAGE];
        if i == 0 {
            page[..4].copy_from_slice(b"\x7fELF");
        }
        let at = HEADER + i * 32;
        index[at..at + 32].copy_from_slice(&Sha256::digest(page));
    }
    let file = DesktopFile::open(source.clone()).unwrap();
    (
        source,
        Indexed {
            index: Arc::new(index),
            directory: Directory::default(),
            prefixes: BTreeMap::new(),
            file,
            failed: Cell::new(false),
        },
    )
}

#[test]
fn slices_charge_only_intersecting_pages_and_never_reuse_a_prior_read() {
    let (source, reader) = synthetic();
    assert_eq!(reader.copy(PAGE - 1..PAGE + 1).unwrap(), [1, 2]);
    assert_eq!(reader.copy(PAGE - 1..PAGE + 1).unwrap(), [1, 2]);
    assert_eq!(source.totals(), (2, PAGE * 4));
    assert_eq!(reader.copy(PAGE..PAGE).unwrap(), []);
    assert!(reader.copy(VOLUME_BYTES - 1..VOLUME_BYTES + 1).is_err());
    assert_eq!(source.totals(), (2, PAGE * 4));
    let data = reader.copy(1..PAGE * 17 - 1).unwrap();
    assert_eq!(data.len(), PAGE * 17 - 2);
    assert_eq!(data.last(), Some(&17));
    assert_eq!(source.totals(), (4, PAGE * 21));
}

#[test]
fn bad_page_short_read_replaced_length_and_owner_change_revoke_the_reader() {
    for cause in 0..6 {
        let (source, mut reader) = synthetic();
        match cause {
            0 => Arc::get_mut(&mut reader.index).unwrap()[HEADER + 16 * 32] ^= 1,
            1 => source.fail.store(2, Relaxed),
            2 => source.short.store(2, Relaxed),
            3 => source.switch.store(2, Relaxed),
            4 => source.len.store(VOLUME_BYTES + 1, Relaxed),
            _ => TEST_ROOT.set(None),
        }
        assert!(reader.copy(0..17 * PAGE).is_err());
        assert!(reader.failed());
        let before = source.totals();
        TEST_ROOT.set(Some(4096));
        source.len.store(VOLUME_BYTES, Relaxed);
        assert!(reader.copy(0..PAGE).is_err());
        assert_eq!(source.totals(), before);
    }
}

#[cfg(unix)]
mod real {
    use super::*;
    use core::sync::atomic::AtomicUsize;
    use orbita_fs::FsError;
    use std::{fs::File, os::unix::fs::FileExt, time::Instant};

    struct Medium {
        file: File,
        reads: AtomicUsize,
        total: AtomicUsize,
        corrupt: AtomicUsize,
    }

    impl FileSource for Medium {
        fn range_len(&self) -> Option<usize> {
            self.file.metadata().ok().map(|m| m.len() as usize)
        }

        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("whole tar requested")
        }

        fn read_at(&self, position: usize, out: &mut [u8]) -> Result<usize, FsError> {
            assert!(position.is_multiple_of(PAGE) && out.len() <= 64 << 10);
            self.file
                .read_exact_at(out, position as u64)
                .map_err(|_| FsError::Corrupted)?;
            self.reads.fetch_add(1, Relaxed);
            self.total.fetch_add(out.len(), Relaxed);
            if self.corrupt.load(Relaxed) != 0 {
                out[0] ^= 1;
            }
            Ok(out.len())
        }
    }

    impl Medium {
        fn counts(&self) -> (usize, usize) {
            (self.reads.load(Relaxed), self.total.load(Relaxed))
        }
    }

    #[test]
    #[ignore = "requires ORBITA_DESKTOP_SYSTEM_VOLUME and ORBITA_DESKTOP_SYSTEM_INDEX"]
    fn pinned_directory_deferred_modules_and_exact_permissions() {
        let medium = Arc::new(Medium {
            file: File::open(std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").unwrap()).unwrap(),
            reads: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            corrupt: AtomicUsize::new(0),
        });
        let mut metadata =
            std::fs::read(std::env::var_os("ORBITA_DESKTOP_SYSTEM_INDEX").unwrap()).unwrap();
        for pos in [0, 16, HEADER, TABLE_END, ARCHIVE_INDEX_BYTES - 1] {
            metadata[pos] ^= 1;
            assert!(DesktopArchive::new(medium.clone(), Arc::new(metadata.clone())).is_err());
            metadata[pos] ^= 1;
        }
        let index = Arc::new(metadata);
        let source: Arc<dyn FileSource> = medium.clone();
        let start = Instant::now();
        let system: DesktopSystem = DesktopArchive::new(source.clone(), index.clone())
            .unwrap()
            .into();
        let admitted = start.elapsed().as_micros();
        assert!(Arc::ptr_eq(system.archive().unwrap(), &source));
        assert!(Arc::ptr_eq(system.version(), &index));
        assert_eq!(medium.counts(), (0, 0));
        let main = Synthetic::new(2 << 20);
        let fs = system
            .clone()
            .mount_file("/usr/bin/Viewer", main.clone())
            .unwrap();
        let mounted = start.elapsed().as_micros();
        let linker = medium.counts();
        assert_eq!(main.totals(), (0, 0));
        assert!(linker.1 < 1 << 20);
        assert_eq!(fs.command_images.len(), 1);
        assert_eq!(fs.pending.files.len(), 680);
        assert_eq!(fs.links.len(), 78);
        assert!(fs.pending.owner.is_some() && fs.pending.system.is_some());
        assert!(fs.file(INTERPRETER).unwrap().starts_with(b"ORBIMG\x03\x01"));
        assert_eq!(medium.counts(), linker);

        for module in REQUIRED {
            let path = fs.resolve(&[LIB, module].concat()).unwrap();
            let file = fs.pending.files.get(&path).unwrap();
            assert_eq!(fs.permissions(&path), Some(0o555));
            let prefix = file.read(0, 736).unwrap();
            assert!(prefix.starts_with(b"ORBIMG\x04\x01"));
        }
        let headers = medium.counts();
        let libc = fs.resolve("/lib/x86_64-linux-gnu/libc.so.6").unwrap();
        let member = fs.pending.files.get(&libc).unwrap();
        assert!(member.pages(0, 4096, 5).unwrap().is_none());
        assert!(member.pages(0, 4096, 3).unwrap().is_none());
        assert_eq!(medium.counts(), headers);
        assert!(member.pages(0, 4096, 1).unwrap().is_some());

        for module in REQUIRED {
            let bytes = fs.file(&[LIB, module].concat()).unwrap();
            crate::image::validate_library(&bytes).unwrap();
        }
        let required = medium.counts();
        let mut checked = 0;
        for (path, member) in &fs.pending.files {
            if path.starts_with("/usr/bin/") {
                continue;
            }
            let data = member.read(0, member.len).unwrap();
            if library(path) {
                crate::image::validate_library(&data).unwrap();
            }
            checked += 1;
        }
        assert_eq!(checked, 679);
        std::println!(
            "system-index index={} admit_us={admitted} through_mount_us={mounted} linker={linker:?} headers={headers:?} required={required:?} coverage={:?}",
            index.len(),
            medium.counts(),
        );
        // Returning different bytes on the next read of the very same
        // handle must not deliver a slice or leave the family operational.
        medium.corrupt.store(1, Relaxed);
        let file = fs
            .pending
            .files
            .iter()
            .find(|(path, _)| data_file(path))
            .unwrap()
            .1;
        assert!(file.read(0, 1).is_err());
        assert!(fs.pending.failed());
        assert!(member.read(0, 1).is_err());
        assert!(system.into_store().is_err());
    }
}
