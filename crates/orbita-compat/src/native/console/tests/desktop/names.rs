use super::*;
use WinCall::{
    CreateDirectoryA as MkA, CreateDirectoryW as MkW, DeleteFileA as DelA, DeleteFileW as DelW,
    RemoveDirectoryA as RmA, RemoveDirectoryW as RmW,
};
use orbita_fs::{AccessRequest, AclEntry, FsError, InodePermissions};

const DIR: &str = "/home/user/docs";
const FILE: &str = "/home/user/docs/doc";
const SUB: &str = "/home/user/docs/sub";

fn change(t: &mut Command, call: WinCall, path: &str, error: u64) {
    let bytes: Vec<u8> = match call {
        MkW | RmW | DelW => path
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
        _ => path.bytes().chain([0]).collect(),
    };
    assert!(t.mem.write(128, &bytes));
    // DeleteFile and RemoveDirectory have no second argument.
    let second = if matches!(call, MkA | MkW) {
        0
    } else {
        u64::MAX
    };
    assert_eq!(
        t.invoke(call, [128, second, 0, 0], 0),
        u64::from(error == 0),
        "{call:?} {path:?}"
    );
    if error != 0 {
        assert_eq!(t.error(), error, "{call:?} {path:?}");
    }
}

#[test]
fn narrow_and_wide_names_share_the_live_tree_and_do_not_create_parents() {
    let mut t = Command::new();
    let path = "/home/user/docs/Тест/📂";
    change(&mut t, MkA, r"Тест\📂", 3);
    assert_eq!(
        t.fs.stat_path("/home/user/docs/Тест"),
        Err(FsError::NotFound)
    );
    change(&mut t, MkA, "Тест", 0);
    change(&mut t, MkW, r"C:\docs\Тест\📂", 0);
    let dir = t.fs.stat_path(path).unwrap();
    assert!(dir.is_directory());
    assert_eq!(dir.uid, 1000);
    assert_eq!(dir.permissions.0, 0o755);
    change(&mut t, MkA, "./Тест/📂", 183);
    change(&mut t, RmA, "Тест", 145);
    assert_eq!(t.fs.stat_path(path).unwrap(), dir);
    change(&mut t, RmA, "Тест/📂/", 0);
    change(&mut t, RmW, r"C:\docs\Тест", 0);
    change(&mut t, RmA, "Тест", 3);
    assert_eq!(t.fs.stat_path(path), Err(FsError::NotFound));
}

#[test]
fn delete_requires_a_regular_closed_file_and_preserves_open_data() {
    let mut t = Command::new();
    change(&mut t, MkW, "sub", 0);
    change(&mut t, DelA, "sub", 5);
    assert!(t.mem.write(128, b"sub\\x\0"));
    let h = t.invoke(WinCall::OpenA, [128, 0xc000_0000, 7, 0], 1);
    assert_ne!(h, u64::MAX);
    t.mem.write(420, b"data");
    assert_eq!(t.invoke(WinCall::Write, [h, 420, 4, 460], 0), 1);
    let file = "/home/user/docs/sub/x";
    let inode = t.fs.stat_path(file).unwrap().inode;
    change(&mut t, DelW, r"sub\x", 32);
    change(&mut t, RmW, "sub", 145);
    change(&mut t, RmA, "sub/x", 267);
    change(&mut t, MkW, "sub/x", 183);
    assert_eq!(t.invoke(WinCall::Close, [h, 0, 0, 0], 0), 1);
    change(&mut t, DelA, "sub/x/", 3);
    assert_eq!(t.fs.read_file_path(file).unwrap(), b"data");
    change(&mut t, DelW, r"C:\docs\sub\x", 0);
    assert_eq!(t.fs.stat_path(file), Err(FsError::NotFound));
    change(&mut t, DelA, "sub/x", 2);
    t.fs.create_file_path(file, b"new").unwrap();
    assert_ne!(t.fs.stat_path(file).unwrap().inode, inode);
    change(&mut t, DelA, "sub/x", 0);
    change(&mut t, RmW, "sub", 0);
    change(&mut t, DelW, r"sub\x", 3);
}

#[test]
fn external_file_and_directory_leases_block_removal_until_final_close() {
    let mut t = Command::new();
    t.fs.create_file_path(FILE, b"held").unwrap();
    t.fs.create_dir_all(SUB).unwrap();
    for (path, name, call, dir) in [(FILE, "doc", DelA, false), (SUB, "sub", RmW, true)] {
        let open = DesktopFiles::bind(&mut t.fs, 1000)
            .unwrap()
            .open_description(path, AccessRequest::READ, None, false, false, dir)
            .unwrap();
        let before = t.fs.stat_path(path).unwrap();
        change(&mut t, call, name, 32);
        assert_eq!(t.fs.stat_path(path).unwrap(), before);
        drop(open);
        change(&mut t, call, name, 0);
        assert_eq!(t.fs.stat_path(path), Err(FsError::NotFound));
    }
}

