//! Check the Win64 wire layout against a live OrbitaFS file.
use super::*;
use orbita_fs::{AccessRequest, InodePermissions};

const PATH: &str = "/home/user/docs/doc";
const OUT: u64 = 321;
const EPOCH: u64 = 116_444_736_000_000_000;

fn setup(rights: u64) -> (Command, u64) {
    let mut t = Command::new();
    t.fs.create_file_path(PATH, b"original").unwrap();
    let h = t.invoke(WinCall::OpenA, [128, rights, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    (t, h)
}

fn number(t: &Command, offset: u64) -> u64 {
    u64::from_le_bytes(t.mem.read(OUT + offset, 8).unwrap().try_into().unwrap())
}

#[test]
fn basic_info_uses_live_dates_and_never_synthesizes_birth() {
    let (mut t, h) = setup(0x80);
    assert!(t.mem.write(OUT, &[0xcc; 41]));
    assert_eq!(t.invoke(WinCall::InformationEx, [h, 0, OUT, 41], 0), 1);
    assert_eq!(t.mem.read(OUT, 32).unwrap(), &[0; 32]);
    assert_eq!(number(&t, 32), 0x80);
    assert_eq!(t.mem.read(OUT + 40, 1).unwrap(), &[0xcc]);

    let id = t.fs.stat_path(PATH).unwrap().inode;
    t.fs.set_permissions_path(PATH, InodePermissions(0o400))
        .unwrap();
    t.fs.set_times_inode(id, -101, Some([Some(-1), Some(0)]))
        .unwrap();
    // Only the low DWORD is part of the class and size arguments.
    let args = [h, 1 << 32, OUT, (1 << 32) + 40];
    assert_eq!(t.invoke(WinCall::InformationEx, args, 0), 1);
    assert_eq!(
        [0, 8, 16, 24, 32].map(|at| number(&t, at)),
        [0, EPOCH - 1, EPOCH, EPOCH - 2, 1]
    );
    t.fs.set_times_inode(id, 0, Some([None, Some(1234)]))
        .unwrap();
    assert_eq!(t.invoke(WinCall::InformationEx, args, 0), 1);
    assert_eq!(number(&t, 16), EPOCH + 12);
    assert_eq!(number(&t, 24), EPOCH);
}

#[test]
fn standard_info_distinguishes_reserved_bytes_eof_and_the_unlinked_inode() {
    let (mut t, h) = setup(0x8000_0000);
    assert_eq!(t.invoke(WinCall::Seek, [h, 2, 0, 0], 0), 1);
    let mut home = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    let file = home
        .open_description(PATH, AccessRequest::READ_WRITE, None, false, false, false)
        .unwrap();
    file.allocate(&mut home, 8193, true).unwrap();
    let moved = "/home/user/docs/moved";
    home.rename_posix(PATH, moved, false).unwrap();
    t.fs.create_file_path(PATH, b"another file").unwrap();
    assert!(t.mem.write(OUT, &[0xcc; 25]));
    let args = [h, 1, OUT, 25];
    assert_eq!(t.invoke(WinCall::InformationEx, args, 0), 1);
    assert_eq!([0, 8, 16].map(|at| number(&t, at)), [12288, 8, 1]);
    assert_eq!(t.mem.read(OUT + 24, 1).unwrap(), &[0xcc]);

    let mut home = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    home.unlink_file(moved).unwrap();
    file.resize(&mut home, 5).unwrap();
    t.fs.create_file_path(moved, b"replacement").unwrap();
    assert_eq!(t.invoke(WinCall::InformationEx, args, 0), 1);
    assert_eq!([0, 8, 16].map(|at| number(&t, at)), [4096, 5, 1 << 32]);
    assert_eq!(t.invoke(WinCall::Read, [h, 400, 3, 500], 0), 1);
    assert_eq!(t.mem.read(400, 3).unwrap(), b"igi");
}

#[test]
fn backup_semantics_directory_has_a_separate_flag_and_attribute() {
    let mut t = Command::new();
    assert!(t.mem.write(128, b".\0"));
    assert!(t.mem.write(48, &0x0200_0000u64.to_le_bytes()));
    let h = t.invoke(WinCall::OpenA, [128, 0x80, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    assert_eq!(t.invoke(WinCall::InformationEx, [h, 1, OUT, 24], 0), 1);
    assert_eq!(number(&t, 16), 1 | (1 << 40));
    assert_eq!(t.invoke(WinCall::InformationEx, [h, 0, OUT, 40], 0), 1);
    assert_eq!(number(&t, 32), 0x10);
}

#[test]
fn only_basic_info_requires_a_current_read_attributes_grant() {
    for rights in [0, 1, 4, 0x100, 0x4000_0000] {
        let (mut t, h) = setup(rights);
        assert_eq!(t.invoke(WinCall::InformationEx, [h, 0, OUT, 40], 0), 0);
        assert_eq!(t.error(), 5);
        assert_eq!(t.invoke(WinCall::InformationEx, [h, 1, OUT, 24], 0), 1);
        assert_eq!(number(&t, 8), 8);
    }
    let (mut t, h) = setup(0x8000_0000);
    assert_eq!(t.invoke(WinCall::InformationEx, [h, 0, OUT, 40], 0), 1);
    t.fs.set_permissions_path(PATH, InodePermissions(0o200))
        .unwrap();
    assert_eq!(t.invoke(WinCall::InformationEx, [h, 0, OUT, 40], 0), 0);
    assert_eq!(t.error(), 5);
}

#[test]
fn invalid_class_length_pointer_and_closed_tokens_never_publish_partial_records() {
    let (mut t, h) = setup(0x80);
    assert!(t.mem.write(OUT, &[0xcc; 40]));
    assert!(t.mem.write(985, &[0xcc; 39]));
    for (class, at, capacity, error) in [
        (2, OUT, 40, 87),
        (u64::MAX, OUT, 40, 87),
        (0, OUT, 39, 24),
        (1, OUT, (1 << 32) + 23, 24),
        (0, 0, 40, 998),
        (1, u64::MAX, 24, 998),
        (0, 985, 40, 998),
        (1, 1001, 24, 998),
    ] {
        assert_eq!(
            t.invoke(WinCall::InformationEx, [h, class, at, capacity], 0),
            0
        );
        assert_eq!(t.error(), error);
    }
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    for token in [h, 0, 0x104, u64::MAX] {
        assert_eq!(t.invoke(WinCall::InformationEx, [token, 0, OUT, 40], 0), 0);
        assert_eq!(t.error(), 6);
    }
    assert_eq!(t.mem.read(OUT, 40).unwrap(), &[0xcc; 40]);
    assert_eq!(t.mem.read(985, 39).unwrap(), &[0xcc; 39]);
}
