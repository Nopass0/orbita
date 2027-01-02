use super::*;
mod aliases;
#[cfg(any(unix, windows))]
mod android_api;
mod application;
mod archives;
mod basket;
mod callbacks;
mod camera;
mod catalog;
mod chooser;
mod content;
#[cfg(any(unix, windows))]
mod dex_index;
#[cfg(all(feature = "storage", any(unix, windows)))]
mod foss_disk;
mod headers;
mod keys;
#[cfg(any(unix, windows))]
mod light_meter;
mod locale;
#[cfg(any(unix, windows))]
mod manifest_report;
mod multidex;
mod split;
mod text_share;
mod web;

const COUNTER: &[u8] = include_bytes!("../tests/counter/Counter.apk");

// Unit tests repack portions of our signed fixtures to exercise DEX
// permutations. The public APK launcher must reject these unsigned ZIPs.
// Exercise the internal interpreter separately from the trust boundary.
fn fixture_activity(package: Package) -> Activity {
    if package.signature() == Signature::NoV2 {
        assert_eq!(package.installable(), Err(Error::SignerUnsupported));
        Activity::new(package.program.unwrap(), Preferences::default()).unwrap()
    } else {
        package.launch().unwrap()
    }
}

#[test]
fn run_aapt2_and_d8_counter_through_both_click_branches() {
    let package = Package::inspect(COUNTER.to_vec()).unwrap();
    let info = package.info();
    assert_eq!(info.id, "dev.orbita.counter");
    assert_eq!(info.label, "Counter");
    assert_eq!(
        info.launcher.as_deref(),
        Some("dev.orbita.counter.CounterActivity")
    );
    assert_eq!(info.version, "1.0");
    assert_eq!(info.min_sdk, Some(26));
    assert_eq!(info.target_sdk, Some(35));
    assert!(info.permissions.is_empty() && info.abis.is_empty());
    assert_eq!(info.dex_files, 1);
    assert_eq!(package.compatible(), Ok(()));
    let mut activity = package.launch().unwrap();
    assert_eq!(activity.views().len(), 4);
    assert_eq!(activity.views()[1].text, "20");
    assert_eq!(activity.click(0), Err(Error::State));
    activity.click(2).unwrap();
    assert_eq!(activity.views()[1].text, "27");
    activity.click(3).unwrap();
    assert_eq!(activity.views()[1].text, "24");
}

fn parts() -> (Vec<u8>, Vec<u8>) {
    let zip = Archive::open(COUNTER).unwrap();
    (
        zip.extract("AndroidManifest.xml", 65536).unwrap().unwrap(),
        zip.extract("classes.dex", 65536).unwrap().unwrap(),
    )
}

// Small independently assembled, uncompressed ZIPs exercise the same
// member checks as the deflated, SDK-signed fixture above.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut central = Vec::new();
    let put16 = |v: &mut Vec<u8>, n: usize| v.extend_from_slice(&(n as u16).to_le_bytes());
    let put32 = |v: &mut Vec<u8>, n: usize| v.extend_from_slice(&(n as u32).to_le_bytes());
    for &(name, data) in files {
        let start = body.len();
        body.extend_from_slice(b"PK\x03\x04");
        for n in [20, 0, 0, 0, 0] {
            put16(&mut body, n)
        }
        for n in [crc32fast::hash(data) as usize, data.len(), data.len()] {
            put32(&mut body, n)
        }
        put16(&mut body, name.len());
        put16(&mut body, 0);
        central.extend_from_slice(b"PK\x01\x02");
        put16(&mut central, 20);
        central.extend_from_slice(&body[start + 4..]);
        central.extend_from_slice(&[0; 10]);
        put32(&mut central, start);
        central.extend_from_slice(name.as_bytes());
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(data);
    }
    let at = body.len();
    body.extend_from_slice(&central);
    body.extend_from_slice(b"PK\x05\x06");
    for n in [0, 0, files.len(), files.len()] {
        put16(&mut body, n)
    }
    put32(&mut body, central.len());
    put32(&mut body, at);
    put16(&mut body, 0);
    body
}

#[test]
fn native_and_duplicate_dex_metadata_remain_readable_but_do_not_execute() {
    let (manifest, dex) = parts();
    let main = [
        ("AndroidManifest.xml", manifest.as_slice()),
        ("classes.dex", dex.as_slice()),
    ];
    let mut files = main.to_vec();
    let plain = Package::inspect(zip(&files)).unwrap();
    assert_eq!(plain.launch().err(), Some(Error::SignerUnsupported));
    let plain = Package::inspect(zip(&files)).unwrap();
    assert_eq!(fixture_activity(plain).views()[1].text, "20");
    files.push(("classes2.dex", &dex));
    let split = Package::inspect(zip(&files)).unwrap();
    assert_eq!(split.info().dex_files, 2);
    assert_eq!(split.compatible(), Err(Error::Multidex));
    files.push(("lib/arm64-v8a/libmodel.so", b"opaque"));
    let native = Package::inspect(zip(&files)).unwrap();
    assert_eq!(native.info().abis, ["arm64-v8a"]);
    assert_eq!(native.compatible(), Err(Error::Native));
    assert!(matches!(native.launch(), Err(Error::Native)));
}

