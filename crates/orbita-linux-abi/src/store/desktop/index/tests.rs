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
    for i in 0..144 {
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
            #[cfg(feature = "source-index-reads")]
            reads: reads::Probe::new(VOLUME_BYTES),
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

#[cfg(feature = "archive-batch")]
mod batch {
    use super::*;
    use core::sync::atomic::AtomicUsize;
    use orbita_fs::FsError;

    struct Batch {
        small: Arc<Synthetic>,
        attempts: AtomicUsize,
        bytes: AtomicUsize,
        mode: usize,
    }

    impl FileSource for Batch {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("whole file requested")
        }

        fn range_len(&self) -> Option<usize> {
            self.small.range_len()
        }

        fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
            self.small.read_at(at, out)
        }

        fn try_read_batch_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
            assert!(at.is_multiple_of(PAGE) && out.len().is_multiple_of(PAGE));
            assert!(out.len() > 64 << 10 && out.len() <= 256 << 10);
            let call = self.attempts.fetch_add(1, Relaxed);
            if self.mode == 1 {
                return Ok(None);
            }
            self.bytes.fetch_add(out.len(), Relaxed);
            for (i, page) in out.chunks_mut(PAGE).enumerate() {
                page.fill((at / PAGE + i + 1) as u8);
            }
            if at == 0 {
                out[..4].copy_from_slice(b"\x7fELF");
            }
            if call == 1 {
                match self.mode {
                    2 => return Err(FsError::Corrupted),
                    3 => return Ok(Some(out.len() - 1)),
                    4 => *out.last_mut().unwrap() ^= 1,
                    5 => TEST_ROOT.set(Some(8192)),
                    6 => self.small.len.store(VOLUME_BYTES - 1, Relaxed),
                    _ => {}
                }
            }
            Ok(Some(out.len()))
        }
    }

    fn open(mode: usize) -> (Arc<Batch>, Indexed) {
        let (small, mut reader) = synthetic();
        let medium = Arc::new(Batch {
            small, attempts: AtomicUsize::new(0), bytes: AtomicUsize::new(0), mode,
        });
        reader.file = DesktopFile::open(medium.clone()).unwrap();
        (medium, reader)
    }

    #[test]
    fn one_range_keeps_the_same_page_cover_for_wide_and_declined_reads() {
        let span = PAGE + 123..PAGE * 131 - 99;
        let (ordinary, narrow) = synthetic();
        let expected = narrow.copy(span.clone()).unwrap();
        assert_eq!(ordinary.totals(), (9, 130 * PAGE));
        for mode in [0, 1] {
            let (medium, reader) = open(mode);
            for pass in 1..=2 {
                assert_eq!(reader.copy(span.clone()).unwrap(), expected);
                let (small, bytes) = medium.small.totals();
                let wide = medium.bytes.load(Relaxed);
                assert_eq!(bytes + wide, pass * 130 * PAGE);
                assert_eq!(small, pass * if mode == 0 { 1 } else { 9 });
                assert_eq!(medium.attempts.load(Relaxed), pass * if mode == 0 { 2 } else { 8 });
                assert_eq!(wide, if mode == 0 { pass * 128 * PAGE } else { 0 });
            }
        }
    }

    #[test]
    fn reject_an_entire_range_after_a_damaged_late_batch_with_no_retry_or_prefix() {
        for mode in 2..=6 {
            let (medium, reader) = open(mode);
            assert_eq!(reader.copy(0..PAGE * 130), Err(5));
            assert!(reader.failed());
            TEST_ROOT.set(Some(4096));
            medium.small.len.store(VOLUME_BYTES, Relaxed);
            assert_eq!(reader.copy(0..PAGE), Err(5));
            assert_eq!(medium.attempts.load(Relaxed), 2);
            assert_eq!(medium.bytes.load(Relaxed), 128 * PAGE);
            assert_eq!(medium.small.totals(), (0, 0));
        }
    }
}

