use super::*;
use orbita_fs::{AccessRequest, AclEntry, FsError, InodePermissions};

const SOURCE: &str = "/home/user/docs/doc";
const TARGET: &str = "/home/user/docs/saved";

fn wide(name: &str) -> Vec<u8> {
    name.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn move_to(t: &mut Command, call: WinCall, from: &str, to: &str, flags: u64) -> u64 {
    for (at, name) in [(128, from), (256, to)] {
        let bytes = if matches!(call, WinCall::MoveW | WinCall::MoveExW) {
            wide(name)
        } else {
            let mut bytes = name.as_bytes().to_vec();
            bytes.push(0);
            bytes
        };
        assert!(t.mem.write(at, &bytes));
    }
    t.invoke(call, [128, 256, flags, 0], 0)
}

#[test]
fn wide_move_preserves_inode_acl_open_positions_and_final_names() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"abcdef").unwrap();
    let acl = [
        AclEntry::new(orbita_fs::ACL_USER_OBJ, 0, 6),
        AclEntry::new(orbita_fs::ACL_GROUP_OBJ, 0, 4),
        AclEntry::new(orbita_fs::ACL_OTHER, 0, 0),
    ];
    t.fs.set_acl_path(SOURCE, &acl).unwrap();
    let before = t.fs.stat_path(SOURCE).unwrap();
    let first = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    let other = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    assert_ne!(first, other);
    assert_eq!(t.invoke(WinCall::Read, [first, 512, 2, 400], 0), 1);
    assert_eq!(&t.mem.0[512..514], b"ab");
    // MoveFileW has no flags argument. Ignore the third register.
    assert_eq!(
        move_to(&mut t, WinCall::MoveW, "doc", r"C:\Сохранён.txt", u64::MAX),
        1
    );
    assert_eq!(t.fs.stat_path(SOURCE), Err(FsError::NotFound));
    let dest = "/home/user/Сохранён.txt";
    let moved = t.fs.stat_path(dest).unwrap();
    assert_eq!(moved.inode, before.inode);
    assert_eq!(moved.permissions, before.permissions);
    assert_eq!(
        t.fs.acl_path(dest).unwrap().as_deref(),
        Some(acl.as_slice())
    );
    let expected = wide(r"\\?\C:\Сохранён.txt");
    for (h, bytes) in [(first, b"cd"), (other, b"ab")] {
        assert_eq!(t.invoke(WinCall::Read, [h, 512, 2, 400], 0), 1);
        assert_eq!(&t.mem.0[512..514], bytes);
        assert_eq!(
            t.invoke(WinCall::FinalPathW, [h, 512, 128, 0], 0),
            (expected.len() / 2 - 1) as u64
        );
        assert_eq!(&t.mem.0[512..512 + expected.len()], &expected);
    }
}

#[test]
fn replace_is_explicit_and_preserves_both_files_until_other_tables_let_go() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"new").unwrap();
    t.fs.create_file_path(TARGET, b"old").unwrap();
    let inode = t.fs.stat_path(SOURCE).unwrap().inode;
    let assert_preserved = |t: &mut Command| {
        assert_eq!(t.fs.read_file_path(SOURCE).unwrap(), b"new");
        assert_eq!(t.fs.read_file_path(TARGET).unwrap(), b"old");
    };
    for call in [
        WinCall::MoveA,
        WinCall::MoveExA,
        WinCall::MoveW,
        WinCall::MoveExW,
    ] {
        assert_eq!(move_to(&mut t, call, "doc", "saved", 0), 0);
        assert_eq!(t.error(), 183);
        assert_preserved(&mut t);
    }
    for path in [SOURCE, TARGET] {
        let blocker = DesktopFiles::bind(&mut t.fs, 1000)
            .unwrap()
            .open_description(path, AccessRequest::READ, None, false, false, false)
            .unwrap()
            .deny_delete();
        assert_eq!(move_to(&mut t, WinCall::MoveExA, "doc", "saved", 1), 0);
        assert_eq!(t.error(), 32);
        assert_preserved(&mut t);
        drop(blocker);
    }
    t.fs.set_permissions_path(TARGET, InodePermissions(0o444))
        .unwrap();
    assert_eq!(move_to(&mut t, WinCall::MoveExA, "doc", "saved", 1), 0);
    assert_eq!(t.error(), 5);
    assert_preserved(&mut t);
    t.fs.set_permissions_path(TARGET, InodePermissions(0o644))
        .unwrap();
    assert_eq!(move_to(&mut t, WinCall::MoveExA, "doc", "saved", 1), 1);
    assert_eq!(t.fs.read_file_path(TARGET).unwrap(), b"new");
    assert_eq!(t.fs.stat_path(TARGET).unwrap().inode, inode);
    assert_eq!(t.fs.stat_path(SOURCE), Err(FsError::NotFound));
}

#[test]
fn detached_handle_cannot_acquire_a_reused_name_or_new_bytes() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"old").unwrap();
    t.fs.create_file_path(TARGET, b"new").unwrap();
    let old = t.invoke(WinCall::OpenA, [128, 0x8000_0000, 7, 0], 3);
    assert_ne!(old, u64::MAX);
    DesktopFiles::bind(&mut t.fs, 1000)
        .unwrap()
        .rename_posix(TARGET, SOURCE, true)
        .unwrap();
    assert_eq!(move_to(&mut t, WinCall::MoveA, "doc", "saved", 0), 1);
    assert_eq!(t.fs.read_file_path(TARGET).unwrap(), b"new");
    assert_eq!(t.invoke(WinCall::Read, [old, 512, 3, 400], 0), 1);
    assert_eq!(&t.mem.0[512..515], b"old");
    assert_eq!(t.invoke(WinCall::FinalPathW, [old, 512, 128, 0], 0), 0);
    assert_eq!(t.error(), 2);
}