#[test]
fn paths_aliases_duplicates_and_malformed_lengths_are_not_accepted() {
    for name in [
        "../classes.dex",
        "a/./b",
        "/absolute",
        r"a\b",
        "../",
        "a//b",
        "c:/x",
        "a\nb",
    ] {
        assert!(Archive::open(&zip(&[(name, b"one")])).is_err(), "{name}");
    }
    assert!(Archive::open(&zip(&[("name", b"one"), ("name", b"two")])).is_err());
    for path in [
        "/home/user/../a.apk",
        "/home/user/a.apk/b",
        "/home/other/a.apk",
        "/home/user/./trick.apk",
        "/home/user//empty.apk",
        "https://example/a.apk",
    ] {
        assert!(!user_apk(path));
    }
    for id in [
        "a.",
        ".b",
        "../c",
        "a/-b",
        "a.1",
        "x.y/z",
        "x.y\u{202e}",
        "single",
    ] {
        assert!(installed_path(id).is_none(), "{id}");
    }
    for len in [0, 1, 21, 22, 50, 100, COUNTER.len() / 2, COUNTER.len() - 1] {
        assert!(Package::inspect(COUNTER[..len].to_vec()).is_err());
    }
    let mut data = zip(&[("AndroidManifest.xml", b"some content")]);
    data[30 + 19] ^= 1;
    assert_eq!(Info::inspect(&data), Err(Error::Integrity));
    let data = zip(&[("first", b"hello")]);
    assert_eq!(
        Archive::open(&data).unwrap().extract("first", 4),
        Err(orbita_zip::Error::Limit)
    );
    let data = alloc::vec![0;MAX_APK+1];
    assert_eq!(Info::inspect(&data), Err(Error::Limit));
}

#[test]
fn invalid_dex_checksums_and_unsupported_versions_block_launch() {
    let (manifest, mut dex) = parts();
    let read = |dex: &[u8]| {
        Package::inspect(zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", dex),
        ]))
        .unwrap()
    };
    dex[120] ^= 1;
    assert_eq!(read(&dex).compatible(), Err(Error::Integrity));
    dex[4..7].copy_from_slice(b"041");
    assert_eq!(read(&dex).compatible(), Err(Error::Version));
    assert_eq!(read(&dex[..60]).compatible(), Err(Error::Dex));
    for n in [0, 1, 8, 13, 80, manifest.len() - 1] {
        assert!(manifest::read(&manifest[..n]).is_err())
    }
}

#[test]
fn dispatch_budgets_leave_the_previous_activity_state_intact() {
    use crate::dex::{Call, Op};
    for recursion in [false, true] {
        let mut package = Package::inspect(COUNTER.to_vec()).unwrap();
        let p = package.program.as_mut().unwrap();
        let click = p.screens[&p.entry].click.unwrap();
        let m = p.methods[click].as_mut().unwrap();
        let stop = m.ops.len() - 1;
        assert!(matches!(m.ops[stop], Op::Return(_)));
        // Validate both independent budgets using synthetic interpreter IR.
        m.ops[stop] = if recursion {
            Op::Invoke {
                target: Call::Local(click),
                argc: 2,
                args: [1, 2, 0, 0, 0],
            }
        } else {
            Op::Goto(stop as u16)
        };
        let mut app = package.launch().unwrap();
        assert_eq!(app.click(2), Err(Error::Budget));
        assert_eq!(app.views()[1].text, "20");
    }
}

