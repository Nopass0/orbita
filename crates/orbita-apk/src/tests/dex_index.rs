//! Directory lookups never issue launch authority or validate instructions.
use super::*;

const STEPS: &[u8] = include_bytes!("../../tests/stepsbase/StepsBase.apk");
const PAGE: &str = "Ldev/orbita/stepsbase/PageActivity;";
const BOOK: &str = "Ldev/orbita/stepsbase/BookActivity;";
const SECTION: &str = "Ldev/orbita/reading/SectionActivity;";
const TITLE: &str = "Ldev/orbita/reading/TitleActivity;";
const OWNER: &str = "Ldev/orbita/counter/CounterActivity;";
const BUNDLE: &str = "(Landroid/os/Bundle;)V";

fn word(bytes: &[u8], p: usize) -> usize {
    u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()) as usize
}

fn change(dex: &mut [u8], alter: impl FnOnce(&mut [u8], usize)) {
    use sha1::{Digest, Sha1};
    let first = word(dex, 100);
    alter(dex, first);
    let digest = Sha1::digest(&dex[32..]);
    dex[12..32].copy_from_slice(&digest);
    let checksum = adler2::adler32_slice(&dex[12..]);
    dex[8..12].copy_from_slice(&checksum.to_le_bytes());
}

fn altered_counter(alter: impl FnOnce(&mut [u8], usize)) -> Vec<u8> {
    let (manifest, mut dex) = parts();
    change(&mut dex, alter);
    zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)])
}

#[test]
fn signed_snapshot_and_static_view_agree_across_independent_dex_ids() {
    let package = Package::inspect(STEPS.to_vec()).unwrap();
    for index in [
        package.class_index().unwrap(),
        DexIndex::inspect(STEPS).unwrap(),
    ] {
        assert_eq!(index.classes(), 7);
        assert_eq!(index.dex_bytes(), 3060);
        assert!(index.directory_bytes() < 256);
        assert_eq!(
            index.lineage(PAGE).unwrap(),
            [PAGE, BOOK, SECTION, TITLE, "Landroid/app/Activity;"]
        );
        let class = |owner| index.class(owner).unwrap().unwrap();
        assert!(class(PAGE).method("onCreate", BUNDLE).is_none());
        assert!(
            class(PAGE)
                .method("finished", "(Landroid/view/View;)V")
                .is_some()
        );
        assert_eq!(class(SECTION).parent.as_deref(), Some(TITLE));
        for (owner, file) in [(BOOK, 1), (TITLE, 2)] {
            let found = class(owner);
            assert_eq!(found.file, file);
            assert!(found.method("onCreate", "()V").is_none());
            assert!(found.method("onCreate", "(Landroid/os/Bundle;)I").is_none());
            let method = found.method("onCreate", BUNDLE).unwrap();
            assert!(!method.direct);
            assert!(method.code_units > 0 && method.code_offset.is_some());
            assert!(found.method("<init>", "()V").unwrap().direct);
        }
        assert!(index.class("Landroid/app/Activity;").unwrap().is_none());
        assert!(index.lineage("Lmissing;").unwrap().is_empty());
        assert!(matches!(index.class("Lbad//name;"), Err(Error::Dex)));
    }
}

#[test]
fn unsigned_inspection_never_grants_the_package_lookup() {
    let bytes = altered_counter(|_, _| {});
    assert!(
        DexIndex::inspect(&bytes)
            .unwrap()
            .class(OWNER)
            .unwrap()
            .is_some()
    );
    let package = Package::inspect(bytes).unwrap();
    assert_eq!(package.installable(), Err(Error::SignerUnsupported));
    assert!(matches!(
        package.class_index(),
        Err(Error::SignerUnsupported)
    ));
}