#[test]
fn unsupported_flags_paths_and_invalid_user_memory_cannot_publish_data() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"draft").unwrap();
    t.fs.create_dir_all("/home/user/docs/folder").unwrap();
    t.fs.create_symlink_path("/home/user/docs/link", SOURCE)
        .unwrap();
    for flag in [2, 4, 8, 16, 32, 0x8000_0001] {
        assert_eq!(move_to(&mut t, WinCall::MoveExW, "doc", "saved", flag), 0);
        assert_eq!(t.error(), 87);
    }
    for (from, to) in [
        ("doc", "doc"),
        ("doc", "folder"),
        ("folder", "saved"),
        ("doc", r"..\..\escape"),
        ("doc", r"C:\.orbita-state"),
        ("doc", r"C:\.browser-engine"),
        ("doc", r"D:\saved"),
        ("doc", r"\\share\file"),
        ("doc", r"saved\"),
        ("doc", "saved:stream"),
        ("doc", "name."),
        ("doc", "NuL.txt"),
        ("doc", "Lpt2"),
        ("doc", "COM¹.dat"),
        ("doc", "link"),
        ("link", "saved"),
    ] {
        assert_eq!(
            move_to(&mut t, WinCall::MoveExA, from, to, 1),
            0,
            "{from} to {to}"
        );
    }
    assert!(t.mem.write(128, b"doc\0"));
    for (ptr, error) in [(0, 87), (1024, 998), (u64::MAX, 998)] {
        assert_eq!(t.invoke(WinCall::MoveExA, [128, ptr, 1, 0], 0), 0);
        assert_eq!(t.error(), error);
    }
    assert!(t.mem.write(128, &wide("doc")));
    assert!(t.mem.write(256, &[0, 0xd8, 0, 0]));
    assert_eq!(t.invoke(WinCall::MoveW, [128, 256, 0, 0], 0), 0);
    assert_eq!(t.error(), 1113);
    assert_eq!(t.fs.read_file_path(SOURCE).unwrap(), b"draft");
    assert_eq!(t.fs.stat_path(TARGET), Err(FsError::NotFound));
    assert!(
        t.fs.stat_path("/home/user/docs/folder")
            .unwrap()
            .is_directory()
    );
}

#[test]
fn parent_acl_and_both_file_owners_are_rechecked_for_every_rename() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"draft").unwrap();
    t.fs.create_file_path(TARGET, b"old").unwrap();
    let parent = "/home/user/docs";
    let acl = [
        AclEntry::new(orbita_fs::ACL_USER_OBJ, 0, 5),
        AclEntry::new(orbita_fs::ACL_GROUP_OBJ, 0, 0),
        AclEntry::new(orbita_fs::ACL_OTHER, 0, 0),
    ];
    t.fs.set_acl_path(parent, &acl).unwrap();
    assert_eq!(move_to(&mut t, WinCall::MoveExW, "doc", "saved", 1), 0);
    assert_eq!(t.error(), 5);
    t.fs.clear_acl_path(parent).unwrap();
    t.fs.set_permissions_path(parent, InodePermissions(0o755))
        .unwrap();
    for path in [SOURCE, TARGET] {
        t.fs.set_owner_path(path, 1001, 1001).unwrap();
        assert_eq!(move_to(&mut t, WinCall::MoveExW, "doc", "saved", 1), 0);
        assert_eq!(t.error(), 5);
        assert_eq!(t.fs.read_file_path(SOURCE).unwrap(), b"draft");
        assert_eq!(t.fs.read_file_path(TARGET).unwrap(), b"old");
        t.fs.set_owner_path(path, 1000, 1000).unwrap();
    }
    assert_eq!(move_to(&mut t, WinCall::MoveExW, "doc", "saved", 1), 1);
    assert_eq!(t.fs.read_file_path(TARGET).unwrap(), b"draft");
}

#[test]
fn wrong_login_forged_gate_and_reviewed_commands_have_no_move_authority() {
    let mut t = Command::new();
    t.fs.create_file_path(SOURCE, b"private").unwrap();
    t.mem.write(256, b"saved\0");
    let id =
        t.c.imports
            .iter()
            .position(|x| *x == WinCall::MoveA)
            .unwrap() as u64;
    let pc = gate_return(false, t.c.imports.len(), id).unwrap();
    let args = [128, 256, 0, 0];
    let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
    assert_eq!(
        t.c.windows_desktop(&mut t.mem, id, pc + 1, 0, args, &mut view),
        Action::Exit(126)
    );
    t.c.uid = 1001;
    assert_eq!(
        t.c.windows_desktop(&mut t.mem, id, pc, 0, args, &mut view),
        Action::Exit(126)
    );
    let (mut review, stack) = parameters();
    let task = crate::Task::new("hello.exe", b"review".to_vec(), &[]).unwrap();
    review.bind_windows(&stack, Some(&task)).unwrap();
    assert!(!review.desktop_call(id, pc, 128));
    assert_eq!(
        review.windows(&mut t.mem, id, pc, 0, args),
        Action::Resume(0)
    );
    assert_eq!(t.fs.read_file_path(SOURCE).unwrap(), b"private");
    assert_eq!(t.fs.stat_path(TARGET), Err(FsError::NotFound));
}