#[cfg(feature = "storage")]
mod stored {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, FsError, MemoryVolume, VolumeId};
    fn volume() -> MemoryVolume {
        let block = BlockSize(4096);
        let mut volume = MemoryVolume::new(
            VolumeId(1),
            block,
            8192,
            FsCapabilities {
                block_size: block,
                features: &[],
            },
        );
        volume.create_dir_all("/home/user").unwrap();
        volume
    }

    struct DeferredApk {
        reads: core::sync::atomic::AtomicUsize,
        bytes: &'static [u8],
    }

    impl DeferredApk {
        fn new(bytes: &'static [u8]) -> Arc<Self> {
            Arc::new(Self {
                reads: Default::default(),
                bytes,
            })
        }

        fn reads(&self) -> usize {
            self.reads.load(core::sync::atomic::Ordering::Relaxed)
        }
    }

    impl orbita_fs::FileSource for DeferredApk {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, orbita_fs::FsError> {
            self.reads
                .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            Ok(Arc::new(self.bytes.to_vec()))
        }
    }

    #[test]
    fn manifest_uses_checked_parts_and_requires_an_unaliased_local_file() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        struct Parts(AtomicUsize);
        impl orbita_fs::FileSource for Parts {
            fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
                panic!("manifest must not materialize a deferred file");
            }
            fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
                self.0.fetch_add(out.len(), Ordering::Relaxed);
                out.copy_from_slice(&COUNTER[at..at + out.len()]);
                Ok(out.len())
            }
        }
        let mut fs = volume();
        let path = "/home/user/Counter.apk";
        let shared = Arc::new(Parts(AtomicUsize::new(0)));
        fs.install_source(path, COUNTER.len(), shared.clone())
            .unwrap();
        fs.create_hard_link_path(path, "/home/user/Other.apk")
            .unwrap();
        assert_eq!(storage::manifest(&fs, path), Err(Error::Storage));
        assert_eq!(storage::activity_links(&fs, path), Err(Error::Storage));
        fs.remove_path("/home/user/Other.apk").unwrap();
        fs.create_symlink_path("/home/user/Alias.apk", path)
            .unwrap();
        assert_eq!(
            storage::manifest(&fs, "/home/user/Alias.apk"),
            Err(Error::Storage)
        );
        assert_eq!(
            storage::activity_links(&fs, "/home/user/Alias.apk"),
            Err(Error::Storage)
        );
        assert_eq!(shared.0.load(Ordering::Relaxed), 0);
        let revision = fs.revision();
        let result = storage::manifest(&fs, path).unwrap();
        assert_eq!(fs.revision(), revision);
        assert!(shared.0.load(Ordering::Relaxed) < COUNTER.len());
        assert_eq!(result.id, Info::inspect(COUNTER).unwrap().id);
        assert!(result.preview_png.is_none());
        assert_eq!(result.dex_files, 0);
        assert!(result.diagnostics.is_empty());
        let links = storage::activity_links(&fs, path).unwrap();
        assert_eq!(links.package, result.id);
        assert_eq!(links.constructors.len(), 1);
        assert_eq!(fs.revision(), revision);
        fs.replace_file_path(path, COUNTER).unwrap();
        assert_eq!(storage::manifest(&fs, path).unwrap(), result);
        assert_eq!(storage::activity_links(&fs, path).unwrap(), links);
    }

    #[test]
    fn cold_load_only_source_and_short_manifest_reads_fail_without_fallback() {
        let mut fs = volume();
        let source = DeferredApk::new(COUNTER);
        let path = "/home/user/Counter.apk";
        fs.install_source(path, COUNTER.len(), source.clone())
            .unwrap();
        assert_eq!(storage::manifest(&fs, path), Err(Error::Storage));
        assert_eq!(storage::activity_links(&fs, path), Err(Error::Storage));
        assert_eq!(source.reads(), 0);
        assert_eq!(
            Info::manifest_at(COUNTER.len(), |_, _| None),
            Err(Error::Storage)
        );
        assert_eq!(
            Info::manifest_at(COUNTER.len(), |_, _| Some(1)),
            Err(Error::Storage)
        );
        assert_eq!(
            Info::manifest_at(orbita_zip::MAX_INDEX + 1, |_, _| unreachable!()),
            Err(Error::Limit)
        );
        // The separate inspection path still owns a full checked version.
        let pin = storage::snapshot(&fs, path).unwrap();
        assert_eq!(
            storage::manifest(&fs, path).unwrap().id,
            Info::inspect(&pin).unwrap().id
        );
        assert_eq!(source.reads(), 1);
        drop(pin);
        assert_eq!(storage::manifest(&fs, path), Err(Error::Storage));
        assert_eq!(source.reads(), 1);
    }

    #[test]
    fn deferred_apk_is_released_on_close_and_on_checksum_completion() {
        let mut fs = volume();
        let path = "/home/user/Counter.apk";
        let source = DeferredApk::new(COUNTER);
        fs.install_source(path, COUNTER.len(), source.clone())
            .unwrap();
        let revision = fs.revision();
        for complete in [false, true] {
            let mut preview = storage::preview(&fs, path).unwrap();
            let reader = storage::snapshot(&fs, path).unwrap();
            let weak = Arc::downgrade(&reader);
            assert_eq!(Arc::strong_count(&reader), 2);
            drop(reader);
            assert!(weak.upgrade().is_some());
            if complete {
                for _ in 0..16 {
                    if preview.advance() {
                        break;
                    }
                }
                assert!(preview.file_sha256().is_some());
                assert!(weak.upgrade().is_none());
                assert_eq!(preview.info.id, "dev.orbita.counter");
            }
            drop(preview);
            assert!(weak.upgrade().is_none());
        }
        assert_eq!(source.reads(), 2);
        assert_eq!(fs.revision(), revision);
    }

    #[test]
    fn deferred_apk_bad_archive_does_not_keep_the_rejected_buffer() {
        let mut fs = volume();
        let path = "/home/user/bad.apk";
        let source = DeferredApk::new(b"bad");
        fs.install_source(path, 3, source.clone()).unwrap();
        assert_eq!(storage::preview(&fs, path).err(), Some(Error::Archive));
        assert_eq!(storage::metadata(&fs, path).err(), Some(Error::Archive));
        assert_eq!(source.reads(), 2);
    }

    #[test]
    fn deferred_apk_checks_aliases_and_size_before_reading_and_drops_inspection_pins() {
        let mut fs = volume();
        let id = "dev.orbita.counter";
        let path = installed_path(id).unwrap();
        fs.create_dir_all(DIRECTORY).unwrap();
        let source = DeferredApk::new(COUNTER);
        fs.install_source(&path, MAX_APK + 1, source.clone())
            .unwrap();
        assert_eq!(storage::snapshot(&fs, &path).err(), Some(Error::Limit));
        assert_eq!(storage::inspect(&fs, &path), Err(Error::Limit));
        fs.install_source(&path, COUNTER.len(), source.clone())
            .unwrap();
        let alias = "/home/user/alias.apk";
        fs.create_hard_link_path(&path, alias).unwrap();
        assert_eq!(storage::snapshot(&fs, &path).err(), Some(Error::Storage));
        assert_eq!(storage::preview(&fs, alias).err(), Some(Error::Storage));
        fs.remove_path(alias).unwrap();
        fs.create_symlink_path(alias, &path).unwrap();
        assert_eq!(storage::preview(&fs, alias).err(), Some(Error::Storage));
        assert_eq!(source.reads(), 0);
        let reader = fs.file_version(&path).unwrap();
        let weak = Arc::downgrade(&reader);
        assert_eq!(storage::inspect(&fs, &path).unwrap().id, id);
        assert_eq!(storage::inspect_language(&fs, &path, "de").unwrap().id, id);
        assert_eq!(storage::metadata(&fs, &path).unwrap().0.id, id);
        assert_eq!(storage::shortcut(&fs, id, "de").unwrap().id, id);
        drop(reader);
        assert!(weak.upgrade().is_none());
        assert_eq!(source.reads(), 1);
    }

    #[test]
    fn metadata_is_readable_above_install_limits_without_creating_a_snapshot() {
        let (xml, _) = parts();
        let payload = alloc::vec![0u8; MAX_APK];
        let bytes = zip(&[
            ("AndroidManifest.xml", &xml),
            ("classes.dex", &payload),
            ("classes2.dex", b"ignored"),
            ("lib/arm64-v8a/opaque.so", b"ignored"),
            ("lib/unknown-abi/libexample.so", b"ignored"),
        ]);
        let mut fs = volume();
        let path = "/home/user/Large.apk";
        fs.replace_file_path(path, &bytes).unwrap();
        assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
        assert_eq!(storage::inspect(&fs, path).err(), Some(Error::Limit));
        let (info, n) = storage::metadata(&fs, path).unwrap();
        assert_eq!(n, bytes.len());
        assert_eq!(info.id, "dev.orbita.counter");
        assert_eq!(info.abis, ["arm64-v8a", "unknown-abi"]);
        assert_eq!(info.dex_files, 2);
        assert_eq!(
            orbita_zip::Index::open(&bytes)
                .unwrap()
                .metadata("classes.dex"),
            Err(orbita_zip::Error::Limit)
        );
        assert_eq!(Package::inspect(bytes).err(), Some(Error::Limit));
        assert!(storage::catalog(&fs).unwrap().is_empty());
    }

    #[test]
    fn metadata_rejects_corruption_oversized_inputs_and_invalid_paths() {
        let (mut xml, _) = parts();
        let mut bytes = zip(&[("AndroidManifest.xml", &xml)]);
        bytes[30 + "AndroidManifest.xml".len()] ^= 1;
        assert_eq!(Info::metadata(&bytes).err(), Some(Error::Integrity));
        xml.resize(256 * 1024 + 1, 0);
        assert_eq!(
            Info::metadata(&zip(&[("AndroidManifest.xml", &xml)])).err(),
            Some(Error::Limit)
        );
        assert!(!user_apk("/home/user/\u{202e}source.apk"));
        let fs = volume();
        assert_eq!(
            storage::metadata(&fs, "/etc/file.apk").err(),
            Some(Error::Storage)
        );
    }

    #[test]
    fn signed_intervals_keeps_two_cross_dex_receivers_through_install_and_restart() {
        let bytes = include_bytes!("../tests/intervals/Intervals.apk");
        let mut fs = volume();
        let source = "/home/user/Intervals.apk";
        fs.replace_file_path(source, bytes).unwrap();
        let pkg = Package::inspect_snapshot(storage::snapshot(&fs, source).unwrap()).unwrap();
        assert_eq!(pkg.info().id, "dev.orbita.intervals");
        assert!(pkg.info().permissions.is_empty());
        assert_eq!(pkg.info().dex_files, 2);
        assert!(matches!(pkg.signature(), Signature::V2(_)));
        assert_eq!(pkg.compatible(), Ok(()));
        assert_eq!(pkg.installable(), Ok(()));
        storage::install(&mut fs, &pkg).unwrap();
        let path = installed_path(&pkg.info().id).unwrap();
        for _ in 0..2 {
            let installed =
                Package::inspect_snapshot(storage::snapshot(&fs, &path).unwrap()).unwrap();
            let prefs = storage::preferences(&fs, &installed).unwrap();
            let mut app = installed.launch_with(prefs).unwrap();
            assert_eq!(app.views()[0].text, "Minutes");
            assert_eq!(app.views()[1].text, "50");
            assert_eq!(app.views()[2].text, "Show break");
            for (value, caption) in [
                ("15", "Show total"),
                ("65", "Show lesson"),
                ("50", "Show break"),
            ] {
                app.click(2).unwrap();
                assert_eq!(app.views()[1].text, value);
                assert_eq!(app.views()[2].text, caption);
            }
            assert!(!app.needs_save());
        }
        storage::apply(&mut fs, Operation::Remove, &pkg).unwrap();
        assert!(storage::catalog(&fs).unwrap().is_empty());
        assert_eq!(fs.read_file_path(source).unwrap(), bytes);
    }

    const JOT1: &[u8] = include_bytes!("../tests/jot/Jot-v1.apk");
    const JOT2: &[u8] = include_bytes!("../tests/jot/Jot-v2.apk");
    const OTHER_JOT: &[u8] = include_bytes!("../tests/jot/Jot.apk");

    fn jot(bytes: &[u8]) -> Package {
        Package::inspect(bytes.to_vec()).unwrap()
    }

    #[test]
    fn authenticated_update_preserves_only_the_matching_profile_preferences() {
        let mut fs = volume();
        let path = installed_path("dev.orbita.jot").unwrap();
        let old = jot(JOT1);
        storage::install(&mut fs, &old).unwrap();
        let prefs = storage::preferences(&fs, &old).unwrap();
        let mut running = old.launch_with(prefs).unwrap();
        running.replace_text(1, "Река 🌿").unwrap();
        running.click(2).unwrap();
        running.click(2).unwrap();
        storage::save_preferences(&mut fs, &mut running).unwrap();

        let mut next = jot(JOT2);
        let installed = Package::inspect_snapshot(storage::snapshot(&fs, &path).unwrap()).unwrap();
        next.prepare_update(installed).unwrap();
        assert_eq!(next.update_from(), Some(1));
        assert_eq!(next.info().long_version_code(), 2);
        assert_eq!(storage::install(&mut fs, &next), Err(Error::Changed));
        assert_eq!(fs.read_file_path(&path).unwrap(), JOT1);
        // Leave one uncommitted edit in the old Activity. The upgrade
        // must reject both a subsequent apply() and this earlier draft.
        running.replace_text(1, "pending").unwrap();
        running.click(2).unwrap();
        running.click(2).unwrap();
        assert!(running.needs_save());
        storage::apply(&mut fs, Operation::Update, &next).unwrap();
        assert_eq!(fs.read_file_path(&path).unwrap(), JOT2);
        assert_eq!(storage::update(&mut fs, &next), Err(Error::Changed));
        running.replace_text(1, "late").unwrap();
        running.click(2).unwrap();
        assert_eq!(running.click(2), Err(Error::Changed));
        assert_eq!(
            storage::save_preferences(&mut fs, &mut running),
            Err(Error::Changed)
        );
        next.finish_update();
        assert_eq!(next.update_from(), None);
        let prefs = storage::preferences(&fs, &next).unwrap();
        let app = next.launch_with(prefs).unwrap();
        assert_eq!(app.views()[1].text, "Река 🌿");
    }

    #[test]
    fn updates_reject_signer_change_wrong_id_replay_downgrade_and_stale_file() {
        let mut fs = volume();
        let path = installed_path("dev.orbita.jot").unwrap();
        let old = jot(JOT1);
        storage::install(&mut fs, &old).unwrap();
        let mut next = jot(JOT2);
        assert_eq!(storage::update(&mut fs, &next), Err(Error::Changed));
        assert_eq!(
            next.prepare_update(jot(OTHER_JOT)),
            Err(Error::SignerChanged)
        );
        assert_eq!(next.prepare_update(jot(COUNTER)), Err(Error::Changed));
        assert_eq!(next.prepare_update(jot(JOT2)), Err(Error::VersionNotNewer));
        assert_eq!(
            jot(JOT1).prepare_update(jot(JOT2)),
            Err(Error::VersionNotNewer)
        );
        let mut changed = JOT1.to_vec();
        changed[10] ^= 1;
        assert_eq!(
            next.prepare_update(jot(&changed)),
            Err(Error::SignerInvalid)
        );
        assert_eq!(next.update_from(), None);
        assert_eq!(
            storage::install(&mut fs, &jot(&changed)),
            Err(Error::SignerInvalid)
        );

        next.prepare_update(old).unwrap();
        fs.replace_file_path(&path, JOT1).unwrap();
        assert_eq!(storage::update(&mut fs, &next), Err(Error::Changed));
        assert_eq!(fs.read_file_path(&path).unwrap(), JOT1);
        fs.replace_file_path(&path, OTHER_JOT).unwrap();
        assert_eq!(storage::update(&mut fs, &next), Err(Error::Changed));
        assert_eq!(fs.read_file_path(&path).unwrap(), OTHER_JOT);
    }

    #[test]
    fn local_snapshots_install_once_check_staleness_and_follow_profile_changes() {
        let mut fs = volume();
        let path = "/home/user/Source.apk";
        let dest = installed_path("dev.orbita.counter").unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        fs.replace_file_path(path, COUNTER).unwrap();
        let package = Package::inspect_snapshot(storage::snapshot(&fs, path).unwrap()).unwrap();
        fs.replace_file_path(path, b"later").unwrap();
        storage::install(&mut fs, &package).unwrap();
        assert_eq!(fs.read_file_path(&dest).unwrap(), COUNTER);
        assert_eq!(storage::install(&mut fs, &package), Err(Error::Changed));
        fs.select_desktop_home(1001, [1; 16], false).unwrap();
        assert!(storage::catalog(&fs).unwrap().is_empty());
        assert!(storage::remove(&mut fs, &package).is_err());
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert_eq!(storage::catalog(&fs).unwrap(), ["dev.orbita.counter"]);
        fs.replace_file_path(&dest, b"newer").unwrap();
        assert_eq!(storage::remove(&mut fs, &package), Err(Error::Changed));
        fs.replace_file_path(&dest, COUNTER).unwrap();
        storage::remove(&mut fs, &package).unwrap();
        assert_eq!(fs.read_file_path(path).unwrap(), b"later");
    }

    #[test]
    fn shortcuts_follow_the_active_profile_manifest_identity_and_language() {
        let mut fs = volume();
        let id = "dev.orbita.words";
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let pkg = Package::inspect(WORDS.to_vec()).unwrap();
        assert!(storage::shortcut(&fs, id, "fr").is_err());
        storage::install(&mut fs, &pkg).unwrap();
        for (tag, title) in [("en-US", "Word count"), ("de", "Wortzahl"), ("ru", "Words")] {
            let shortcut = storage::shortcut(&fs, id, tag).unwrap();
            assert_eq!(shortcut.label, title);
            assert!(shortcut.png.is_none());
        }
        assert!(storage::shortcut(&fs, "../words", "en").is_err());
        fs.select_desktop_home(1001, [1; 16], false).unwrap();
        assert!(storage::shortcut(&fs, id, "en").is_err());
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let path = installed_path(id).unwrap();
        fs.replace_file_path(&path, COUNTER).unwrap();
        assert_eq!(storage::shortcut(&fs, id, "en").err(), Some(Error::Changed));
        fs.remove_path(&path).unwrap();
        fs.replace_file_path("/home/user/source.apk", WORDS)
            .unwrap();
        fs.create_symlink_path(&path, "/home/user/source.apk")
            .unwrap();
        assert!(storage::shortcut(&fs, id, "de").is_err());
    }

    #[test]
    fn profile_store_rejects_directory_and_file_links_even_under_legacy_login() {
        let mut fs = volume();
        let pkg = Package::inspect(COUNTER.to_vec()).unwrap();
        let path = installed_path("dev.orbita.counter").unwrap();
        fs.create_dir_all("/elsewhere").unwrap();
        fs.create_symlink_path(DIRECTORY, "/elsewhere").unwrap();
        assert_eq!(storage::install(&mut fs, &pkg), Err(Error::Storage));
        fs.remove_path(DIRECTORY).unwrap();
        fs.create_dir_all(DIRECTORY).unwrap();
        fs.replace_file_path("/elsewhere/item", b"other").unwrap();
        fs.create_symlink_path(&path, "/elsewhere/item").unwrap();
        assert!(storage::snapshot(&fs, &path).is_err());
        assert!(storage::install(&mut fs, &pkg).is_err());
        assert_eq!(fs.read_file_path("/elsewhere/item").unwrap(), b"other");
    }
}

