//! Check the desktop gates with a stopped address space, real permissions
//! and the same OrbitaFS inode used by the shell.
use super::*;
use orbita_fs::InodePermissions;

const PATH: &str = "/home/user/docs/doc";
const ACCESS: u64 = 321; // Unaligned FILETIMEs are legal.
const WRITE: u64 = 341;
const BIRTH: u64 = 361;
const EPOCH: u64 = 116_444_736_000_000_000;
const LATER: u64 = 133_644_748_341_234_567;

fn prepared() -> Command {
    let mut t = Command::new();
    t.fs.create_file_path(PATH, b"original").unwrap();
    assert!(t.mem.write(ACCESS, &(EPOCH - 1).to_le_bytes()));
    assert!(t.mem.write(WRITE, &LATER.to_le_bytes()));
    t
}

fn open(t: &mut Command, rights: u64) -> u64 {
    let h = t.invoke(WinCall::OpenA, [128, rights, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    h
}

fn tick(t: &Command, field: u64) -> u64 {
    u64::from_le_bytes(t.mem.read(field, 8).unwrap().try_into().unwrap())
}

#[test]
fn independent_filetime_fields_share_the_metadata_and_search_format() {
    let mut t = prepared();
    let h = open(&mut t, 0xc000_0000);
    let id = t.fs.stat_path(PATH).unwrap().inode;
    t.fs.set_times_inode(id, 1, Some([Some(-1), Some(0)]))
        .unwrap();
    assert!(t.mem.write(BIRTH, &[1; 8]));
    assert_eq!(
        t.invoke(WinCall::GetFileTime, [h, BIRTH, ACCESS, WRITE], 0),
        1
    );
    assert_eq!(
        [tick(&t, BIRTH), tick(&t, ACCESS), tick(&t, WRITE)],
        [0, EPOCH - 1, EPOCH]
    );

    assert!(t.mem.write(WRITE, &LATER.to_le_bytes()));
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, BIRTH, 0, WRITE], 0), 1);
    let times = t.fs.stat_path(PATH).unwrap().times;
    assert_eq!(times.accessed_ns, Some(-1));
    assert_eq!(times.modified_ns, Some(1_720_001_234_123_456_700));
    assert_eq!(times.changed_ns, 54_321_000_000_000);
    assert!(t.mem.write(WRITE, &[0; 8]));
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, ACCESS, WRITE], 0), 1);
    let times = t.fs.stat_path(PATH).unwrap().times;
    assert_eq!(times.accessed_ns, Some(-100));
    assert_eq!(times.modified_ns, Some(1_720_001_234_123_456_700));
    assert_eq!(t.invoke(WinCall::GetFileTime, [h, 0, 0, WRITE], 0), 1);
    assert_eq!(tick(&t, WRITE), LATER);
    assert_eq!(t.invoke(WinCall::Information, [h, 400, 0, 0], 0), 1);
    assert_eq!(
        [tick(&t, 404), tick(&t, 412), tick(&t, 420)],
        [0, EPOCH - 1, LATER]
    );
    assert!(t.mem.write(128, b"d\0o\0c\0\0\0"));
    let search = t.invoke(WinCall::FindFirst, [128, 400, 0, 0], 0);
    assert_ne!(search, u64::MAX);
    assert_eq!(
        [tick(&t, 404), tick(&t, 412), tick(&t, 420)],
        [0, EPOCH - 1, LATER]
    );
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"original");
}

#[test]
fn attribute_only_handles_never_grant_contents_or_truncate() {
    let mut t = prepared();
    for rights in [0x80, 0x100, 0x180] {
        assert_eq!(t.invoke(WinCall::OpenA, [128, rights, 7, 0], 2), u64::MAX);
        assert_eq!(t.error(), 5);
        let h = open(&mut t, rights);
        for call in [WinCall::Read, WinCall::Write] {
            assert_eq!(t.invoke(call, [h, 128, 2, 256], 0), 0);
            assert_eq!(t.error(), 5);
        }
        assert_eq!(
            t.invoke(WinCall::SetFileTime, [h, 0, ACCESS, WRITE], 0),
            u64::from(rights & 256 != 0)
        );
        assert_eq!(
            t.invoke(WinCall::GetFileTime, [h, 0, 0, 411], 0),
            u64::from(rights & 128 != 0)
        );
        assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    }
    for rights in [0, 1, 2, 4, 7] {
        let h = open(&mut t, rights);
        for call in [WinCall::GetFileTime, WinCall::SetFileTime] {
            assert_eq!(t.invoke(call, [h, 0, ACCESS, WRITE], 0), 0);
            assert_eq!(t.error(), 5);
        }
    }
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"original");
    t.mem.write(128, b"new\0");
    assert_eq!(t.invoke(WinCall::OpenA, [128, 0x100, 7, 0], 1), u64::MAX);
    assert!(t.fs.stat_path("/home/user/docs/new").is_err());
}

