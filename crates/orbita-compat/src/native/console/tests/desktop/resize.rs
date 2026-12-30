//! SetEndOfFile edits the current live description at its own cursor.
use super::*;
use orbita_fs::InodePermissions;

const PATH: &str = "/home/user/docs/doc";

fn setup(rights: u64) -> (Command, u64) {
    let mut t = Command::new();
    t.fs.create_file_path(PATH, b"sample").unwrap();
    let h = t.invoke(WinCall::OpenA, [128, rights, 7, 0], 3);
    assert_ne!(h, u64::MAX);
    (t, h)
}

fn position(t: &mut Command, h: u64) -> u64 {
    assert_eq!(t.invoke(WinCall::Seek, [h, 0, 320, 1], 0), 1);
    u64::from_le_bytes(t.mem.read(320, 8).unwrap().try_into().unwrap())
}

#[test]
fn set_end_preserves_cursors_and_zeroes_the_grown_suffix() {
    let (mut t, h) = setup(0xc000_0000);
    let reader = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    assert_ne!(reader, u64::MAX);
    assert_eq!(t.invoke(WinCall::Seek, [reader, 1, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Seek, [h, (-3i64) as u64, 0, 2], 0), 1);
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 1);
    assert_eq!(position(&mut t, h), 3);
    assert_eq!(position(&mut t, reader), 1);
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"sam");
    assert_eq!(t.invoke(WinCall::Seek, [h, 8193, 0, 0], 0), 1);
    assert_eq!(t.fs.stat_path(PATH).unwrap().size_bytes, 3);
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 1);
    assert_eq!(position(&mut t, h), 8193);
    let bytes = t.fs.read_file_path(PATH).unwrap();
    assert_eq!(bytes.len(), 8193);
    assert_eq!(&bytes[..3], b"sam");
    assert!(bytes[3..].iter().all(|&x| x == 0));
    t.mem.write(256, &[0xff; 6]);
    assert_eq!(t.invoke(WinCall::Read, [reader, 256, 6, 300], 0), 1);
    assert_eq!(&t.mem.0[256..262], b"am\0\0\0\0");
    assert_eq!(t.invoke(WinCall::Seek, [h, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 1);
    assert_eq!(t.fs.stat_path(PATH).unwrap().blocks, 0);
    assert_eq!(position(&mut t, reader), 7);
}

#[test]
fn quota_failure_does_not_move_the_cursor_or_change_the_file() {
    let (mut t, h) = setup(2);
    let before = t.fs.stat_path(PATH).unwrap();
    for at in [1 << 32, i64::MAX as u64] {
        assert_eq!(t.invoke(WinCall::Seek, [h, at, 0, 0], 0), 1);
        assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 0);
        assert_eq!(t.error(), 112);
        assert_eq!(position(&mut t, h), at);
        assert_eq!(t.fs.stat_path(PATH).unwrap(), before);
        assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"sample");
    }
}

#[test]
fn attribute_append_read_only_and_revoked_handles_cannot_truncate() {
    for rights in [0, 1, 4, 0x80, 0x100, 0x104, 0x8000_0000] {
        let (mut t, h) = setup(rights);
        assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 0);
        assert_eq!(t.error(), 5);
        assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"sample");
    }
    let (mut t, h) = setup(0x4000_0000);
    t.fs.set_permissions_path(PATH, InodePermissions(0o400))
        .unwrap();
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 0);
    assert_eq!(t.error(), 5);
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"sample");
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    for invalid in [h, 0x104, u64::MAX] {
        assert_eq!(t.invoke(WinCall::SetEndOfFile, [invalid, 0, 0, 0], 0), 0);
        assert_eq!(t.error(), 6);
    }
}

#[test]
fn resize_after_unlink_leaves_the_replacement_untouched() {
    let (mut t, h) = setup(0xc000_0000);
    let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    view.unlink_file(PATH).unwrap();
    t.fs.create_file_path(PATH, b"replacement").unwrap();
    assert_eq!(t.invoke(WinCall::Seek, [h, 2, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::SetEndOfFile, [h, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Seek, [h, 0, 0, 0], 0), 1);
    assert_eq!(t.invoke(WinCall::Read, [h, 256, 6, 300], 0), 1);
    assert_eq!(t.mem.read(300, 4).unwrap(), &2u32.to_le_bytes());
    assert_eq!(t.mem.read(256, 2).unwrap(), b"sa");
    assert_eq!(t.fs.read_file_path(PATH).unwrap(), b"replacement");
}
