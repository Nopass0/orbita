//! Exercise the actual installed file version and Android private store.
//! Calls are made to Orbita services only. No DEX runs on the host.
use super::*;
use crate::dex::{CatalogOp, FileOp::*, Flavor, Member};
use crate::{Package, storage};
use Value::{Application, BaseContext, Int, Platform as S};
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

const APK: &[u8] = include_bytes!("../../../tests/apkpaths/ApkPaths.apk");
const ID: &str = "dev.orbita.apkpaths";
const INSTALLED: &str = "/home/user/Android/dev.orbita.apkpaths.apk";

fn package() -> Package {
    Package::inspect(APK.to_vec()).unwrap()
}

#[test]
fn apkpaths_screen_matches_the_current_orbitafs_version_and_only_its_private_files() {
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
    let pkg = package();
    assert_eq!(pkg.info().id, ID);
    assert_eq!(
        package().bind_program(&Preferences::default()).err(),
        Some(Error::Storage)
    );
    assert!(storage::preferences(&fs, &pkg).is_err());
    storage::install(&mut fs, &pkg).unwrap();
    let bytes = storage::snapshot(&fs, INSTALLED).unwrap();
    assert_eq!(&bytes[..], APK);
    let current = Package::inspect_snapshot(bytes).unwrap();
    let prefs = storage::preferences(&fs, &current).unwrap();
    let p = current.bind_program(&prefs).unwrap();
    let mut s = State::initial_state(&p, Intent::new(p.entry), prefs, None, None).unwrap();
    let mut b = Budget::new(&s).unwrap();
    for actor in [BaseContext, Application] {
        assert!(
            s.catalog_call(&p, CatalogOp::Owner, &[actor], &mut b)
                .is_err()
        );
        assert!(s.file_call(&p, Files, &[actor], &mut b).is_err());
        assert!(s.file_call(&p, ContextList, &[actor], &mut b).is_err());
    }
    let app = p.application.as_ref().unwrap();
    s.application_super(
        &p,
        Call::AppAttach,
        app.attach.unwrap(),
        1,
        &[Application, BaseContext],
    )
    .unwrap();
    let owner = s
        .catalog_call(&p, CatalogOp::Owner, &[BaseContext], &mut b)
        .unwrap();
    assert_eq!(owner, Value::ApplicationInfo(0));
    let source = s
        .package_field(&p, owner, Member::SourceDir, &mut b)
        .unwrap();
    assert_eq!(
        source.string_ref(&p, &s).unwrap(),
        "/data/app/dev.orbita.apkpaths/base.apk"
    );
    let apk = b.files.allocate(Flavor::File).unwrap();
    s.file_call(&p, Init, &[apk, source], &mut b).unwrap();
    assert_eq!(
        s.file_call(&p, CanRead, &[apk], &mut b).unwrap(),
        Some(Int(1))
    );
    assert_eq!(
        s.file_call(&p, CanWrite, &[apk], &mut b).unwrap(),
        Some(Int(0))
    );
    assert!(
        s.file_call(&p, OpenInput, &[BaseContext, S("file")], &mut b)
            .is_err()
    );
    let out = b.files.allocate(Flavor::Output).unwrap();
    assert!(s.file_call(&p, StartOutput, &[out, apk], &mut b).is_err());
    s.application_super(&p, Call::AppCreate, app.create.unwrap(), 1, &[Application])
        .unwrap();
    let current = s
        .catalog_call(&p, CatalogOp::Owner, &[Application], &mut b)
        .unwrap();
    assert_eq!(owner, current);
    let data = s
        .package_field(&p, current, Member::DataDir, &mut b)
        .unwrap();
    assert_eq!(
        data.string_ref(&p, &s).unwrap(),
        "/data/user/0/dev.orbita.apkpaths"
    );
    let root = b.files.allocate(Flavor::File).unwrap();
    for bad in [
        S("../files"),
        S("/files"),
        S("files/.."),
        S("shared_prefs"),
        S("files//x"),
    ] {
        assert!(
            s.file_call(&p, ChildText, &[root, data, bad], &mut b)
                .is_err()
        );
    }
    for base in [
        S("/data/user/0/dev.orbita.other"),
        S("/data/user/0/dev.orbita.apkpaths2"),
        S(INSTALLED),
        source,
        apk,
    ] {
        assert!(
            s.file_call(&p, ChildText, &[root, base, S("files")], &mut b)
                .is_err()
        );
    }
    assert!(
        s.file_call(&p, Child, &[root, data, S("files")], &mut b)
            .is_err()
    );
    s.file_call(&p, ChildText, &[root, data, S("files")], &mut b)
        .unwrap();
    let direct = s
        .file_call(&p, Files, &[Application], &mut b)
        .unwrap()
        .unwrap();
    for dir in [direct, root] {
        let path = s.file_call(&p, Absolute, &[dir], &mut b).unwrap().unwrap();
        assert_eq!(
            path.string_ref(&p, &s).unwrap(),
            "/data/user/0/dev.orbita.apkpaths/files"
        );
    }
    assert!(!s.preferences.dirty);
    use crate::dex::Access::{Apply, Edit, Open, PutFlag, PutText};
    let store = s
        .preference(&p, Open, &[Application, S("startup"), Int(0)], &mut b)
        .unwrap()
        .unwrap();
    let editor = s.preference(&p, Edit, &[store], &mut b).unwrap().unwrap();
    for (key, path) in [("apk", apk), ("directory", root), ("root", direct)] {
        let value = s.file_call(&p, Absolute, &[path], &mut b).unwrap().unwrap();
        s.preference(&p, PutText, &[editor, S(key), value], &mut b)
            .unwrap();
    }
    let allowed = s.file_call(&p, CanRead, &[apk], &mut b).unwrap().unwrap();
    s.preference(&p, PutFlag, &[editor, S("readable"), allowed], &mut b)
        .unwrap();
    s.preference(&p, Apply, &[editor], &mut b).unwrap();
    let input = b.files.allocate(Flavor::Input).unwrap();
    s.file_call(&p, StartInput, &[input, apk], &mut b).unwrap();
    let header = b.new_bytes(Int(4)).unwrap();
    assert_eq!(
        s.file_call(&p, ReadBlock, &[input, header], &mut b)
            .unwrap(),
        Some(Int(4))
    );
    s.file_call(&p, CloseInput, &[input], &mut b).unwrap();
    let file = b.files.allocate(Flavor::File).unwrap();
    s.file_call(&p, Child, &[file, root, S("header.bin")], &mut b)
        .unwrap();
    s.file_call(&p, StartOutput, &[out, file], &mut b).unwrap();
    s.file_call(&p, WriteBlock, &[out, header, Int(0), Int(4)], &mut b)
        .unwrap();
    s.file_call(&p, CloseOutput, &[out], &mut b).unwrap();
    b.files.finish(&mut s.preferences).unwrap();
    let mut a = Activity {
        program: p,
        state: s,
        history: Vec::new(),
        closed: false,
        views: Vec::new(),
        title: String::new(),
    };
    assert!(a.needs_save());
    storage::save_preferences(&mut fs, &mut a).unwrap();
    // Cross-check the independent phone predicate on actual OrbitaFS bytes.
    use sha2::{Digest, Sha256};
    const STATE: &str = "/home/user/Android/.storage/dev.orbita.apkpaths.prs";
    assert_eq!(storage::snapshot(&fs, STATE).err(), Some(Error::Storage));
    let raw = fs.file_version(STATE).unwrap();
    assert_eq!(raw.len(), 265);
    assert_eq!(
        alloc::format!("{:x}", Sha256::digest(raw.as_slice())),
        "0c3eea3978064b04b2f1b71860ad77c121e7506ad29059a74e143f228edd0fd5"
    );
    let saved = storage::preferences(&fs, &pkg).unwrap();
    let files::tree::Node::File(bytes) = &saved.files["header.bin"] else {
        panic!()
    };
    assert_eq!(&bytes[..], &APK[..4]);
    assert_eq!(&bytes[..], b"PK\x03\x04");
    assert_eq!(saved.files.len(), 1);
    assert_eq!(&storage::snapshot(&fs, INSTALLED).unwrap()[..], APK);
    let (mut reader, program, mut budget, stream) = reopen_private(&fs, saved.clone());
    storage::remove(&mut fs, &pkg).unwrap();
    assert!(matches!(
        reader.file_call(&program, Read, &[stream], &mut budget),
        Err(files::Failure::Checked(crate::dex::Fault::Io))
    ));
    reader
        .file_call(&program, CloseInput, &[stream], &mut budget)
        .unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    assert_eq!(
        a.state
            .file_call(&a.program, CanRead, &[apk], &mut b)
            .unwrap(),
        Some(Int(0))
    );
    let input = b.files.allocate(Flavor::Input).unwrap();
    assert!(
        a.state
            .file_call(&a.program, StartInput, &[input, apk], &mut b)
            .is_err()
    );
    assert_eq!(package().bind_program(&saved).err(), Some(Error::Changed));
}

