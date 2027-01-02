use super::*;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

struct Source(usize, AtomicBool);
impl FileSource for Source {
    fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
        panic!("unexpected whole-file read")
    }
    fn range_len(&self) -> Option<usize> { Some(self.0) }
    fn range_failed(&self) -> bool { self.1.load(Ordering::Relaxed) }
    fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
        assert!(at + out.len() <= self.0 && out.len() <= 4096);
        out.fill(0x55);
        Ok(out.len())
    }
}

fn file(size: usize) -> Arc<Source> { Arc::new(Source(size, AtomicBool::new(false))) }

fn pair(owner: Arc<dyn FileSource>, library: Arc<dyn FileSource>) -> Pair {
    Pair {
        owner, library,
        #[cfg(feature = "source-desktop-origin-addon")]
        addon: None,
        #[cfg(feature = "source-desktop-origin-reporter")]
        reporter: None,
    }
}

fn reply() -> Vec<u8> {
    let mut data = Vec::from(*b"ORBRNG\x01\x01");
    for value in [LOADS[1][0], HEADERS as u32, 4, PROFILE] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    for row in LOADS {
        for value in row { data.extend_from_slice(&value.to_le_bytes()); }
    }
    data.extend_from_slice(&IMPORTS.to_le_bytes());
    data
}

#[test]
fn exact_private_catalog_does_not_replay_as_an_ordinary_desktop() {
    let mut data = reply();
    let main = plan(OWNER_BYTES, USED, &data).unwrap();
    assert_eq!(main.imports.count_ones(), 34);
    assert_eq!(main.spans.len(), 4);
    assert_eq!(main.spans[0].rights, 1);
    assert_eq!(main.spans[1].rights, 5);
    assert_eq!(main.spans[2].rights, 3);
    assert_eq!(main.spans[3].rights, 3);
    assert!(validate(
        OWNER_BYTES, USED, &data, 218_698_416..218_699_392,
        [736..764, 339_308..340_336], Some(1_299_812..1_300_750),
        super::super::GENERAL,
        #[cfg(feature = "source-desktop-tool")] None,
    ).is_err());
    assert!(plan(OWNER_BYTES - 1, USED, &data).is_err());
    assert!(plan(OWNER_BYTES, USED + 1, &data).is_err());
    for end in 0..data.len() { assert!(plan(OWNER_BYTES, USED, &data[..end]).is_err()); }
    for i in (0..8).chain(12..data.len()) {
        data[i] ^= 1;
        assert!(plan(OWNER_BYTES, USED, &data).is_err());
        data[i] ^= 1;
    }
    for entry in [0, LOADS[1][0] - 1, LOADS[1][0] + LOADS[1][2], LOADS[2][0]] {
        data[8..12].copy_from_slice(&entry.to_le_bytes());
        assert!(plan(OWNER_BYTES, USED, &data).is_err());
    }
}

#[test]
fn distinct_page_tables_are_authenticated_before_use_and_revocation_stops_both() {
    let main = file(OWNER_BYTES);
    let module = file(LIBRARY_BYTES);
    assert!(Pair::new(main.clone(), &[], module.clone(), &[]).is_err());
    assert!(Pair::new(main.clone(), &[], main.clone(), &[]).is_err());
    let pair = pair(main.clone(), module.clone());
    assert!(pair.available());
    for raw in [main, module] {
        raw.1.store(true, Ordering::Relaxed);
        assert!(!pair.available());
        raw.1.store(false, Ordering::Relaxed);
    }
    let one = file(7);
    let table = alloc::boxed::Box::leak(alloc::boxed::Box::new(
        <[u8; 32]>::from(Sha256::digest([0x55; 7])),
    ));
    let digest = Sha256::digest(table.as_slice()).into();
    assert!(bind(one.clone(), table, 7, OWNER_PAGES).is_err());
    assert!(bind(one.clone(), table, 7, LIBRARY_PAGES).is_err());
    assert!(bind(one.clone(), table, 8, digest).is_err());
    let verified = bind(one.clone(), table, 7, digest).unwrap();
    let mut bytes = [0; 3];
    assert_eq!(verified.read_at(4, &mut bytes), Ok(3));
    assert_eq!(bytes, [0x55; 3]);
    one.1.store(true, Ordering::Relaxed);
    assert!(verified.read_at(4, &mut bytes).is_err());
}

