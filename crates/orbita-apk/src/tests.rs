use super::*;

const COUNTER: &[u8] = include_bytes!("../tests/counter/Counter.apk");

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
fn native_and_split_dex_metadata_remain_readable_but_do_not_execute() {
    let (manifest, dex) = parts();
    let main = [
        ("AndroidManifest.xml", manifest.as_slice()),
        ("classes.dex", dex.as_slice()),
    ];
    let mut files = main.to_vec();
    let plain = Package::inspect(zip(&files)).unwrap();
    assert_eq!(plain.launch().unwrap().views()[1].text, "20");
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
        let click = p.click.unwrap();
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
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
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