const INTEGER: &[u8] = include_bytes!("../tests/calculator/Integer.apk");

#[test]
fn binary_resources_inflate_and_dispatch_real_android_clicks() {
    let info = Info::inspect(INTEGER).unwrap();
    assert_eq!(info.label, "Integer");
    let package = Package::inspect(INTEGER.to_vec()).unwrap();
    assert_eq!(&info, package.info());
    let mut activity = package.launch().unwrap();
    assert_eq!(activity.title(), "Integer");
    assert_eq!(activity.insets(), [8; 4]);
    assert_eq!(activity.views().len(), 21);
    assert_eq!(
        activity.rows().map(<[View]>::len).collect::<Vec<_>>(),
        [1, 1, 4, 4, 4, 4, 3]
    );
    assert_eq!(activity.views()[1].text_sp, Some(38.));
    assert_eq!(activity.views()[0].text, "−30 000 … 30 000");
    assert!(
        activity.views()[2..]
            .iter()
            .all(|view| view.interactive && view.kind == Widget::Button)
    );
    let mut other = Package::inspect(INTEGER.to_vec())
        .unwrap()
        .launch()
        .unwrap();
    for (keys, value, hint) in [
        ("1 2 + 3 0 =", "42", "="),
        ("× 2 =", "84", "="),
        ("− 9 =", "75", "="),
        ("÷ 4 =", "18", "="),
        ("÷ 0 =", "0", "÷ 0"),
        ("2 3 ± + 1 0 =", "-13", "="),
        ("AC 9 ← 8 7 ← + 2 C 4 =", "12", "="),
        ("AC 3 0 0 0 0 × 3 0 0 0 0 =", "900000000", "="),
        ("7 8 − 1 5 × 2 =", "126", "="),
        ("AC 3 0 0 0 1", "3000", "±30 000 max"),
    ] {
        for key in keys.split(' ') {
            let index = activity
                .views()
                .iter()
                .position(|v| v.interactive && v.text == key)
                .unwrap();
            activity.click(index).unwrap();
        }
        assert_eq!(activity.views()[1].text, value, "{keys}");
        assert_eq!(activity.views()[0].text, hint, "{keys}");
    }
    assert_eq!(other.views()[1].text, "0");
    other.click(6).unwrap();
    assert_eq!(other.views()[1].text, "7");
}

