//! Exercise signed DEX and the exact installed version, including a real
//! same-signer upgrade. The original review stays alive across every revoke.
use super::*;
use crate::dex::{CatalogOp, Member};
use crate::{Package, storage};
use FileOp::*;
use Value::{Application, Int, Platform as S, This};
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const ONE: &[u8] = include_bytes!("../../../tests/selfapk/SelfApk.apk");
const TWO: &[u8] = include_bytes!("../../../tests/selfapk/SelfApk-v2.apk");
const ID: &str = "dev.orbita.selfapk";
const PATH: &str = "/data/app/dev.orbita.selfapk/base.apk";
const INSTALLED: &str = "/home/user/Android/dev.orbita.selfapk.apk";

fn package(bytes: &[u8]) -> Package {
    let p = Package::inspect(bytes.to_vec()).unwrap();
    p.installable().unwrap();
    assert!(p.uses_preferences());
    assert!(!p.requests_installed_packages());
    assert!(p.program.as_ref().unwrap().reads_source);
    p
}

fn installed() -> (MemoryVolume, Package) {
    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        1024,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let p = package(ONE);
    storage::install(&mut fs, &p).unwrap();
    (fs, p)
}

fn launch(fs: &MemoryVolume) -> Activity {
    let bytes = storage::snapshot(fs, INSTALLED).unwrap();
    let p = Package::inspect_snapshot(bytes.clone()).unwrap();
    let refs = Arc::strong_count(&bytes);
    let prefs = storage::preferences(fs, &p).unwrap();
    assert_eq!(Arc::strong_count(&bytes), refs);
    let a = p.launch_with(prefs).unwrap();
    assert_eq!(
        a.program
            .source_bytes(|s| core::ptr::eq(s, bytes.as_slice())),
        Some(true)
    );
    assert_eq!(a.views()[0].text, format!("Read 0 APK {}", bytes.len()));
    assert!(!a.needs_save());
    a
}

#[test]
fn signed_reader_requires_one_current_installation_and_reopens_original_bytes() {
    assert_eq!(package(ONE).launch().err(), Some(Error::Storage));
    let (mut fs, original) = installed();
    assert_eq!(
        storage::preferences(&fs, &package(ONE)).err(),
        Some(Error::Changed)
    );
    let profile = storage::preferences(&fs, &original).unwrap();
    assert_eq!(
        package(TWO).launch_with(profile.clone()).err(),
        Some(Error::Changed)
    );
    let mut a = launch(&fs);
    fs.create_file_path("/home/user/Android/other.txt", b"other")
        .unwrap();
    a.click(1).unwrap();
    assert_eq!(a.views()[0].text, format!("Read 1 APK {}", ONE.len()));
    assert!(a.needs_save());
    storage::save_preferences(&mut fs, &mut a).unwrap();
    let reopened_p = Package::inspect_snapshot(fs.file_version(INSTALLED).unwrap()).unwrap();
    let saved = storage::preferences(&fs, &reopened_p).unwrap();
    use crate::activity::preferences::Scalar;
    for (key, expected) in [
        ("reads", 1),
        ("bytes", ONE.len() as i32),
        ("header", i32::from_le_bytes(ONE[..4].try_into().unwrap())),
    ] {
        assert_eq!(
            saved.data.get(&("proof".into(), key.into())),
            Some(&Scalar::Integer(expected))
        );
    }
    let mut second = reopened_p.launch_with(saved).unwrap();
    assert_eq!(second.views()[0].text, format!("Read 1 APK {}", ONE.len()));
    second.click(1).unwrap();
    storage::save_preferences(&mut fs, &mut second).unwrap();
    assert_eq!(second.views()[0].text, format!("Read 2 APK {}", ONE.len()));
    assert_eq!(a.program.source_bytes(|s| s.len()), Some(ONE.len()));
    storage::remove(&mut fs, &original).unwrap();
    storage::install(&mut fs, &original).unwrap();
    assert_eq!(original.launch_with(profile).err(), Some(Error::Changed));
    a.click(1).unwrap();
    assert_eq!(a.views()[0].text, "Unavailable");
    let mut reopened = launch(&fs);
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    reopened.click(1).unwrap();
    assert_eq!(reopened.views()[0].text, "Unavailable");
    launch(&fs);
}

