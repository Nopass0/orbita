//! Native stream and login boundaries through the same signed Pocket
//! installation used by the regular launcher.
use super::*;
use crate::{Package, storage};
use FileOp::*;
use Value::{Int, Platform as S, This};
use orbita_fs::{BlockSize, FsCapabilities, InodePermissions, MemoryVolume, VolumeId};

const DEST: &str = "/home/user/Android/dev.orbita.pocket.apk";
const RECORD: &str = "/home/user/Android/.storage/dev.orbita.pocket.prs";
const ROOT: &str = "/home/user/Android/.storage";

fn package() -> Package {
    Package::inspect(include_bytes!("../../../tests/pocket/Pocket.apk").to_vec()).unwrap()
}

fn installed() -> MemoryVolume {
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
    fs.select_desktop_home(1002, [2; 16], true).unwrap();
    let pkg = package();
    storage::install(&mut fs, &pkg).unwrap();
    let profile = storage::preferences(&fs, &pkg).unwrap();
    let mut app = pkg.launch_with(profile).unwrap();
    for n in 1..=2 {
        app.click(2).unwrap();
        storage::save_preferences(&mut fs, &mut app).unwrap();
        assert_eq!(app.views()[1].text, format!("counter.bin  {n}"));
    }
    for (path, mode) in [(DEST, 0o600), (ROOT, 0o700), (RECORD, 0o600)] {
        let meta = fs.stat_path(path).unwrap();
        assert_eq!((meta.uid, meta.permissions.0), (1002, mode));
    }
    fs
}

#[test]
fn held_private_stream_and_metadata_expire_on_each_native_revocation() {
    for case in 0..9 {
        let mut fs = installed();
        let pkg = package();
        let prefs = storage::preferences(&fs, &pkg).unwrap();
        let mut app = pkg.launch_with(prefs.clone()).unwrap();
        let (s, p) = (&mut app.state, &app.program);
        let mut b = Budget::new(s).unwrap();
        let root = s.file_call(p, Files, &[This], &mut b).unwrap().unwrap();
        let file = b.files.allocate(Flavor::File).unwrap();
        s.file_call(p, Child, &[file, root, S("settings/counter.bin")], &mut b)
            .unwrap();
        let input = b.files.allocate(Flavor::Input).unwrap();
        s.file_call(p, StartInput, &[input, file], &mut b).unwrap();
        assert_eq!(
            s.file_call(p, Available, &[input], &mut b).unwrap(),
            Some(Int(1))
        );
        let buf = b.new_bytes(Int(2)).unwrap();
        match case {
            0 => fs.select_desktop_home(1002, [2; 16], true).unwrap(),
            1 => fs.select_desktop_home(1003, [3; 16], true).unwrap(),
            2 => fs.set_owner_path(DEST, 1003, 1003).unwrap(),
            3 => fs
                .set_permissions_path(ROOT, InodePermissions(0o600))
                .unwrap(),
            4 => fs
                .set_permissions_path(RECORD, InodePermissions(0))
                .unwrap(),
            5 => fs.set_owner_path(RECORD, 1003, 1003).unwrap(),
            6 => fs.remove_path(RECORD).unwrap(),
            7 => fs
                .install_version(RECORD, fs.file_version(RECORD).unwrap())
                .unwrap(),
            _ => fs.remove_path(DEST).unwrap(),
        }
        assert_eq!(package().launch_with(prefs).err(), Some(Error::Changed));
        for op in [Read, Available, ReadBlock] {
            let args = [input, buf];
            let len = if op == ReadBlock { 2 } else { 1 };
            assert!(matches!(
                s.file_call(p, op, &args[..len], &mut b),
                Err(Failure::Checked(Fault::Io))
            ));
        }
        assert_eq!(b.bytes[0], [0, 0]);
        assert!(s.file_call(p, Exists, &[file], &mut b).is_err());
        assert!(s.file_call(p, Files, &[This], &mut b).is_err());
        let fresh = b.files.allocate(Flavor::Input).unwrap();
        assert!(matches!(
            s.file_call(p, StartInput, &[fresh, file], &mut b),
            Err(Failure::Checked(Fault::Missing))
        ));
        s.file_call(p, CloseInput, &[input], &mut b).unwrap();
        if matches!(case, 2..=5) {
            assert!(storage::preferences(&fs, &package()).is_err());
        }
    }
}

#[test]
fn record_competition_and_read_only_profile_cannot_publish_changes() {
    let mut fs = installed();
    let open = |fs: &MemoryVolume| {
        package()
            .launch_with(storage::preferences(fs, &package()).unwrap())
            .unwrap()
    };
    let mut first = open(&fs);
    let mut second = open(&fs);
    first.click(2).unwrap();
    storage::save_preferences(&mut fs, &mut first).unwrap();
    assert_eq!(second.click(2).err(), Some(Error::Changed));
    fs.set_permissions_path(RECORD, InodePermissions(0o400))
        .unwrap();
    let held = fs.file_version(RECORD).unwrap();
    let mut read_only = open(&fs);
    assert_eq!(read_only.views()[1].text, "counter.bin  3");
    read_only.click(2).unwrap();
    assert_eq!(
        storage::save_preferences(&mut fs, &mut read_only),
        Err(Error::Storage)
    );
    assert!(Arc::ptr_eq(&held, &fs.file_version(RECORD).unwrap()));
    assert_eq!(open(&fs).views()[1].text, "counter.bin  3");
}
