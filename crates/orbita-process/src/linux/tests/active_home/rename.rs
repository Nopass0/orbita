use super::*;
use orbita_fs::{FsError, InodePermissions};

const CWD: u64 = -100i64 as u64;
const BUSY: u64 = -16i64 as u64;
const DENIED: u64 = -13i64 as u64;
const DRAFT: &str = "/home/user/work/draft";
const FINAL: &str = "/home/user/work/final";

fn pair() -> Command {
    let mut t = Command::new();
    t.fs.create_file_path(DRAFT, b"new").unwrap();
    t.fs.create_file_path(FINAL, b"old").unwrap();
    t.mem.write(20, b"draft\0");
    t.mem.write(40, b"final\0");
    t.mem.write(60, b".\0");
    t.mem.write(80, b"!\0");
    t
}

fn renameat2(t: &mut Command, flags: u64) -> u64 {
    assert!(t.linux.desktop_call(316, CWD));
    let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    t.linux
        .desktop_syscall(&mut t.mem, 316, [CWD, 20, CWD, 40, flags, 0], &mut view)
        .unwrap()
}

#[test]
fn rename_preserves_both_the_live_source_and_the_unlinked_old_target() {
    let mut t = pair();
    let previous = t.fs.file_version(FINAL).unwrap();
    let dir = t.run(2, [60, 0x10000, 0, 0]);
    let source = t.run(2, [20, 2, 0, 0]);
    let target = t.run(2, [40, 0, 0, 0]);
    let duplicate = t.run(32, [target, 0, 0, 0]);
    assert!(duplicate > target && duplicate < 1024);
    let old = t.fs.stat_path(FINAL).unwrap().inode;
    assert_eq!(renameat2(&mut t, 1), -17i64 as u64);
    assert_eq!(t.run(264, [dir, 20, dir, 40]), 0);
    assert_eq!(t.run(3, [target, 0, 0, 0]), 0);
    assert_eq!(t.run(5, [duplicate, 200, 0, 0]), 0);
    assert_eq!(&t.mem.0[208..216], &old.0.to_le_bytes());
    assert_eq!(&t.mem.0[216..224], &0u64.to_le_bytes());
    assert_eq!(t.run(17, [duplicate, 90, 3, 0]), 3);
    assert_eq!(&t.mem.0[90..93], b"old");
    assert_eq!(t.run(3, [duplicate, 0, 0, 0]), 0);
    assert_eq!(t.run(5, [source, 200, 0, 0]), 0);
    assert_eq!(&t.mem.0[216..224], &1u64.to_le_bytes());
    assert_eq!(t.run(18, [source, 80, 1, 3]), 1);
    assert_eq!(t.fs.stat_path(DRAFT), Err(FsError::NotFound));
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"new!");
    assert_eq!(previous.as_slice(), b"old");
    assert_eq!(t.run(3, [source, 0, 0, 0]), 0);
    assert_eq!(t.run(87, [40, 0, 0, 0]), 0);
}

#[test]
fn flags_and_denied_targets_do_not_partially_publish() {
    let mut t = pair();
    assert_eq!(renameat2(&mut t, 1), -17i64 as u64);
    assert_eq!(renameat2(&mut t, 2), INVALID);
    t.fs.set_permissions_path(FINAL, InodePermissions(0o444))
        .unwrap();
    assert_eq!(t.run(82, [20, 40, 0, 0]), DENIED);
    t.fs.set_permissions_path(FINAL, InodePermissions(0o644))
        .unwrap();
    for (raw, errno) in [
        (b"/tmp/out\0" as &[u8], -18i64 as u64),
        (b"/home/user/.orbita-settings\0", DENIED),
        (b"../../work/out\0", DENIED),
        (b"final/.\0", INVALID),
        (b"final/..\0", INVALID),
        (b"\0", -2i64 as u64),
    ] {
        t.mem.write(100, raw);
        assert_eq!(t.run(82, [20, 100, 0, 0]), errno);
    }
    assert_eq!(t.fs.read_file_path(DRAFT).unwrap(), b"new");
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"old");
    assert_eq!(renameat2(&mut t, 0), 0);
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"new");
    assert_eq!(t.run(82, [40, 20, 0, 0]), 0);
    assert_eq!(renameat2(&mut t, 1), 0);
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"new");
}

