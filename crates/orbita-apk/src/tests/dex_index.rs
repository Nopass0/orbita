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
mod cold {
    use super::*;
    extern crate std;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, MemoryVolume, VolumeId};
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::Mutex;

    struct Cold {
        size: usize,
        file: Mutex<std::fs::File>,
        bytes: AtomicUsize,
        calls: AtomicUsize,
    }
    impl FileSource for Cold {
        fn range_len(&self) -> Option<usize> {
            Some(self.size)
        }
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            panic!("no whole-file fallback for a cold APK")
        }
        fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
            assert!(out.len() <= 65536);
            self.bytes.fetch_add(out.len(), Ordering::Relaxed);
            self.calls.fetch_add(1, Ordering::Relaxed);
            let mut file = self.file.lock().unwrap();
            assert_eq!(file.seek(SeekFrom::Start(at as u64)).unwrap(), at as u64);
            file.read_exact(out).unwrap();
            Ok(out.len())
        }
    }

    const PATH: &str = "/home/user/local.apk";
    fn open(source: &str) -> (MemoryVolume, Arc<Cold>, usize) {
        let file = std::fs::File::open(std::env::var_os(source).unwrap()).unwrap();
        let size = file.metadata().unwrap().len() as usize;
        let cold = Arc::new(Cold {
            size,
            file: Mutex::new(file),
            bytes: Default::default(),
            calls: Default::default(),
        });
        let block = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block,
            65536,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user").unwrap();
        let path = PATH;
        fs.install_source(path, size, cold.clone()).unwrap();
        (fs, cold, size)
    }

    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
    fn telegram_x_activity_links_on_cold_orbitafs_never_load_the_whole_package() {
        for (source, expected, files, classes) in [
            ("ORBITA_TELEGRAM_X_APK", 6699962, 3, 14539),
            ("ORBITA_TELEGRAM_X_1752_APK", 7698972, 4, 22755),
        ] {
            let (fs, cold, size) = open(source);
            let path = PATH;
            let before = fs.revision();
            assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
            let links = storage::activity_links(&fs, path).unwrap();
            assert_eq!((links.dex_files, links.classes), (files, classes));
            assert_eq!(cold.bytes.load(Ordering::Relaxed), expected);
            assert_eq!(fs.revision(), before);
            assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
            assert_eq!(
                storage::signed_startup(&fs, path).unwrap_err(),
                SignatureError::Rejected(Signature::RsaSize(1024))
            );
            assert_eq!(
                storage::signed_modules(&fs, path).unwrap_err(),
                SignatureError::Rejected(Signature::RsaSize(1024))
            );
            assert_eq!(fs.revision(), before);
            std::println!("{source} OrbitaFS read {expected} of {size} bytes\n{links}");
        }
    }

    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK from Telegram-FOSS-Team 10.14.3"]
    fn foss_card_streams_one_pass_and_keeps_install_limits() {
        let (fs, cold, size) = open("ORBITA_TELEGRAM_FOSS_APK");
        assert_eq!(size, 125978938);
        let before = fs.revision();
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        assert_eq!(cold.bytes.load(Ordering::Relaxed), 0);
        let mut card = storage::preview(&fs, PATH).unwrap();
        let header_bytes = cold.bytes.load(Ordering::Relaxed);
        let header_calls = cold.calls.load(Ordering::Relaxed);
        assert_eq!(header_bytes, 1_335_129);
        assert_eq!(header_calls, 9_284);
        assert_eq!(card.size(), size);
        assert_eq!(card.info.id, "org.telegram.messenger.beta");
        assert_eq!(card.info.version_code, 49279);
        assert_eq!(card.info.min_sdk, Some(19));
        assert_eq!(card.info.target_sdk, Some(33));
        assert_eq!(card.info.dex_files, 6);
        assert_eq!(card.info.abis.len(), 4);
        assert_eq!(
            card.info.launcher.as_deref(),
            Some("org.telegram.ui.LaunchActivity")
        );
        assert_eq!(
            card.info.launcher_alias.as_deref(),
            Some("org.telegram.messenger.DefaultIcon")
        );
        let mut steps = 0;
        loop {
            assert!(card.percent() < 100);
            assert_eq!(card.signature(), None);
            assert_eq!(card.file_sha256(), None);
            let percent = card.percent();
            let bytes = cold.bytes.load(Ordering::Relaxed);
            let calls = cold.calls.load(Ordering::Relaxed);
            let done = card.advance();
            steps += 1;
            assert!(cold.bytes.load(Ordering::Relaxed) - bytes <= 256 * 1024);
            assert!(cold.calls.load(Ordering::Relaxed) - calls <= 4);
            assert_eq!(card.error(), None);
            assert!(card.percent() >= percent);
            if done {
                break;
            }
            assert!(steps < size.div_ceil(256 * 1024));
        }
        assert_eq!(card.percent(), 100);
        assert!(card.advance());
        assert_eq!(cold.bytes.load(Ordering::Relaxed), header_bytes + size);
        assert_eq!(
            cold.calls.load(Ordering::Relaxed),
            header_calls + size.div_ceil(65536)
        );
        let hex =
            |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        let Signature::V2(cert) = card.signature().unwrap() else {
            panic!("v2 verification failed")
        };
        let file = hex(card.file_sha256().unwrap());
        let cert = hex(cert);
        assert_eq!(
            file,
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        assert_eq!(
            cert,
            "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
        );
        let (info, length) = storage::metadata(&fs, PATH).unwrap();
        assert_eq!(length, size);
        assert_eq!(info, card.info);
        let metadata = cold.bytes.load(Ordering::Relaxed) - header_bytes - size;
        assert!(metadata < size);
        assert_eq!(fs.revision(), before);
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        assert!(storage::catalog(&fs).unwrap().is_empty());
        std::println!(
            "{} v{} {} DEX {:?}\nheader {header_bytes} bytes in {header_calls} reads, full pass {size} bytes in {steps} polls, separate metadata {metadata} bytes\nfile {file}\nv2 certificate {cert}",
            card.info.id,
            card.info.version_code,
            card.info.dex_files,
            card.info.abis
        );
    }

    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK from Telegram-FOSS-Team 10.14.3"]
    fn verified_foss_primary_selector_for_cold_orbitafs() {
        let (fs, cold, size) = open("ORBITA_TELEGRAM_FOSS_APK");
        assert_eq!(size, 125978938);
        let before = fs.revision();
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        let report = storage::signed_startup(&fs, PATH).unwrap();
        let r = &report.reads;
        assert_eq!(
            cold.bytes.load(Ordering::Relaxed),
            r.verification_bytes + r.page_bytes
        );
        assert_eq!(
            cold.calls.load(Ordering::Relaxed),
            r.verification_calls + r.page_calls
        );
        assert_eq!(report.package, "org.telegram.messenger.beta");
        assert_eq!(report.files, 6);
        assert_eq!(report.dex_bytes, 3249420);
        assert_eq!(report.classes, 1073);
        assert_eq!(fs.revision(), before);
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        assert!(fs.file_source(PATH).is_ok());
        std::println!("OrbitaFS cold {report}");
    }

    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
    fn verified_foss_signed_class_path_without_execution() {
        let (fs, cold, size) = open("ORBITA_TELEGRAM_FOSS_APK");
        let before = fs.revision();
        assert_eq!(size, 125_978_938);
        let index = storage::signed_class_path(&fs, PATH).unwrap();
        assert_eq!(index.package, "org.telegram.messenger.beta");
        assert_eq!((index.files, index.classes()), (6, 32_710));
        let hex =
            |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        assert_eq!(
            hex(index.verified.file_sha256),
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        assert_eq!(
            hex(index.verified.certificate_sha256),
            "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
        );
        let reads = cold.calls.load(Ordering::Relaxed);
        for (name, file, ty) in [
            ("androidx.multidex.MultiDex", 1, 430),
            ("androidx.multidex.MultiDexExtractor", 1, 434),
            ("org.telegram.messenger.ApplicationLoaderImpl", 1, 2179),
            ("j$.lang.Iterable$-CC", 2, 11),
            ("j$.lang.Iterable", 2, 13),
            ("androidx.fragment.app.FragmentActivity", 3, 2830),
            ("com.google.zxing.qrcode.decoder.Decoder", 4, 583),
            ("org.telegram.ui.LaunchActivity", 5, 6998),
            ("org.telegram.ui.Components.AlertsCreator", 6, 2153),
        ] {
            let hit = index.lookup(name).unwrap().unwrap();
            std::println!("{name} {hit:?}");
            assert_eq!((hit.file, hit.type_id), (file, ty));
            assert_eq!(hit.descriptor, format!("L{};", name.replace('.', "/")));
        }
        assert_eq!(
            index
                .lookup("org.telegram.ui.LaunchActivity")
                .unwrap()
                .unwrap()
                .parent_definition,
            Some((5, 2644))
        );
        assert_eq!(index.lookup("androidx.multidex.Unknown"), Ok(None));
        assert_eq!(
            index.lookup("android.support.multidex.MultiDex"),
            Err(Error::Framework)
        );
        assert_eq!(cold.calls.load(Ordering::Relaxed), reads);
        assert_eq!(
            reads,
            index.reads.verification_calls + index.reads.page_calls
        );
        assert_eq!(fs.revision(), before);
        assert!(fs.file_source(PATH).is_ok());
        std::println!("Signed class path {:?}", index.reads);
    }

    #[test]
    #[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
    fn verified_foss_module_references_do_not_run_or_grant_component_access() {
        let (fs, cold, size) = open("ORBITA_TELEGRAM_FOSS_APK");
        assert_eq!(size, 125978938);
        let before = fs.revision();
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        let report = storage::signed_modules(&fs, PATH).unwrap();
        let transferred = cold.bytes.load(Ordering::Relaxed);
        assert_eq!(
            cold.calls.load(Ordering::Relaxed),
            report.reads.verification_calls + report.reads.page_calls
        );
        assert_eq!(fs.revision(), before);
        assert_eq!(storage::snapshot(&fs, PATH).err(), Some(Error::Limit));
        assert!(fs.file_source(PATH).is_ok());
        let hex =
            |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        assert_eq!(
            hex(report.verified.file_sha256),
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        assert_eq!(
            hex(report.verified.certificate_sha256),
            "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
        );
        std::println!("{report}\n{:?}", report.reads);
        assert_eq!((report.files, report.selected), (6, 4));
        assert_eq!(
            (report.dex_bytes, report.selected_bytes, report.dex_capacity),
            (44_587_180, 33_843_144, 10_630_444)
        );
        assert_eq!(
            report.reads.verification_bytes + report.reads.page_bytes,
            transferred
        );
        let link = |name| {
            report
                .links
                .iter()
                .find(|l| l.name == name && l.source == 5 && l.target == 3)
                .unwrap()
        };
        let init = link("<init>");
        assert_eq!(
            (init.reference, init.method, init.offset),
            (2230, 20388, 0x250908)
        );
        assert!(init.owner.ends_with("/FragmentActivity;"));
        let create = link("onCreate");
        assert_eq!(
            (create.reference, create.method, create.offset),
            (12352, 20418, 0x250b40)
        );
        assert_eq!(create.owner, init.owner);
        assert!(create.requested.ends_with("/BasePermissionsActivity;"));
        let provider = report
            .entries
            .iter()
            .find(|e| e.owner.ends_with("/CallNotificationSoundProvider;"))
            .unwrap();
        assert_eq!(provider.file, 4);
        let pair = provider.provider.as_ref().unwrap();
        assert_eq!((pair.init, pair.create, pair.operations), (33787, 33791, 4));
        assert!(pair.native_bytes.is_some_and(|n| n > 0));
        assert_eq!(
            report
                .entries
                .iter()
                .filter(|e| e.provider.is_some())
                .count(),
            1
        );
        assert!(format!("{report}").contains("no registration"));
        assert!(
            provider
                .methods
                .iter()
                .any(|m| m.id == 33791 && m.code_offset == Some(0x401158))
        );
    }

    #[test]
    fn revoked_or_changed_source_has_no_file_fallback_or_stale_report() {
        struct Device {
            calls: AtomicUsize,
            fail: usize,
            mode: Error,
        }
        impl FileSource for Device {
            fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
                panic!("a failed range must not trigger materialization")
            }
            fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
                out.copy_from_slice(&COUNTER[at..at + out.len()]);
                let count = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
                if count >= self.fail {
                    if self.mode == Error::Storage {
                        return Err(FsError::InvalidHandle);
                    }
                    out[0] ^= 1;
                }
                Ok(out.len())
            }
        }
        let report = signed_primary(COUNTER).unwrap();
        let last = report.reads.verification_calls + report.reads.page_calls;
        for (fail, mode) in [
            (1, Error::Storage),
            (report.reads.verification_calls, Error::Storage),
            (last, Error::Storage),
            (last, Error::Changed),
        ] {
            let block = BlockSize(4096);
            let mut fs = MemoryVolume::new(
                VolumeId(1),
                block,
                128,
                FsCapabilities {
                    block_size: block,
                    features: &[],
                },
            );
            fs.create_dir_all("/home/user").unwrap();
            let source = Arc::new(Device {
                calls: AtomicUsize::new(0),
                fail,
                mode,
            });
            fs.install_source(PATH, COUNTER.len(), source.clone())
                .unwrap();
            let revision = fs.revision();
            assert_eq!(
                storage::signed_startup(&fs, PATH).unwrap_err(),
                SignatureError::Input(mode)
            );
            assert_eq!(fs.revision(), revision);
            assert_eq!(source.calls.load(Ordering::Relaxed), fail);
            source.calls.store(0, Ordering::Relaxed);
            assert_eq!(
                storage::signed_modules(&fs, PATH).unwrap_err(),
                SignatureError::Input(mode)
            );
            assert_eq!(fs.revision(), revision);
            assert_eq!(source.calls.load(Ordering::Relaxed), fail);
        }
    }
}
fn signed_primary(data: &[u8]) -> core::result::Result<SignedStartup, SignatureError> {
    SignedStartup::read_at(data.len(), |at, out| {
        assert!(out.len() <= 65536);
        out.copy_from_slice(data.get(at..at.checked_add(out.len())?)?);
        Some(out.len())
    })
}