// Re-enter attachBaseContext with the exact private bytes from a previous
// successful event. No native path or byte array comes from the test.
fn reopen_private(fs: &MemoryVolume, saved: Preferences) -> (State, Program, Budget, Value) {
    let pkg = Package::inspect_snapshot(storage::snapshot(fs, INSTALLED).unwrap()).unwrap();
    let p = pkg.bind_program(&saved).unwrap();
    let mut s = State::initial_state(&p, Intent::new(p.entry), saved, None, None).unwrap();
    let mut b = Budget::new(&s).unwrap();
    let name = S("header.bin");
    for context in [BaseContext, Application] {
        assert!(
            s.file_call(&p, OpenInput, &[context, name], &mut b)
                .is_err()
        );
    }
    s.application_super(
        &p,
        Call::AppAttach,
        p.application.as_ref().unwrap().attach.unwrap(),
        1,
        &[Application, BaseContext],
    )
    .unwrap();
    for denied in [S("../header.bin"), S("/home/user/notes"), S("x/y")] {
        assert!(
            s.file_call(&p, OpenInput, &[BaseContext, denied], &mut b)
                .is_err()
        );
    }
    assert!(
        s.file_call(&p, OpenOutput, &[BaseContext, name, Int(0)], &mut b)
            .is_err()
    );
    assert!(
        s.file_call(&p, Remove, &[BaseContext, name], &mut b)
            .is_err()
    );
    let direct = s
        .file_call(&p, OpenInput, &[BaseContext, name], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.file_call(&p, Read, &[direct], &mut b).unwrap(),
        Some(Int(80))
    );
    s.file_call(&p, CloseInput, &[direct], &mut b).unwrap();
    let file = s
        .file_call(&p, StreamPath, &[Application, name], &mut b)
        .unwrap()
        .unwrap();
    let path = s.file_call(&p, Absolute, &[file], &mut b).unwrap().unwrap();
    let stream = b.files.allocate(Flavor::Input).unwrap();
    s.file_call(&p, StartInput, &[stream, path], &mut b)
        .unwrap();
    assert_eq!(
        s.file_call(&p, Available, &[stream], &mut b).unwrap(),
        Some(Int(4))
    );
    let buffer = b.new_bytes(Int(4)).unwrap();
    assert_eq!(
        s.file_call(&p, ReadBlock, &[stream, buffer, Int(1), Int(2)], &mut b)
            .unwrap(),
        Some(Int(2))
    );
    assert_eq!(&b.bytes[0], b"\0PK\0");
    assert!(!s.preferences.dirty);
    (s, p, b, stream)
}