fn resource_part(path: &str) -> Vec<u8> {
    Archive::open(INTEGER)
        .unwrap()
        .extract(path, 65_536)
        .unwrap()
        .unwrap()
}

fn replace_bytes(bytes: &mut [u8], from: &[u8], to: &[u8]) {
    assert_eq!(from.len(), to.len());
    let at = bytes.windows(from.len()).position(|s| s == from).unwrap();
    bytes[at..at + to.len()].copy_from_slice(to);
}

#[test]
fn unsupported_resources_keep_metadata_and_cannot_inflate() {
    let manifest = resource_part("AndroidManifest.xml");
    let layout = resource_part("res/layout/main.xml");
    let table = resource_part("resources.arsc");
    let dex = resource_part("classes.dex");
    let inspect = |table: &[u8], layout: &[u8]| {
        let bytes = zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", &dex),
            ("resources.arsc", table),
            ("res/layout/main.xml", layout),
        ]);
        Package::inspect(bytes).unwrap()
    };
    let reject = |table: &[u8], layout: &[u8]| {
        let pkg = inspect(table, layout);
        assert_eq!(pkg.info().id, "dev.orbita.calculator");
        assert_eq!(pkg.compatible(), Err(Error::Resources));
        assert!(matches!(pkg.launch(), Err(Error::Resources)));
    };
    assert_eq!(fixture_activity(inspect(&table, &layout)).views().len(), 21);
    let mut other = table.clone();
    replace_bytes(&mut other, b"res/layout/main.xml", b"res/layout/../x.xml");
    reject(&other, &layout);
    let mut other = table.clone();
    replace_bytes(
        &mut other,
        &[0x7f, 0, 0, 0, b'd', 0, b'e', 0],
        &[0x7e, 0, 0, 0, b'd', 0, b'e', 0],
    );
    reject(&other, &layout);
    let mut foreign = layout.clone();
    replace_bytes(
        &mut foreign,
        &0x7f03_0006u32.to_le_bytes(),
        &0x0103_0006u32.to_le_bytes(),
    );
    reject(&table, &foreign);
    let mut duplicate = layout.clone();
    replace_bytes(
        &mut duplicate,
        &0x7f01_0009u32.to_le_bytes(),
        &0x7f01_0002u32.to_le_bytes(),
    );
    reject(&table, &duplicate);
    let mut unsupported = layout.clone();
    replace_bytes(&mut unsupported, b"Button", b"Editor");
    reject(&table, &unsupported);
    let mut attribute = layout.clone();
    replace_bytes(&mut attribute, b"gravity", b"onClick");
    reject(&table, &attribute);
    for n in [0, 8, 16, 40, 192, table.len() - 8, table.len() - 1] {
        reject(&table[..n], &layout);
    }
    for n in [0, 8, 16, 40, 192, layout.len() - 8, layout.len() - 1] {
        reject(&table, &layout[..n]);
    }
}