#[cfg(feature = "source-desktop-extra")]
#[test]
fn extra_range_limits_are_independent_and_either_owner_can_stop_the_pair() {
    use orbita_compat::native::image::source::EXTRA_BYTES;
    let (_, base) = synthetic();
    let (source, _) = synthetic();
    let wrong = DesktopFile::open(source.clone()).unwrap();
    assert!(extra::Supplement::parse(Arc::new(vec![]), wrong, 28, 0).is_err());
    assert_eq!(source.totals(), (0, 0));
    let more = Synthetic::new(EXTRA_BYTES);
    let extra = Rc::new(extra::Supplement {
        index: Arc::new(vec![0; HEADER + EXTRA_BYTES.div_ceil(PAGE) * 32]),
        directory: Directory::default(),
        prefixes: BTreeMap::new(),
        file: DesktopFile::open(more.clone()).unwrap(),
        failed: Cell::new(false),
        #[cfg(feature = "source-index-reads")]
        reads: reads::Probe::default(),
    });
    assert!(extra.copy(EXTRA_BYTES - 1..EXTRA_BYTES + 1).is_err());
    assert_eq!(more.totals(), (0, 0));
    let paired = extra::both(Rc::new(base), extra.clone());
    assert!(paired.authorized());
    assert!(extra.copy(0..1).is_err());
    assert_eq!(more.totals(), (1, PAGE));
    assert!(paired.failed() && !paired.authorized());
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
        #[cfg(feature = "archive-batch")]
        wide: bool,
    }

    impl FileSource for Medium {
        #[cfg(feature = "source-index-reads")]
        fn range_usage(&self) -> Option<(u64, u64)> {
            // A deterministic tick per transfer, never a wall-clock measurement.
            let (operations, bytes) = self.counts();
            Some((operations as u64, (bytes / 512) as u64))
        }

        fn range_len(&self) -> Option<usize> {
            self.file.metadata().ok().map(|m| m.len() as usize)
        }

        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            panic!("whole tar requested")
        }

        fn read_at(&self, position: usize, out: &mut [u8]) -> Result<usize, FsError> {
            assert!(position.is_multiple_of(PAGE) && out.len() <= 64 << 10);
            self.transfer(position, out)
        }

        #[cfg(feature = "archive-batch")]
        fn try_read_batch_at(&self, position: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
            if !self.wide || self.reads.load(Relaxed) == 0 {
                return Ok(None);
            }
            assert!(position.is_multiple_of(PAGE) && out.len().is_multiple_of(PAGE));
            assert!(out.len() > 64 << 10 && out.len() <= 256 << 10);
            self.transfer(position, out).map(Some)
        }
    }

    impl Medium {
        fn transfer(&self, position: usize, out: &mut [u8]) -> Result<usize, FsError> {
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

        fn counts(&self) -> (usize, usize) {
            (self.reads.load(Relaxed), self.total.load(Relaxed))
        }
    }

    #[cfg(feature = "source-desktop-extra")]
    #[test]
    #[ignore = "requires the pinned base and supplementary tar/index pairs"]
    fn independent_supplement_admits_only_its_closure_and_checks_each_page() {
        use orbita_compat::native::image::source::{DesktopSupplement, EXTRA_BYTES};
        let medium = |key| Arc::new(Medium {
            file: File::open(std::env::var_os(key).unwrap()).unwrap(),
            reads: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            corrupt: AtomicUsize::new(0),
            #[cfg(feature = "archive-batch")]
            wide: false,
        });
        let base = medium("ORBITA_DESKTOP_SYSTEM_VOLUME");
        let more = medium("ORBITA_DESKTOP_EXTRA_VOLUME");
        let index = Arc::new(std::fs::read(std::env::var_os("ORBITA_DESKTOP_SYSTEM_INDEX").unwrap()).unwrap());
        let meta = Arc::new(std::fs::read(std::env::var_os("ORBITA_DESKTOP_EXTRA_INDEX").unwrap()).unwrap());
        assert!(DesktopSupplement::new(more.clone(), index.clone()).is_err());
        assert!(DesktopSupplement::new(base.clone(), meta.clone()).is_err());
        assert!(DesktopArchive::new(base.clone(), meta.clone()).is_err());
        assert!(DesktopArchive::new(more.clone(), index.clone()).is_err());
        for pos in [0, 16, HEADER, meta.len() - 1] {
            let mut wrong = meta.as_ref().clone();
            wrong[pos] ^= 1;
            assert!(DesktopSupplement::new(more.clone(), Arc::new(wrong)).is_err());
        }
        let mut system: DesktopSystem = DesktopArchive::new(base.clone(), index.clone()).unwrap().into();
        let supplement = DesktopSupplement::new(more.clone(), meta.clone()).unwrap();

        let ordinary = Indexed::parse(index, DesktopFile::open(base.clone()).unwrap(), 680, 76).unwrap();
        let added = extra::open(&ordinary, supplement.clone()).unwrap();
        for wrong in [
            extra::LIST.replacen("libc.so.6", "libmissing.so.1", 1),
            extra::LIST.replacen("21 deb-", "25 deb-", 1),
            extra::LIST.replacen("libasound.so.2", "libc.so.6", 1),
            extra::LIST.replacen("libc.so.6", "../libc.so.6", 1),
        ] {
            assert!(extra::verify(&ordinary, &added, &wrong).is_err());
        }
        let source = DesktopFile::open(more.clone()).unwrap();
        assert!(Indexed::<VOLUME_BYTES>::parse(meta.clone(), source, 680, 76).is_err());
        let source = DesktopFile::open(more.clone()).unwrap();
        assert!(Indexed::<EXTRA_BYTES>::parse(meta, source, 28, 1).is_err());
        assert_eq!(system.bytes(), VOLUME_BYTES);
        system.supplement = Some(supplement);
        assert_eq!(system.bytes(), VOLUME_BYTES + EXTRA_BYTES);
        assert_eq!(base.counts(), (0, 0));
        assert_eq!(more.counts(), (0, 0));

        let fs = system.mount_file("/usr/bin/Viewer", Synthetic::new(2 << 20)).unwrap();
        assert_eq!(fs.command_images.len(), 1);
        assert_eq!(fs.pending.files.len(), 680 + 28);
        assert_eq!(fs.links.len(), 78);
        assert!(base.counts().0 > 0);
        assert_eq!(more.counts(), (0, 0));
        for (path, extent) in &added.directory.files {
            let file = fs.pending.files.get(path).unwrap();
            assert_eq!(file.len, extent.len());
            assert_eq!(fs.permissions(path), Some(0o555));
            let before = more.counts();
            assert!(file.pages(0, 4096, 3).unwrap().is_none());
            assert_eq!(more.counts(), before);
            let bytes = file.read(0, file.len).unwrap();
            crate::image::validate_library(&bytes).unwrap();
        }
        assert!(!fs.pending.failed());
        let key = [LIB, "libnss3.so"].concat();
        let file = fs.pending.files.get(&key).unwrap();
        more.corrupt.store(1, Relaxed);
        assert!(file.read(0, 1).is_err());
        assert!(fs.pending.failed());
        let at = fs.resolve(&[LIB, "libc.so.6"].concat()).unwrap();
        let before = base.counts();
        assert!(fs.pending.files.get(&at).unwrap().read(0, 1).is_err());
        assert_eq!(base.counts(), before);
    }

    #[cfg(feature = "archive-batch")]
    #[test]
    #[ignore = "requires ORBITA_DESKTOP_SYSTEM_VOLUME and ORBITA_DESKTOP_SYSTEM_INDEX"]
    fn every_system_member_matches_with_fewer_requests_for_the_same_pages() {
        let index = Arc::new(std::fs::read(std::env::var_os("ORBITA_DESKTOP_SYSTEM_INDEX").unwrap()).unwrap());
        let open = |wide| {
            let medium = Arc::new(Medium {
                file: File::open(std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").unwrap()).unwrap(),
                reads: AtomicUsize::new(0),
                total: AtomicUsize::new(0),
                corrupt: AtomicUsize::new(0),
                wide,
            });
            let system: DesktopSystem = DesktopArchive::new(medium.clone(), index.clone()).unwrap().into();
            assert_eq!(medium.counts(), (0, 0));
            let fs = system.mount_file("/usr/bin/Viewer", Synthetic::new(2 << 20)).unwrap();
            (medium, fs)
        };
        let (small, a) = open(false);
        let (large, b) = open(true);
        assert!(a.file(INTERPRETER).unwrap() == b.file(INTERPRETER).unwrap());
        let loaders = (small.counts(), large.counts());
        assert!(loaders.1.0 < loaders.0.0 && loaders.0.1 == loaders.1.1);
        let mut checked = 0;
        for (path, member) in &a.pending.files {
            if path.starts_with("/usr/bin/") {
                continue;
            }
            let other = b.pending.files.get(path).unwrap();
            assert_eq!(member.len, other.len);
            assert!(member.read(0, member.len).unwrap() == other.read(0, other.len).unwrap());
            checked += 1;
        }
        assert_eq!(checked, 679);
        let (narrow, wide) = (small.counts(), large.counts());
        assert!(wide.0 < narrow.0 && wide.1 == narrow.1);
        std::println!("loader (requests, bytes)={loaders:?} all narrow={narrow:?} wide={wide:?}");
    }

    #[test]
    #[ignore = "requires ORBITA_DESKTOP_SYSTEM_VOLUME and ORBITA_DESKTOP_SYSTEM_INDEX"]
    fn pinned_directory_deferred_modules_and_exact_permissions() {
        let medium = Arc::new(Medium {
            file: File::open(std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").unwrap()).unwrap(),
            reads: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            corrupt: AtomicUsize::new(0),
            #[cfg(feature = "archive-batch")]
            wide: false,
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
        #[cfg(feature = "source-index-reads")]
        {
            let reader = fs.pending.system.as_ref().unwrap();
            let report = reader.index_reads().unwrap();
            report.check_pinned(required, REQUIRED.len());
            assert!(reader.index_reads().is_none());
            assert_eq!(medium.counts(), required);
        }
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