#[test]
fn root_current_directory_and_resolved_aliases_cannot_be_removed() {
    let mut t = Command::new();
    change(&mut t, MkW, r"C:\", 183);
    change(&mut t, RmW, r"C:\", 5);
    change(&mut t, DelA, "..", 5);
    change(&mut t, RmA, ".", 16);
    change(&mut t, RmW, r"C:\docs", 16);
    change(&mut t, MkA, "sub", 0);
    change(&mut t, RmA, "sub/..", 16);
    assert!(t.fs.stat_path(DIR).unwrap().is_directory());
    assert!(t.fs.stat_path(SUB).unwrap().is_directory());
}

#[test]
fn invalid_paths_and_links_do_not_escape_the_live_volume() {
    let mut t = Command::new();
    t.fs.create_file_path(FILE, b"private").unwrap();
    t.fs.create_symlink_path("/home/user/docs/link", FILE)
        .unwrap();
    t.fs.create_symlink_path("/home/user/docs/back", DIR)
        .unwrap();
    for call in [MkA, RmW, DelA] {
        for name in [r"..\..\doc", r"C:\.orbita-state", r"C:\.browser-engine"] {
            change(&mut t, call, name, 5);
        }
        for name in [
            "",
            r"D:\doc",
            r"\\share\doc",
            "doc:stream",
            "doc.",
            "a?b",
            "doc ",
            "COM².txt",
            "sub/NUL",
        ] {
            change(&mut t, call, name, 123);
        }
        change(&mut t, call, "back/doc", 5);
    }
    change(&mut t, DelW, "link", 5);
    change(&mut t, RmA, "back", 5);
    assert_eq!(t.fs.read_file_path(FILE).unwrap(), b"private");
}

#[test]
fn parent_acl_ownership_and_read_only_files_are_rechecked_before_mutation() {
    let mut t = Command::new();
    t.fs.create_file_path(FILE, b"private").unwrap();
    t.fs.create_dir_all(SUB).unwrap();
    let acl = [
        AclEntry::new(orbita_fs::ACL_USER_OBJ, 0, 5),
        AclEntry::new(orbita_fs::ACL_GROUP_OBJ, 0, 0),
        AclEntry::new(orbita_fs::ACL_OTHER, 0, 0),
    ];
    t.fs.set_acl_path(DIR, &acl).unwrap();
    for (call, name) in [(MkW, "new"), (RmW, "sub"), (DelA, "doc")] {
        change(&mut t, call, name, 5);
    }
    t.fs.clear_acl_path(DIR).unwrap();
    t.fs.set_permissions_path(DIR, InodePermissions(0o755))
        .unwrap();
    for (path, name, call) in [(FILE, "doc", DelW), (SUB, "sub", RmA)] {
        t.fs.set_permissions_path(path, InodePermissions(0o777))
            .unwrap();
        t.fs.set_owner_path(path, 1001, 1001).unwrap();
        change(&mut t, call, name, 5);
        t.fs.set_owner_path(path, 1000, 1000).unwrap();
    }
    t.fs.set_permissions_path(FILE, InodePermissions(0o444))
        .unwrap();
    change(&mut t, DelW, "doc", 5);
    assert_eq!(t.fs.read_file_path(FILE).unwrap(), b"private");
    assert_eq!(
        t.fs.stat_path("/home/user/docs/new"),
        Err(FsError::NotFound)
    );
    change(&mut t, RmA, "sub", 0);
}

#[test]
fn bad_pointers_text_and_unsupported_directory_attributes_fail_before_changes() {
    let mut t = Command::new();
    t.fs.create_file_path(FILE, b"private").unwrap();
    for call in [MkA, MkW, RmA, RmW, DelA, DelW] {
        for (ptr, error) in [(0, 87), (1024, 998), (u64::MAX, 998)] {
            assert_eq!(t.invoke(call, [ptr, 0, 0, 0], 0), 0);
            assert_eq!(t.error(), error);
        }
        let bytes: &[u8] = if matches!(call, MkW | RmW | DelW) {
            &[0, 0xd8, 0, 0]
        } else {
            &[0xff, 0]
        };
        t.mem.write(128, bytes);
        assert_eq!(t.invoke(call, [128, 0, 0, 0], 0), 0);
        assert_eq!(t.error(), 1113);
    }
    for (call, bytes) in [
        (MkA, b"sub\0".as_slice()),
        (MkW, b"s\0u\0b\0\0\0".as_slice()),
    ] {
        t.mem.write(128, bytes);
        assert_eq!(t.invoke(call, [128, 512, 0, 0], 0), 0);
        assert_eq!(t.error(), 87);
    }
    assert_eq!(t.fs.stat_path(SUB), Err(FsError::NotFound));
    assert_eq!(t.fs.read_file_path(FILE).unwrap(), b"private");
}

#[test]
fn forged_gates_stale_logins_and_reviewed_documents_cannot_modify_live_names() {
    let mut t = Command::new();
    t.fs.create_file_path(FILE, b"private").unwrap();
    let (mut review, stack) = parameters();
    let task = crate::Task::new("hello.exe", b"review".to_vec(), &[]).unwrap();
    review.bind_windows(&stack, Some(&task)).unwrap();
    for call in [MkA, MkW, RmA, RmW, DelA, DelW] {
        let id = t.c.imports.iter().position(|x| *x == call).unwrap() as u64;
        let pc = gate_return(false, t.c.imports.len(), id).unwrap();
        let args = [128, 0, 0, 0];
        let mut view = DesktopFiles::bind(&mut t.fs, 1000).unwrap();
        t.c.uid = 1000;
        assert_eq!(
            t.c.windows_desktop(&mut t.mem, id, pc + 1, 0, args, &mut view),
            Action::Exit(126)
        );
        t.c.uid = 1001;
        assert_eq!(
            t.c.windows_desktop(&mut t.mem, id, pc, 0, args, &mut view),
            Action::Exit(126)
        );
        assert!(!review.desktop_call(id, pc, 128));
        assert_eq!(
            review.windows(&mut t.mem, id, pc, 0, args),
            Action::Resume(0)
        );
    }
    assert_eq!(t.fs.read_file_path(FILE).unwrap(), b"private");
}