#[test]
fn primary_selection_reports_temporary_and_retained_memory_without_granting_authority() {
    let data = include_bytes!("../../tests/application/Application.apk");
    let report = signed_primary(data).unwrap();
    assert_eq!(report.size, data.len());
    assert_eq!(report.package, "dev.orbita.application");
    assert_eq!(report.files, 1);
    assert_eq!(report.classes, 5);
    assert_eq!(report.entries.len(), 4);
    assert!(
        report
            .entries
            .iter()
            .all(|e| e.present && e.direct_constructor)
    );
    assert!(report.entries.iter().any(|e| {
        e.role == "Provider"
            && e.methods
                .iter()
                .any(|m| m.name == "onCreate" && m.signature == "()Z")
    }));
    assert!(report.reads.verification_bytes >= data.len());
    assert_eq!(report.reads.pages, 1);
    assert_eq!(report.reads.page_calls, 2);
    assert_eq!(report.reads.page_bytes, 2 * data.len());
    assert_eq!(report.reads.digest_bytes, 32);
    assert_eq!(report.reads.cache_bytes, data.len());
    assert!(report.retained_bytes() < data.len());
    let split = signed_primary(STEPS).unwrap();
    assert_eq!(split.files, 2);
    let full = DexIndex::inspect(STEPS).unwrap();
    assert!(split.classes < full.classes() && split.dex_bytes < full.dex_bytes());
    assert!(
        split
            .entries
            .iter()
            .any(|e| e.role == "Activity" && !e.present)
    );
    let proof = Package::inspect(STEPS.to_vec()).unwrap().signature();
    assert_eq!(Signature::V2(split.verified.certificate_sha256), proof);
}