#[test]
fn independent_commands_keep_the_replaced_inode_through_the_last_descriptor() {
    let mut first = pair();
    let fd = first.run(2, [40, 2, 0, 0]);
    let duplicate = first.run(32, [fd, 0, 0, 0]);
    let mut other = Linux::<u32>::new(19, b"/bin/editor", b"/home/user/work");
    other
        .mount_desktop(alloc::sync::Arc::new(b"image".to_vec()), 1000, 1000)
        .unwrap();
    let mut rename = |caller: &mut Command| {
        let mut view = DesktopFiles::bind(&mut caller.fs, 1000).unwrap();
        other.desktop_syscall(&mut caller.mem, 82, [20, 40, 0, 0, 0, 0], &mut view)
    };
    assert_eq!(rename(&mut first), Some(0));
    assert_eq!(first.run(3, [fd, 0, 0, 0]), 0);
    assert_eq!(first.run(17, [duplicate, 90, 3, 0]), 3);
    assert_eq!(&first.mem.0[90..93], b"old");
    assert_eq!(first.run(18, [duplicate, 80, 1, 3]), 1);
    assert_eq!(first.run(17, [duplicate, 90, 4, 0]), 4);
    assert_eq!(&first.mem.0[90..94], b"old!");
    assert_eq!(first.run(5, [duplicate, 200, 0, 0]), 0);
    assert_eq!(&first.mem.0[216..224], &0u64.to_le_bytes());
    assert_eq!(first.run(3, [duplicate, 0, 0, 0]), 0);
    assert_eq!(first.fs.read_file_path(FINAL).unwrap(), b"new");
    assert_eq!(first.fs.stat_path(DRAFT), Err(FsError::NotFound));
}

#[test]
fn a_moved_base_or_invalid_fd_cannot_redirect_relative_renames() {
    let mut t = pair();
    t.fs.create_dir_all("/home/user/work/d").unwrap();
    t.mem.write(60, b"d\0");
    let dir = t.run(2, [60, 0x10000, 0, 0]);
    t.fs.rename_path("/home/user/work/d", "/home/user/work/y")
        .unwrap();
    t.fs.create_dir_all("/home/user/work/d").unwrap();
    assert!((t.run(264, [CWD, 20, dir, 40]) as i64) < 0);
    assert_eq!(t.run(264, [CWD, 20, 99999, 40]), -9i64 as u64);
    assert_eq!(t.fs.read_file_path(DRAFT).unwrap(), b"new");
    assert_eq!(
        t.fs.stat_path("/home/user/work/d/final"),
        Err(FsError::NotFound)
    );
    t.mem.write(60, b"/home/user/work\0");
    assert_eq!(t.run(84, [60, 0, 0, 0]), BUSY);
}

#[test]
fn unlink_preserves_the_open_inode_and_never_redirects_mode_or_io_to_its_old_name() {
    let mut t = pair();
    let fd = t.run(2, [40, 2, 0, 0]);
    let duplicate = t.run(32, [fd, 0, 0, 0]);
    let previous = t.fs.stat_path(FINAL).unwrap();
    assert_eq!(t.run(87, [40, 0, 0, 0]), 0);
    assert_eq!(t.run(87, [40, 0, 0, 0]), -2i64 as u64);
    assert_eq!(t.run(2, [40, 0, 0, 0]), -2i64 as u64);
    assert_eq!(t.run(3, [fd, 0, 0, 0]), 0);
    let fresh = t.run(2, [40, 0xc2, 0o600, 0]);
    assert!((3..1024).contains(&fresh));
    assert_eq!(t.run(5, [duplicate, 200, 0, 0]), 0);
    assert_eq!(&t.mem.0[208..216], &previous.inode.0.to_le_bytes());
    assert_eq!(&t.mem.0[216..224], &0u64.to_le_bytes());
    assert_eq!(t.run(8, [duplicate, 0, 2, 0]), 3);
    assert_eq!(t.run(1, [duplicate, 80, 1, 0]), 1);
    assert_eq!(t.run(77, [duplicate, 6, 0, 0]), 0);
    assert_eq!(t.run(74, [duplicate, 0, 0, 0]), 0);
    assert_eq!(t.run(75, [duplicate, 0, 0, 0]), 0);
    assert_eq!(t.run(91, [duplicate, 0o400, 0, 0]), 0);
    assert_eq!(t.run(91, [duplicate, 0o4755, 0, 0]), DENIED);
    assert_eq!(t.run(17, [duplicate, 90, 10, 0]), 6);
    assert_eq!(&t.mem.0[90..96], b"old!\0\0");
    assert_eq!(t.run(262, [duplicate, 100, 200, 0x1000]), 0);
    assert_eq!(&t.mem.0[216..224], &0u64.to_le_bytes());
    assert_eq!(&t.mem.0[224..228], &0o100400u32.to_le_bytes());
    assert_eq!(t.run(5, [fresh, 200, 0, 0]), 0);
    assert_eq!(&t.mem.0[216..224], &1u64.to_le_bytes());
    assert_eq!(&t.mem.0[224..228], &0o100600u32.to_le_bytes());
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"");
    assert_ne!(t.fs.stat_path(FINAL).unwrap().inode, previous.inode);
    assert_eq!(t.run(3, [duplicate, 0, 0, 0]), 0);
    assert_eq!(t.run(3, [fresh, 0, 0, 0]), 0);
}