#[test]
fn checked_cast_and_unknown_resource_do_not_publish_partial_changes() {
    use crate::dex::{Call, Node, Op};
    let mut pkg = Package::inspect(INTEGER.to_vec()).unwrap();
    let p = pkg.program.as_mut().unwrap();
    let method = p.methods[p.screens[&p.entry].click.unwrap()]
        .as_mut()
        .unwrap();
    let actor = method.registers - 2;
    let button = method.registers - 1;
    method.ops = alloc::vec![Op::Cast(button, Some(Node::Column)), Op::Return(None)];
    let mut activity = pkg.launch().unwrap();
    let before = activity.views().to_vec();
    assert_eq!(activity.click(2), Err(Error::State));
    assert_eq!(activity.views(), before);
    let mut pkg = Package::inspect(INTEGER.to_vec()).unwrap();
    let p = pkg.program.as_mut().unwrap();
    let method = p.methods[p.screens[&p.entry].click.unwrap()]
        .as_mut()
        .unwrap();
    method.ops = alloc::vec![
        Op::Const(0, 0x7f03_0006),
        Op::Invoke {
            target: Call::TextResource,
            argc: 2,
            args: [button, 0, 0, 0, 0]
        },
        Op::Const(0, 0x0103_0006),
        Op::Invoke {
            target: Call::TitleResource,
            argc: 2,
            args: [actor, 0, 0, 0, 0]
        },
        Op::Return(None)
    ];
    let mut activity = pkg.launch().unwrap();
    assert_eq!(activity.click(2), Err(Error::Resources));
    assert_eq!(activity.views(), before);
    assert_eq!(activity.title(), "Integer");
}