#[test]
fn only_owner_receives_a_code_path_and_it_confers_no_mutation_or_parent_rights() {
    let (fs, original) = installed();
    let mut a = launch(&fs);
    let p = &mut a.program;
    let s = &mut a.state;
    let mut b = Budget::new(s).unwrap();
    let other = VisiblePackage::from_info(&crate::Info {
        id: "dev.orbita.other".into(),
        ..Default::default()
    })
    .unwrap();
    p.catalog.push(other);
    for actor in [This, Application] {
        let owner = s
            .catalog_call(p, CatalogOp::Owner, &[actor], &mut b)
            .unwrap();
        let field = s
            .package_field(p, owner, Member::SourceDir, &mut b)
            .unwrap();
        let path = s.file_call(p, CodePath, &[actor], &mut b).unwrap().unwrap();
        assert_eq!(field.string_ref(p, s).unwrap(), PATH);
        assert_eq!(path.string_ref(p, s).unwrap(), PATH);
    }
    assert_eq!(
        s.package_field(p, Value::ApplicationInfo(1), Member::SourceDir, &mut b),
        Ok(Int(0))
    );
    assert_eq!(
        s.package_field(p, Value::PackageInfo(0), Member::SourceDir, &mut b),
        Err(Bad)
    );
    b.archive = Some(Arc::new(
        VisiblePackage::from_info(original.info()).unwrap(),
    ));
    let selected = s
        .catalog_call(
            p,
            CatalogOp::Archive,
            &[Value::PackageManager, Value::ArchivePath, Int(0)],
            &mut b,
        )
        .unwrap();
    let app = s
        .package_field(p, selected, Member::Application, &mut b)
        .unwrap();
    assert_eq!(
        s.package_field(p, app, Member::SourceDir, &mut b),
        Ok(Int(0))
    );
    b.archive = None;
    assert_eq!(s.package_field(p, app, Member::SourceDir, &mut b), Err(Bad));
    let file = b.files.allocate(Flavor::File).unwrap();
    s.file_call(p, Init, &[file, S(PATH)], &mut b).unwrap();
    let files = s.file_call(p, Files, &[This], &mut b).unwrap().unwrap();
    for (op, expected) in [
        (Exists, 1),
        (CanRead, 1),
        (CanWrite, 0),
        (IsFile, 1),
        (IsDirectory, 0),
        (IsHidden, 0),
        (Delete, 0),
        (MakeDir, 0),
        (MakeDirs, 0),
        (Parent, 0),
        (ParentName, 0),
        (List, 0),
        (ListFiles, 0),
    ] {
        assert_eq!(
            s.file_call(p, op, &[file], &mut b).unwrap(),
            Some(Int(expected))
        );
    }
    for args in [[file, files], [files, file]] {
        assert_eq!(s.file_call(p, Rename, &args, &mut b).unwrap(), Some(Int(0)));
    }
    for arg in [S(PATH), file] {
        let writer = b.files.allocate(Flavor::Output).unwrap();
        assert!(matches!(
            s.file_call(p, StartOutput, &[writer, arg, Int(1)], &mut b),
            Err(Failure::Checked(Fault::Missing))
        ));
    }
    let child = b.files.allocate(Flavor::File).unwrap();
    assert!(
        s.file_call(p, Child, &[child, file, S("child")], &mut b)
            .is_err()
    );
    assert!(!a.needs_save());
    assert!(Arc::ptr_eq(
        &original.bytes,
        &fs.file_version(INSTALLED).unwrap()
    ));
}

#[test]
fn reject_foreign_native_relative_and_noncanonical_paths() {
    assert_eq!(Location::parse(ID, PATH), Ok(Location::Source));
    for path in [
        INSTALLED,
        "/data/app/dev.orbita.other/base.apk",
        "/data/app/dev.orbita.selfapk.old/base.apk",
        "/data/app/dev.orbita.selfapk//base.apk",
        "/data/app/dev.orbita.selfapk/base.apk/",
        "/data/app/dev.orbita.selfapk/../dev.orbita.other/base.apk",
        "/data/app/dev.orbita.selfapk/base.apk\0",
        "/data/app/dev.orbita.selfapk/base.apk/sub",
        "/data/app/dev.orbita.selfapk/./base.apk",
        "data/app/dev.orbita.selfapk/base.apk",
        "base.apk",
        "../base.apk",
        "file:///data/app/dev.orbita.selfapk/base.apk",
    ] {
        assert!(Location::parse(ID, path).is_err(), "{path:?}");
    }
    assert!(Location::parse("../", "/data/app/..//base.apk").is_err());
}