#[test]
fn both_installed_versions_are_required_and_replacements_never_rebind() {
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    let mut fs = MemoryVolume::new(
        VolumeId(9), BlockSize(4096), 262144,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/programs/.Discord.tools").unwrap();
    let raw: Arc<dyn FileSource> = file(OWNER_BYTES);
    let library = file(LIBRARY_BYTES);
    let pair = pair(raw.clone(), library.clone()).mount(&mut fs).unwrap();
    assert!(Arc::ptr_eq(pair.owner(), &fs.file_source(OWNER_PATH).unwrap()));
    assert!(Arc::ptr_eq(pair.library(), &fs.file_source(LIBRARY_PATH).unwrap()));
    assert!(!Arc::ptr_eq(pair.owner(), &raw));
    let other = self::pair(file(OWNER_BYTES), file(LIBRARY_BYTES));
    assert!(matches!(other.mount(&mut fs), Err(FsError::AlreadyExists)));
    assert!(Arc::ptr_eq(pair.owner(), &fs.file_source(OWNER_PATH).unwrap()));
    fs.remove_path(LIBRARY_PATH).unwrap();
    fs.install_source(LIBRARY_PATH, LIBRARY_BYTES, library.clone()).unwrap();
    assert!(!Arc::ptr_eq(pair.library(), &fs.file_source(LIBRARY_PATH).unwrap()));
    library.1.store(true, Ordering::Relaxed);
    assert!(!pair.available());
}

#[cfg(feature = "source-desktop-origin-addon")]
#[test]
fn optional_extension_has_a_distinct_slot_table_and_revocation() {
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    let mut fs = MemoryVolume::new(
        VolumeId(9), BlockSize(4096), 262144,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/programs/.Discord.tools").unwrap();
    assert_ne!(ADDON_PAGES, OWNER_PAGES);
    assert_ne!(ADDON_PAGES, LIBRARY_PAGES);
    let addon = file(ADDON_BYTES);
    static BAD: [u8; ADDON_BYTES.div_ceil(4096) * 32] = [0; ADDON_BYTES.div_ceil(4096) * 32];
    assert!(bind(addon.clone(), &BAD, ADDON_BYTES, ADDON_PAGES).is_err());
    assert!(Pair::install_with_addon(
        &mut fs, addon.clone(), &[], file(LIBRARY_BYTES), &[], addon.clone(), &BAD,
    ).is_err());
    let make = || {
        let mut set = pair(file(OWNER_BYTES), file(LIBRARY_BYTES));
        set.addon = Some(addon.clone());
        set
    };
    fs.install_source(ADDON_PATH, ADDON_BYTES, addon.clone()).unwrap();
    assert!(matches!(make().mount(&mut fs), Err(FsError::AlreadyExists)));
    for path in [OWNER_PATH, LIBRARY_PATH] {
        assert!(matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)));
    }
    fs.remove_path(ADDON_PATH).unwrap();
    let set = make().mount(&mut fs).unwrap();
    let original = set.addon().unwrap();
    assert!(Arc::ptr_eq(original, &fs.file_source(ADDON_PATH).unwrap()));
    assert!(set.available());
    fs.remove_path(ADDON_PATH).unwrap();
    fs.install_source(ADDON_PATH, ADDON_BYTES, addon.clone()).unwrap();
    assert!(!Arc::ptr_eq(original, &fs.file_source(ADDON_PATH).unwrap()));
    addon.1.store(true, Ordering::Relaxed);
    assert!(!set.available());
}

#[cfg(feature = "source-desktop-origin-reporter")]
#[test]
fn verified_reporter_has_a_distinct_slot_table_and_revocation() {
    use reporter::PAGES;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};
    let mut fs = MemoryVolume::new(
        VolumeId(9), BlockSize(4096), 262144,
        FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    fs.create_dir_all("/programs/.Discord.tools").unwrap();
    assert_ne!(PAGES, OWNER_PAGES);
    assert_ne!(PAGES, LIBRARY_PAGES);
    let child = file(reporter::BYTES);
    static BAD: [u8; reporter::BYTES.div_ceil(4096) * 32] = [0; reporter::BYTES.div_ceil(4096) * 32];
    assert!(bind(child.clone(), &BAD, reporter::BYTES, PAGES).is_err());
    assert_ne!(PAGES, ADDON_PAGES);
    assert!(Pair::install_with_reporter(
        &mut fs, (child.clone(), &[]), (file(LIBRARY_BYTES), &[]),
        (file(ADDON_BYTES), &[]), (child.clone(), &BAD),
    ).is_err());
    let make = || {
        let mut set = pair(file(OWNER_BYTES), file(LIBRARY_BYTES));
        set.reporter = Some(child.clone());
        assert!(!set.available());
        set.addon = Some(file(ADDON_BYTES));
        set
    };
    fs.install_source(reporter::PATH, reporter::BYTES, child.clone()).unwrap();
    assert!(matches!(make().mount(&mut fs), Err(FsError::AlreadyExists)));
    for path in [OWNER_PATH, LIBRARY_PATH, ADDON_PATH] {
        assert!(matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)));
    }
    fs.remove_path(reporter::PATH).unwrap();
    let set = make().mount(&mut fs).unwrap();
    let original = set.reporter().unwrap();
    assert!(Arc::ptr_eq(original, &fs.file_source(reporter::PATH).unwrap()));
    assert!(set.available());
    fs.remove_path(reporter::PATH).unwrap();
    fs.install_source(reporter::PATH, reporter::BYTES, child.clone()).unwrap();
    assert!(!Arc::ptr_eq(original, &fs.file_source(reporter::PATH).unwrap()));
    child.1.store(true, Ordering::Relaxed);
    assert!(!set.available());
}