#[test]
fn signed_startup_inputs_read_the_installed_package_then_the_saved_header() {
    use crate::activity::preferences::Scalar;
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
    let apk = include_bytes!("../../../tests/apkpaths/read/AppRead.apk");
    let pkg = Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    let load = |fs: &MemoryVolume| {
        let pkg = Package::inspect_snapshot(storage::snapshot(fs, INSTALLED).unwrap()).unwrap();
        let prefs = storage::preferences(fs, &pkg).unwrap();
        pkg.launch_with(prefs).unwrap()
    };
    let key = |name: &str| (String::from("startup"), String::from(name));
    let mut first = load(&fs);
    assert_eq!(first.views()[0].text, "Ready");
    assert_eq!(
        first.state.preferences.data[&key("magic")],
        Scalar::Integer(80)
    );
    assert!(!first.state.preferences.data.contains_key(&key("count")));
    first.click(1).unwrap();
    assert_eq!(first.views()[0].text, "Header verified");
    storage::save_preferences(&mut fs, &mut first).unwrap();
    drop(first);
    let mut reopened = load(&fs);
    assert_eq!(reopened.views()[0].text, "Header verified");
    assert_eq!(
        reopened.state.preferences.data[&key("count")],
        Scalar::Integer(4)
    );
    assert_eq!(
        reopened.state.preferences.data[&key("signature")],
        Scalar::Integer(75)
    );
    storage::save_preferences(&mut fs, &mut reopened).unwrap();
    let staged = storage::preferences(&fs, &pkg).unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(pkg.launch_with(staged).err(), Some(Error::Changed));
}