#[test]
fn sharing_denial_blocks_posix_rename_and_unlink_in_an_independent_command() {
    let mut t = pair();
    let veto = DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .open_description(
            FINAL,
            orbita_fs::AccessRequest::READ,
            None,
            false,
            false,
            false,
        )
        .unwrap()
        .deny_delete();
    assert_eq!(renameat2(&mut t, 0), BUSY);
    assert_eq!(t.run(87, [40, 0, 0, 0]), BUSY);
    assert_eq!(t.run(82, [40, 20, 0, 0]), BUSY);
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"old");
    drop(veto);
    assert_eq!(renameat2(&mut t, 0), 0);
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"new");
}

#[test]
fn proc_self_fd_requires_a_live_native_source_and_preserves_original_permissions() {
    let mut t = pair();
    let fd = t.run(2, [40, 2, 0, 0]);
    let read = t.run(2, [40, 0, 0, 0]);
    let only = t.run(2, [40, 0x20_0000, 0, 0]);
    let dir = t.run(2, [60, 65536, 0, 0]);
    let inode = t.fs.stat_path(FINAL).unwrap().inode.0;
    let path = |t: &mut Command, n| {
        t.mem
            .write(128, alloc::format!("/proc/self/fd/{n}\0").as_bytes());
    };
    path(&mut t, dir);
    assert_eq!(t.run(2, [128, 0, 0, 0]), DENIED);
    path(&mut t, only);
    assert_eq!(t.run(2, [128, 0, 0, 0]), DENIED);
    path(&mut t, read);
    assert_eq!(t.run(2, [128, 2, 0, 0]), DENIED);
    path(&mut t, fd);
    assert_eq!(t.run(2, [128, 0x20000, 0, 0]), -40i64 as u64);
    assert_eq!(t.run(2, [128, 0x201, 0, 0]), DENIED);
    assert_eq!(t.run(89, [128, 300, 3, 0]), 3);
    assert_eq!(&t.mem.0[300..303], b"/ho");
    assert_eq!(t.run(8, [fd, 2, 0, 0]), 2);
    assert_eq!(t.run(82, [20, 40, 0, 0]), 0);
    let expected = alloc::format!("{FINAL} (deleted)");
    assert_eq!(t.run(267, [CWD, 128, 300, 64]), expected.len() as u64);
    assert_eq!(&t.mem.0[300..300 + expected.len()], expected.as_bytes());
    assert_eq!(t.run(4, [128, 200, 0, 0]), 0);
    assert_eq!(&t.mem.0[208..216], &inode.to_le_bytes());
    assert_eq!(&t.mem.0[216..224], &0u64.to_le_bytes());
    assert_eq!(t.run(91, [fd, 0o400, 0, 0]), 0);
    assert_eq!(t.run(257, [CWD, 128, 1, 0]), DENIED);
    let again = t.run(257, [CWD, 128, 0x80000, 0]);
    assert!((3..256).contains(&again));
    assert_eq!(t.run(0, [again, 300, 3, 0]), 3);
    assert_eq!(&t.mem.0[300..303], b"old");
    assert_eq!(t.run(8, [fd, 0, 1, 0]), 2);
    assert_eq!(t.run(18, [fd, 80, 1, 3]), 1);
    assert_eq!(t.run(0, [again, 300, 3, 0]), 1);
    assert_eq!(&t.mem.0[300..301], b"!");
    assert_eq!(t.run(3, [fd, 0, 0, 0]), 0);
    assert_eq!(t.run(2, [128, 0, 0, 0]), -2i64 as u64);
    assert_eq!(t.run(89, [128, 300, 64, 0]), -2i64 as u64);
    assert_eq!(t.fs.read_file_path(FINAL).unwrap(), b"new");
    for name in ["+4", "04", "../4", "4/", "4/x", "18446744073709551616"] {
        t.mem
            .write(128, alloc::format!("/proc/self/fd/{name}\0").as_bytes());
        assert_eq!(t.run(2, [128, 0, 0, 0]), -2i64 as u64);
    }
}

#[test]
fn proc_self_fd_zero_only_follows_a_replaced_live_file() {
    let mut t = pair();
    let missing = -2i64 as u64;
    t.mem.write(128, b"/proc/self/fd/0\0");
    t.mem.write(160, b"/proc/self/fd/00\0");
    assert_eq!(t.run(2, [128, 0, 0, 0]), missing);
    let read = t.run(2, [40, 0, 0, 0]);
    assert_eq!(t.run(33, [read, 0, 0, 0]), 0);
    assert_eq!(t.run(3, [read, 0, 0, 0]), 0);
    assert_eq!(t.run(2, [160, 0, 0, 0]), missing);
    assert_eq!(t.run(2, [128, 2, 0, 0]), DENIED);
    let again = t.run(2, [128, 0, 0, 0]);
    assert_eq!(again, read);
    assert_eq!(t.run(3, [0, 0, 0, 0]), 0);
    assert_eq!(t.run(2, [128, 0, 0, 0]), missing);
    assert_eq!(t.run(0, [again, 300, 3, 0]), 3);
    assert_eq!(&t.mem.0[300..303], b"old");
}