#[test]
fn invalid_inputs_and_unsupported_creation_or_suppression_are_atomic() {
    let mut t = prepared();
    let h = open(&mut t, 0x180);
    let times = t.fs.stat_path(PATH).unwrap().times;
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, 0, 0], 0), 1);
    assert_eq!(
        t.invoke(WinCall::SetFileTime, [h, BIRTH, BIRTH, BIRTH], 0),
        1
    );
    assert_eq!(t.fs.stat_path(PATH).unwrap().times, times);
    for (ptr, ticks, code) in [
        (WRITE, 1, 87),
        (WRITE, u64::MAX - 1, 87),
        (WRITE, u64::MAX, 50),
        (BIRTH, EPOCH, 50),
        (BIRTH, u64::MAX, 50),
    ] {
        assert!(t.mem.write(ptr, &ticks.to_le_bytes()));
        assert_eq!(
            t.invoke(WinCall::SetFileTime, [h, BIRTH, ACCESS, WRITE], 0),
            0
        );
        assert_eq!(t.error(), code);
        assert_eq!(t.fs.stat_path(PATH).unwrap().times, times);
    }
    assert!(t.mem.write(BIRTH, &[0; 8]));
    assert!(t.mem.write(WRITE, &LATER.to_le_bytes()));
    for bad in [1017, u64::MAX] {
        for args in [
            [h, bad, ACCESS, WRITE],
            [h, 0, bad, WRITE],
            [h, 0, ACCESS, bad],
        ] {
            for call in [WinCall::SetFileTime, WinCall::GetFileTime] {
                assert_eq!(t.invoke(call, args, 0), 0);
                assert_eq!(t.error(), 998);
                assert_eq!([tick(&t, ACCESS), tick(&t, WRITE)], [EPOCH - 1, LATER]);
                assert_eq!(t.fs.stat_path(PATH).unwrap().times, times);
            }
        }
    }
}

#[test]
fn metadata_retains_identity_through_rename_and_unlink() {
    let mut t = prepared();
    let h = open(&mut t, 0x180);
    let renamed = "/home/user/docs/new";
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .rename_posix(PATH, renamed, false)
        .unwrap();
    t.fs.create_file_path(PATH, b"replacement").unwrap();
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, ACCESS, 0], 0), 1);
    assert_eq!(
        t.fs.stat_path(renamed).unwrap().times.accessed_ns,
        Some(-100)
    );
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .unlink_file(renamed)
        .unwrap();
    t.fs.create_file_path(renamed, b"also new").unwrap();
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, 0, WRITE], 0), 1);
    assert_eq!(t.invoke(WinCall::GetFileTime, [h, 0, 400, 408], 0), 1);
    assert_eq!([tick(&t, 400), tick(&t, 408)], [EPOCH - 1, LATER]);
    for name in [PATH, renamed] {
        assert_eq!(t.fs.stat_path(name).unwrap().times, Default::default());
    }
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    for call in [WinCall::GetFileTime, WinCall::SetFileTime] {
        for token in [h, 0, 0x104, u64::MAX] {
            assert_eq!(t.invoke(call, [token, 0, ACCESS, WRITE], 0), 0);
            assert_eq!(t.error(), 6);
        }
    }
}

#[test]
fn revoked_permissions_or_changed_owner_stop_previously_opened_handles() {
    let mut t = prepared();
    let h = open(&mut t, 0x180);
    t.fs.set_permissions_path(PATH, InodePermissions(0o400))
        .unwrap();
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, ACCESS, WRITE], 0), 0);
    assert_eq!(t.error(), 5);
    t.fs.set_permissions_path(PATH, InodePermissions(0o200))
        .unwrap();
    assert_eq!(t.invoke(WinCall::GetFileTime, [h, 0, ACCESS, WRITE], 0), 0);
    assert_eq!(t.error(), 5);
    t.fs.set_permissions_path(PATH, InodePermissions(0o666))
        .unwrap();
    t.fs.set_owner_path(PATH, 1001, 1001).unwrap();
    assert_eq!(t.invoke(WinCall::SetFileTime, [h, 0, ACCESS, WRITE], 0), 0);
    assert_eq!(t.error(), 5);
    assert_eq!(t.fs.stat_path(PATH).unwrap().times, Default::default());
}