const WORDS: &[u8] = include_bytes!("../tests/words/Words.apk");

#[test]
fn android_edit_text_counts_words_and_unicode_from_the_real_dex() {
    let package = Package::inspect(WORDS.to_vec()).unwrap();
    assert_eq!(package.info().id, "dev.orbita.words");
    assert_eq!(package.info().label, "Words");
    assert_eq!(package.compatible(), Ok(()));
    let mut app = package.launch().unwrap();
    assert_eq!(app.views().len(), 11);
    let input = &app.views()[1];
    assert_eq!(input.kind, Widget::Edit);
    let spec = input.input.as_ref().unwrap();
    assert_eq!(spec.hint, "Введите текст");
    assert_eq!(spec.max_units, 80);
    assert!(spec.enabled);
    let id = input.identity();
    assert_eq!(app.click(1), Err(Error::State));
    for (entry, words, letters) in [
        ("Orbita OS", "2", "9"),
        ("  Привет  🌏", "2", "11"),
        ("A\u{2003}B\u{00a0}C", "2", "5"),
        ("", "0", "0"),
    ] {
        let old_preview = app.views()[9].text.clone();
        app.replace_text(1, entry).unwrap();
        assert_eq!(app.views()[9].text, old_preview);
        app.click(4).unwrap();
        assert_eq!(app.views()[1].identity(), id);
        assert_eq!(app.views()[1].text, entry);
        assert_eq!(app.views()[7].text, words);
        assert_eq!(app.views()[8].text, letters);
        assert_eq!(
            app.views()[9].text,
            if entry.is_empty() {
                "До 80 символов"
            } else {
                entry
            }
        );
    }
    app.replace_text(1, "  Hello  world ").unwrap();
    app.click(4).unwrap();
    for i in 0..600 {
        app.replace_text(1, &alloc::format!("Edit {i}")).unwrap();
    }
    assert_eq!(app.views()[9].text, "  Hello  world ");
    app.click(10).unwrap();
    assert_eq!(app.views()[1].text, "");
    assert_eq!(app.views()[7].text, "0");
    assert_eq!(app.views()[8].text, "0");
    assert_eq!(app.views()[9].text, "До 80 символов");
}

#[test]
fn android_edit_text_rejects_hidden_controls_and_counts_surrogate_pairs() {
    let mut app = Package::inspect(WORDS.to_vec()).unwrap().launch().unwrap();
    let full = "🌏".repeat(40);
    app.replace_text(1, &full).unwrap();
    app.click(4).unwrap();
    assert_eq!(app.views()[7].text, "1");
    assert_eq!(app.views()[8].text, "40");
    let before = app.views().to_vec();
    for (i, value) in [
        (0, "x"),
        (2, "x"),
        (usize::MAX, "x"),
        (1, &alloc::format!("{full}z")[..]),
        (1, "\u{202e}hidden"),
        (1, "\u{0000}"),
        (1, "\u{2067}x"),
        (1, "first\nsecond"),
        (1, "\u{2028}"),
    ] {
        assert_eq!(app.replace_text(i, value), Err(Error::State));
        assert_eq!(app.views(), before);
    }
}