#[test]
fn signed_startup_lists_only_live_private_entries_for_the_active_owner() {
    use crate::activity::preferences::Scalar;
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
    fs.create_file_path("/home/user/foreign", b"outside")
        .unwrap();
    let apk = include_bytes!("../../../tests/apkpaths/list/AppList.apk");
    let pkg = Package::inspect(apk.to_vec()).unwrap();
    pkg.installable().unwrap();
    storage::install(&mut fs, &pkg).unwrap();
    let open = |fs: &MemoryVolume, expected| {
        let original = fs.revision();
        let pkg = Package::inspect_snapshot(storage::snapshot(fs, INSTALLED).unwrap()).unwrap();
        let prefs = storage::preferences(fs, &pkg).unwrap();
        let app = pkg.launch_with(prefs).unwrap();
        let values = &app.state.preferences.data;
        let key = |name: &str| (String::from("startup"), String::from(name));
        for name in ["before", "entries", "names"] {
            assert_eq!(values[&key(name)], Scalar::Integer(expected), "{name}");
        }
        assert_eq!(values[&key("backups")], Scalar::Flag(false));
        assert_eq!(values[&key("roots")], Scalar::Integer(2));
        assert_eq!(values[&key("directory0")], Scalar::Flag(true));
        for name in ["first", "root0"] {
            assert_eq!(values[&key(name)], Scalar::Text(String::from("cache")));
        }
        assert_eq!(fs.revision(), original);
        app
    };
    let mut first = open(&fs, 0);
    assert_eq!(first.views()[0].text, "Ready");
    first.click(1).unwrap();
    storage::save_preferences(&mut fs, &mut first).unwrap();
    let mut second = open(&fs, 1);
    assert_eq!(second.views()[0].text, "Header verified");
    let mut budget = Budget::new(&second.state).unwrap();
    let root = second
        .state
        .file_call(&second.program, Files, &[Application], &mut budget)
        .unwrap()
        .unwrap();
    let Some(Value::Directory(slot)) = second
        .state
        .file_call(&second.program, ListFiles, &[root], &mut budget)
        .unwrap()
    else {
        panic!("missing listing")
    };
    let child = budget.directory_at(slot, Int(0)).unwrap();
    assert!(budget.directory_at(slot, Int(1)).is_err());
    assert_eq!(
        second
            .state
            .file_call(&second.program, IsFile, &[child], &mut budget)
            .unwrap(),
        Some(Int(1))
    );
    assert!(
        second
            .state
            .file_call(&second.program, ContextList, &[BaseContext], &mut budget)
            .is_err()
    );
    fs.select_desktop_home(1001, [1; 16], false).unwrap();
    for (op, actor) in [
        (ListFiles, root),
        (ContextList, Application),
        (IsFile, child),
    ] {
        assert!(
            second
                .state
                .file_call(&second.program, op, &[actor], &mut budget)
                .is_err()
        );
    }
    storage::install(&mut fs, &pkg).unwrap();
    assert_eq!(open(&fs, 0).views()[0].text, "Ready");
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut resumed = open(&fs, 1);
    resumed.click(2).unwrap();
    storage::save_preferences(&mut fs, &mut resumed).unwrap();
    assert_eq!(open(&fs, 0).views()[0].text, "Ready");
}