#[test]
fn every_member_is_checked_before_any_lookup() {
    let (manifest, mut dex) = parts();
    let pair = |name, other: &[u8]| {
        let apk = zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", &dex),
            (name, other),
        ]);
        DexIndex::inspect(&apk).map(|index| index.classes())
    };
    assert_eq!(pair("classes3.dex", &dex), Err(Error::Multidex));
    assert_eq!(pair("classes2.dex", &dex), Err(Error::Multidex));
    let mut bad = dex.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(pair("classes2.dex", &bad), Err(Error::Integrity));
    let steps = Archive::open(STEPS).unwrap();
    dex = steps.extract("classes.dex", 65536).unwrap().unwrap();
    change(&mut dex, |bytes, first| {
        bytes.copy_within(first..first + 4, first + 32)
    });
    let apk = zip(&[("AndroidManifest.xml", &manifest), ("classes.dex", &dex)]);
    assert!(matches!(DexIndex::inspect(&apk), Err(Error::Dex)));
}

#[test]
fn checked_headers_cannot_hide_invalid_class_references_or_parent_cycles() {
    let outside = altered_counter(|bytes, def| bytes[def..def + 4].fill(255));
    assert!(matches!(DexIndex::inspect(&outside), Err(Error::Dex)));
    let overlapping = altered_counter(|bytes, _| bytes.copy_within(60..64, 68));
    assert!(matches!(DexIndex::inspect(&overlapping), Err(Error::Dex)));
    for bytes in [
        altered_counter(|bytes, def| bytes.copy_within(def..def + 4, def + 8)),
        altered_counter(|bytes, def| bytes[def + 8..def + 12].fill(255)),
        altered_counter(|bytes, def| bytes[def + 24..def + 28].fill(255)),
    ] {
        let index = DexIndex::inspect(&bytes).unwrap();
        assert!(matches!(index.class(OWNER), Err(Error::Dex)));
    }
}

#[test]
fn checked_signatures_and_ranges_apply_to_the_requested_owner_only() {
    let source = DexIndex::inspect(COUNTER)
        .unwrap()
        .class(OWNER)
        .unwrap()
        .unwrap();
    let code = source
        .method("onCreate", BUNDLE)
        .unwrap()
        .code_offset
        .unwrap();
    let bad_code = altered_counter(|bytes, _| bytes[code + 12..code + 16].fill(255));
    let bad_proto = altered_counter(|bytes, _| {
        let proto = word(bytes, 76);
        let count = word(bytes, 72);
        for row in (proto..proto + 12 * count).step_by(12) {
            bytes[row..row + 4].fill(255);
        }
    });
    let wrong_owner = altered_counter(|bytes, def| {
        let methods = word(bytes, 92);
        let count = word(bytes, 88);
        let owner = word(bytes, def);
        for row in (methods..methods + count * 8).step_by(8) {
            if u16::from_le_bytes(bytes[row..row + 2].try_into().unwrap()) as usize == owner {
                bytes.copy_within(def + 8..def + 10, row);
            }
        }
    });
    for bytes in [bad_code, bad_proto, wrong_owner] {
        let index = DexIndex::inspect(&bytes).unwrap();
        assert!(index.class("Lmissing;").unwrap().is_none());
        assert!(matches!(index.class(OWNER), Err(Error::Dex)));
    }
}

fn link(data: &[u8]) -> Result<ActivityLinks> {
    ActivityLinks::read_at(data.len(), |at, out| {
        out.copy_from_slice(data.get(at..at + out.len())?);
        Some(out.len())
    })
}