#[test]
fn startup_never_publishes_mixed_pages_short_reads_or_a_revoked_cached_source() {
    let data = COUNTER;
    let mut calls = 0;
    let stable = SignedStartup::read_at(data.len(), |at, out| {
        calls += 1;
        out.copy_from_slice(&data[at..at + out.len()]);
        Some(out.len())
    })
    .unwrap();
    assert_eq!(
        calls,
        stable.reads.verification_calls + stable.reads.page_calls
    );
    for fault in 1..=calls {
        let mut count = 0;
        let result = SignedStartup::read_at(data.len(), |at, out| {
            count += 1;
            if count == fault {
                return None;
            }
            out.copy_from_slice(&data[at..at + out.len()]);
            Some(out.len())
        });
        assert!(matches!(result, Err(SignatureError::Input(Error::Storage))));
        assert_eq!(count, fault);
    }
    for fault in stable.reads.verification_calls + 1..=calls {
        for failure in [Error::Changed, Error::Storage] {
            let mut current = 0;
            let result = SignedStartup::read_at(data.len(), |at, out| {
                current += 1;
                out.copy_from_slice(&data[at..at + out.len()]);
                if current == fault {
                    if failure == Error::Storage {
                        return out.len().checked_sub(1);
                    }
                    out[0] ^= 1;
                }
                Some(out.len())
            });
            assert_eq!(result.unwrap_err(), SignatureError::Input(failure));
            assert_eq!(current, fault);
        }
    }
    assert!(matches!(
        SignedStartup::read_at(orbita_zip::MAX_MANIFEST_REPORT + 1, |_, _| unreachable!()),
        Err(SignatureError::Input(Error::Limit))
    ));
}

#[test]
fn changed_secondary_dex_prevents_selection_of_an_unchanged_signed_primary() {
    // A standalone copy of the local test input. No code is executed.
    let mut data = STEPS.to_vec();
    let arch = Archive::open(STEPS).unwrap();
    let secondary = arch.extract("classes2.dex", 65536).unwrap().unwrap();
    let payload = if let Some(at) = data
        .windows(secondary.len())
        .position(|part| part == secondary)
    {
        at
    } else {
        let local = data
            .windows(30 + "classes2.dex".len())
            .position(|p| p.starts_with(b"PK\x03\x04") && p[30..] == *b"classes2.dex")
            .unwrap();
        local
            + 30
            + "classes2.dex".len()
            + usize::from(u16::from_le_bytes([data[local + 28], data[local + 29]]))
    };
    data[payload] ^= 1;
    assert!(matches!(
        signed_primary(&data),
        Err(SignatureError::Rejected(Signature::Invalid))
    ));
}