#[test]
fn open_streams_and_pending_profiles_do_not_survive_removal_or_signed_update() {
    for update in [false, true] {
        let (mut fs, old) = installed();
        let prefs = storage::preferences(&fs, &old).unwrap();
        let mut a = launch(&fs);
        let p = &a.program;
        let s = &mut a.state;
        let mut b = Budget::new(s).unwrap();
        let input = b.files.allocate(Flavor::Input).unwrap();
        s.file_call(p, StartInput, &[input, S(PATH)], &mut b)
            .unwrap();
        let buffer = b.new_bytes(Int(8)).unwrap();
        assert_eq!(
            s.file_call(p, Read, &[input], &mut b).unwrap(),
            Some(Int(80))
        );
        assert_eq!(
            s.file_call(p, ReadBlock, &[input, buffer, Int(2), Int(3)], &mut b)
                .unwrap(),
            Some(Int(3))
        );
        assert_eq!(&b.bytes[0], &[0, 0, 75, 3, 4, 0, 0, 0]);
        assert_eq!(
            s.file_call(p, Available, &[input], &mut b).unwrap(),
            Some(Int(ONE.len() as i32 - 4))
        );
        let mut next = package(TWO);
        if update {
            next.prepare_update(Package::inspect_snapshot(old.bytes.clone()).unwrap())
                .unwrap();
            storage::update(&mut fs, &next).unwrap();
        } else {
            storage::remove(&mut fs, &old).unwrap();
        }
        assert_eq!(old.launch_with(prefs).err(), Some(Error::Changed));
        for op in [Read, Available, ReadBlock] {
            let args = [input, buffer];
            let args = if op == ReadBlock {
                &args[..]
            } else {
                &args[..1]
            };
            assert!(matches!(
                s.file_call(p, op, args, &mut b),
                Err(Failure::Checked(Fault::Io))
            ));
        }
        assert_eq!(&b.bytes[0], &[0, 0, 75, 3, 4, 0, 0, 0]);
        s.file_call(p, CloseInput, &[input], &mut b).unwrap();
        let fresh = b.files.allocate(Flavor::Input).unwrap();
        assert!(matches!(
            s.file_call(p, StartInput, &[fresh, S(PATH)], &mut b),
            Err(Failure::Checked(Fault::Missing))
        ));
        assert_eq!(
            s.file_call(p, CodePath, &[This], &mut b).unwrap(),
            Some(Int(0))
        );
        assert_eq!(
            s.package_field(p, Value::ApplicationInfo(0), Member::SourceDir, &mut b),
            Ok(Int(0))
        );
        a.click(1).unwrap();
        assert_eq!(a.views()[0].text, "Unavailable");
        if update {
            launch(&fs);
        }
    }
}

#[test]
fn deferred_installation_uses_only_the_review_read_and_releases_the_last_pin() {
    use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use orbita_fs::{FileSource, FsError};
    struct Medium(AtomicUsize);
    impl FileSource for Medium {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            assert_eq!(self.0.fetch_add(1, Relaxed), 0, "unexpected APK reload");
            Ok(Arc::new(ONE.to_vec()))
        }
    }

    let (mut fs, original) = installed();
    let medium = Arc::new(Medium(AtomicUsize::new(0)));
    fs.install_source(INSTALLED, ONE.len(), medium.clone())
        .unwrap();
    assert_eq!(
        storage::preferences(&fs, &original).err(),
        Some(Error::Changed)
    );
    assert_eq!(medium.0.load(Relaxed), 0);
    let bytes = storage::snapshot(&fs, INSTALLED).unwrap();
    let weak = Arc::downgrade(&bytes);
    let verified = Package::inspect_snapshot(bytes).unwrap();
    let prefs = storage::preferences(&fs, &verified).unwrap();
    let mut running = verified.launch_with(prefs.clone()).unwrap();
    assert!(
        running
            .program
            .source_bytes(|s| { core::ptr::eq(s, weak.upgrade().unwrap().as_slice()) })
            .unwrap()
    );
    for count in [1, 2] {
        running.click(1).unwrap();
        assert_eq!(
            running.views()[0].text,
            format!("Read {count} APK {}", ONE.len())
        );
        storage::save_preferences(&mut fs, &mut running).unwrap();
    }
    drop(running);
    assert!(weak.upgrade().is_none(), "a saved profile pinned the APK");
    assert_eq!(
        prefs.binding.as_ref().unwrap().open_source().err(),
        Some(Error::Changed)
    );
    assert_eq!(medium.0.load(Relaxed), 1);
}

#[test]
fn two_installed_packages_cannot_open_each_others_guessed_paths() {
    let (mut fs, _) = installed();
    let pocket =
        Package::inspect(include_bytes!("../../../tests/pocket/Pocket.apk").to_vec()).unwrap();
    storage::install(&mut fs, &pocket).unwrap();
    let prefs = storage::preferences(&fs, &pocket).unwrap();
    let mut other = pocket.launch_with(prefs).unwrap();
    let mut owner = launch(&fs);
    assert!(other.program.source.is_none());
    const OTHER: &str = "/data/app/dev.orbita.pocket/base.apk";
    for (app, guessed) in [(&mut owner, OTHER), (&mut other, PATH)] {
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let input = b.files.allocate(Flavor::Input).unwrap();
        assert!(matches!(
            s.file_call(p, StartInput, &[input, S(guessed)], &mut b),
            Err(Failure::Runtime(Error::Framework))
        ));
        assert!(matches!(
            b.files.slot(input).unwrap(),
            Handle::Empty(Flavor::Input)
        ));
        assert!(b.bytes.is_empty());
    }
    let p = &other.program;
    let s = &mut other.state;
    let mut b = Budget::new(s).unwrap();
    let unopened = b.files.allocate(Flavor::Input).unwrap();
    assert!(matches!(
        s.file_call(p, StartInput, &[unopened, S(OTHER)], &mut b),
        Err(Failure::Checked(Fault::Missing))
    ));
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(storage::snapshot(&fs, INSTALLED).is_err());
    owner.click(1).unwrap();
    assert_eq!(owner.views()[0].text, "Unavailable");
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert!(owner.program.source_bytes(|s| s.len()).is_none());
    launch(&fs);
}