#[test]
fn constructor_links_match_the_installed_signed_multidex_chain() {
    use alloc::string::ToString;
    let package = Package::inspect(STEPS.to_vec()).unwrap();
    let index = package.class_index().unwrap();
    let links = link(STEPS).unwrap();
    assert_eq!(links.package, package.info().id);
    assert_eq!(links.classes, index.classes());
    assert_eq!(links.dex_bytes, index.dex_bytes());
    assert_eq!(links.dex_files, 2);
    assert_eq!(links.initial_field, None);
    let chain = index.lineage(PAGE).unwrap();
    assert_eq!(links.constructors.len(), chain.len() - 1);
    for (i, c) in links.constructors.iter().enumerate() {
        assert_eq!(c.owner, chain[i]);
        assert_eq!(c.parent, chain[i + 1]);
        let owner = index.class(&c.owner).unwrap().unwrap();
        assert_eq!(c.file, owner.file);
        assert_eq!(
            Some(c.code_offset),
            owner.method("<init>", "()V").unwrap().code_offset
        );
        assert_eq!(
            c.parent_file,
            index.class(&c.parent).unwrap().map(|p| p.file)
        );
    }
    assert!(
        links
            .constructors
            .iter()
            .any(|c| c.parent_file == Some(2) && c.file == 1)
    );
    let text = links.to_string();
    assert!(text.contains("signature unverified"));
    assert!(text.contains("no code executed or permissions granted"));
    let mut malicious = links;
    malicious.package = "bad\nforged".into();
    assert!(malicious.to_string().contains("bad\\nforged"));
}

#[test]
fn constructor_links_reject_wrong_opcode_receiver_and_method_id() {
    let code = link(COUNTER).unwrap().constructors[0].code_offset;
    for (offset, value) in [
        (0, 0x106e_u16),
        (0, 0x2070),
        (2, 0xffff),
        (4, 0x0001),
        (4, 0x0100),
    ] {
        // A standalone synthetic copy of our own D8 example, used solely as
        // parser input. The signed fixture and installer remain untouched.
        let bad = altered_counter(|bytes, _| {
            let p = code + 16 + offset;
            bytes[p..p + 2].copy_from_slice(&value.to_le_bytes());
        });
        assert!(link(&bad).is_err());
    }
    for short in [None, Some(0), Some(1024)] {
        assert_eq!(
            ActivityLinks::read_at(COUNTER.len(), |_, _| short),
            Err(Error::Storage)
        );
    }
    assert_eq!(
        ActivityLinks::read_at(orbita_zip::MAX_INDEX + 1, |_, _| unreachable!()),
        Err(Error::Limit)
    );
}

#[cfg(feature = "storage")]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_activity_links_on_cold_orbitafs_never_load_the_whole_package() {
    extern crate std;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, MemoryVolume, VolumeId};
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::Mutex;

    struct Cold {
        file: Mutex<std::fs::File>,
        bytes: AtomicUsize,
    }
    impl FileSource for Cold {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            panic!("no whole-file fallback for a cold APK")
        }
        fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
            assert!(out.len() <= 65536);
            self.bytes.fetch_add(out.len(), Ordering::Relaxed);
            let mut file = self.file.lock().unwrap();
            assert_eq!(file.seek(SeekFrom::Start(at as u64)).unwrap(), at as u64);
            file.read_exact(out).unwrap();
            Ok(out.len())
        }
    }

    for (source, expected, files, classes) in [
        ("ORBITA_TELEGRAM_X_APK", 6699962, 3, 14539),
        ("ORBITA_TELEGRAM_X_1752_APK", 7698972, 4, 22755),
    ] {
        let file = std::fs::File::open(std::env::var_os(source).unwrap()).unwrap();
        let size = file.metadata().unwrap().len() as usize;
        let cold = Arc::new(Cold {
            file: Mutex::new(file),
            bytes: Default::default(),
        });
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            32768,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user").unwrap();
        let path = "/home/user/local.apk";
        fs.install_source(path, size, cold.clone()).unwrap();
        let before = fs.revision();
        assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
        let links = storage::activity_links(&fs, path).unwrap();
        assert_eq!((links.dex_files, links.classes), (files, classes));
        assert_eq!(cold.bytes.load(Ordering::Relaxed), expected);
        assert_eq!(fs.revision(), before);
        assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
        std::println!("{source} OrbitaFS read {expected} of {size} bytes\n{links}");
    }
}