#[test]
fn android_edit_text_password_and_multiline_modes_never_become_visible_plain_text() {
    let archive = Archive::open(WORDS).unwrap();
    let part = |name| archive.extract(name, 65536).unwrap().unwrap();
    let layout = part("res/layout/main.xml");
    let manifest = part("AndroidManifest.xml");
    let table = part("resources.arsc");
    let dex = part("classes.dex");
    for (index, kind, before, after) in [
        (13u32, 0x11u8, 1u32, 0x81u32), // TYPE_TEXT_VARIATION_PASSWORD
        (13, 0x11, 1, 0x12),            // TYPE_NUMBER_VARIATION_PASSWORD
        (13, 0x11, 1, 0x20001),         // TYPE_TEXT_FLAG_MULTI_LINE
        (10, 0x12, u32::MAX, 0),        // singleLine=false
        (11, 0x10, 80, 129),            // maxLength outside our profile
    ] {
        // AAPT2 attribute tuple in the signed reference layout. Build a new
        // in-memory, unsigned archive for the negative compatibility check.
        let mut altered = layout.clone();
        let mut tuple = index.to_le_bytes().to_vec();
        tuple.extend_from_slice(&u32::MAX.to_le_bytes());
        tuple.extend_from_slice(&[8, 0, 0, kind]);
        tuple.extend_from_slice(&before.to_le_bytes());
        let mut update = tuple.clone();
        update[12..16].copy_from_slice(&after.to_le_bytes());
        replace_bytes(&mut altered, &tuple, &update);
        let bytes = zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", &dex),
            ("resources.arsc", &table),
            ("res/layout/main.xml", &altered),
        ]);
        let apk = Package::inspect(bytes).unwrap();
        assert_eq!(apk.compatible(), Err(Error::Resources));
        assert!(matches!(apk.launch(), Err(Error::Resources)));
    }
}

#[test]
fn android_compound_listeners_observe_the_new_state_before_returning() {
    let mut app = Package::inspect(WORDS.to_vec()).unwrap().launch().unwrap();
    assert_eq!(app.views()[2].kind, Widget::CheckBox);
    assert_eq!(app.views()[3].kind, Widget::Switch);
    assert!(app.views()[2].checked && app.views()[3].checked);
    app.replace_text(1, "12 345").unwrap();
    app.click(4).unwrap();
    assert_eq!(app.views()[7].text, "2");
    assert_eq!(app.views()[8].text, "6");
    app.replace_text(1, "uncommitted").unwrap();
    app.click(2).unwrap();
    assert!(!app.views()[2].checked);
    assert_eq!(app.views()[8].text, "5");
    assert_eq!(app.views()[9].text, "12 345");
    app.click(3).unwrap();
    assert!(!app.views()[3].checked);
    assert_eq!(app.views()[9].text, "Текст скрыт");
    app.click(10).unwrap();
    assert!(app.views()[2].checked && app.views()[3].checked);
    assert_eq!(app.views()[1].text, "");
    assert_eq!(app.views()[8].text, "0");
    assert_eq!(app.views()[9].text, "До 80 символов");
}

#[test]
fn android_checked_listener_reentry_is_suppressed_and_failed_changes_roll_back() {
    use crate::dex::{Call, Op};
    let mut pkg = Package::inspect(WORDS.to_vec()).unwrap();
    let p = pkg.program.as_mut().unwrap();
    let method = p.methods[p.screens[&p.entry].change.unwrap()]
        .as_mut()
        .unwrap();
    let receiver = method.registers - 2;
    method.ops = alloc::vec![
        Op::Invoke {
            target: Call::Toggle,
            argc: 1,
            args: [receiver, 0, 0, 0, 0]
        },
        Op::Return(None),
    ];
    let mut app = pkg.launch().unwrap();
    app.click(2).unwrap();
    assert!(app.views()[2].checked);
    app.click(2).unwrap();
    assert!(app.views()[2].checked);
    let mut pkg = Package::inspect(WORDS.to_vec()).unwrap();
    let p = pkg.program.as_mut().unwrap();
    let method = p.methods[p.screens[&p.entry].change.unwrap()]
        .as_mut()
        .unwrap();
    method.ops = alloc::vec![Op::Goto(0)];
    let mut app = pkg.launch().unwrap();
    app.replace_text(1, "Orbita").unwrap();
    let before = app.views().to_vec();
    assert_eq!(app.click(3), Err(Error::Budget));
    assert_eq!(app.views(), before);
}

#[test]
fn app_context_reads_its_signed_package_identity_and_localized_resources() {
    let data = include_bytes!("../tests/context/Context.apk");
    for (language, title, text) in [
        ("ru", "Профиль приложения", "Пакет dev.orbita.context"),
        ("en", "App profile", "Package dev.orbita.context"),
    ] {
        let apk = Package::inspect(data.to_vec())
            .unwrap()
            .with_language(language);
        assert_eq!(apk.installable(), Ok(()));
        let activity = apk.launch().unwrap();
        assert_eq!(activity.title(), title);
        assert_eq!(activity.views()[0].text, text);
    }
}

#[test]
fn inherited_activity_runs_parent_before_child_and_keeps_the_same_receiver() {
    const APK: &[u8] = include_bytes!("../tests/inherited/Steps.apk");
    let package = Package::inspect(APK.to_vec()).unwrap();
    assert!(matches!(package.signature(), Signature::V2(_)));
    assert_eq!(package.installable(), Ok(()));
    let mut app = package.launch().unwrap();
    assert_eq!(app.depth(), 1);
    assert_eq!(app.title(), "Reading log");
    assert_eq!(app.views()[0].text, "Pages read today");
    assert_eq!(app.views()[1].text, "0");
    assert_eq!(app.views()[2].text, "Finished a page");
    app.click(2).unwrap();
    app.click(2).unwrap();
    assert_eq!(app.views()[1].text, "2");
    assert_eq!(app.title(), "Reading log");
}

mod uri_recovery;
