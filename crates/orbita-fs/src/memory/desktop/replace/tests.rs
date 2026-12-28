use super::super::tests::workspace;
use super::*;
use crate::{AccessRequest as A, BlockDeviceError, FileSource, VolumeInspector};

const DRAFT: &str = "/home/user/draft";
const FINAL: &str = "/home/user/seed";
const SUB: &str = "/home/user/sub";
const OTHER: &str = "/home/user/sub/other";

fn pair() -> MemoryVolume {
    let mut fs = workspace();
    fs.create_file_path(DRAFT, b"new").unwrap();
    fs
}

fn acl(owner: u8) -> [AclEntry; 3] {
    [
        AclEntry::new(crate::ACL_USER_OBJ, 0, owner),
        AclEntry::new(crate::ACL_GROUP_OBJ, 0, 0),
        AclEntry::new(crate::ACL_OTHER, 0, 0),
    ]
}

fn check_rejected(fs: &mut MemoryVolume, old: &str, new: &str, error: FsError) {
    let before = fs.mirror_stamp();
    let source = fs.stat_path_nofollow(old);
    let target = fs.stat_path_nofollow(new);
    let mut view = DesktopFiles::bind(fs, 1000).unwrap();
    assert_eq!(view.rename_file(old, new, true, |_| false), Err(error));
    assert_eq!(fs.mirror_stamp(), before);
    assert_eq!(fs.stat_path_nofollow(old), source);
    assert_eq!(fs.stat_path_nofollow(new), target);
}

#[test]
fn replacing_a_name_preserves_source_acl_open_inode_and_old_snapshots() {
    let mut fs = pair();
    fs.set_permissions_path(DRAFT, InodePermissions(0o600))
        .unwrap();
    fs.set_acl_path(DRAFT, &acl(6)).unwrap();
    let previous = fs.file_version(FINAL).unwrap();
    let draft = fs.file_version(DRAFT).unwrap();
    let retired = fs.stat_path(FINAL).unwrap().inode;
    let before = fs.space_stats().free_blocks;
    let revision = fs.revision;
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let source = view
        .open(DRAFT, A::READ_WRITE, None, false, false, false)
        .unwrap();
    let original = view.stat(source).unwrap().inode;
    view.rename_file(DRAFT, FINAL, true, |id| {
        assert_eq!(id, retired);
        id == original
    })
    .unwrap();
    let target = view.lookup(FINAL, A::READ_WRITE).unwrap();
    assert_eq!(target.inode, original);
    assert_eq!(target.generation, revision + 1);
    assert_eq!(target.permissions, InodePermissions(0o600));
    assert_eq!(view.lookup(DRAFT, A::NONE), Err(FsError::NotFound));
    assert!(Arc::ptr_eq(&view.version(source).unwrap(), &draft));
    assert_eq!(view.fs.revision, revision + 1);
    assert_eq!(view.write(source, None, b"!").unwrap(), 4);
    assert_eq!(fs.acl_path(FINAL).unwrap(), Some(acl(6).to_vec()));
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"new!");
    assert_eq!(fs.space_stats().free_blocks, before + 1);
    assert_eq!(previous.as_slice(), b"from-shell");
    assert_eq!(draft.as_slice(), b"new");
}

#[test]
fn existing_rename_stays_exclusive_and_an_absent_target_can_be_created() {
    let mut fs = pair();
    assert_eq!(fs.rename_path(DRAFT, FINAL), Err(FsError::AlreadyExists));
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.rename(DRAFT, FINAL), Err(FsError::AlreadyExists));
    for path in [DRAFT, FINAL] {
        assert_eq!(
            view.rename_file(DRAFT, path, false, |_| panic!()),
            Err(FsError::AlreadyExists)
        );
    }
    view.rename_file(DRAFT, DRAFT, true, |_| panic!()).unwrap();
    view.rename_file(DRAFT, OTHER, false, |_| panic!()).unwrap();
    let sub = view.lookup(SUB, A::NONE).unwrap().inode;
    let from = view.lookup(FINAL, A::NONE).unwrap().inode;
    view.rename_file(FINAL, OTHER, true, |_| false).unwrap();
    assert_eq!(view.lookup(OTHER, A::NONE).unwrap().inode, from);
    assert_eq!(fs.node(from).unwrap().parent, Some(sub));
    assert_eq!(fs.read_file_path(OTHER).unwrap(), b"from-shell");
    assert_eq!(fs.stat_path(FINAL), Err(FsError::NotFound));
}

#[test]
fn neither_failure_nor_an_occupied_target_changes_either_file() {
    struct Broken;
    const IO: FsError = FsError::Device(BlockDeviceError::IoError);
    impl FileSource for Broken {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            Err(IO)
        }
    }
    let mut fs = pair();
    fs.install_source(DRAFT, 3, Arc::new(Broken)).unwrap();
    let before = fs.mirror_stamp();
    let id = fs.stat_path(FINAL).unwrap().inode;
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        view.rename_file(DRAFT, FINAL, true, |inode| inode == id),
        Err(FsError::Busy)
    );
    assert_eq!(fs.mirror_stamp(), before);
    check_rejected(&mut fs, DRAFT, FINAL, IO);
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"from-shell");
    assert_eq!(fs.read_file_path(DRAFT), Err(IO));
}

#[test]
fn replacement_obeys_acl_mode_owner_parent_and_alias_boundaries() {
    let mut fs = pair();
    use FsError::PermissionDenied as Denied;
    fs.set_acl_path(FINAL, &acl(4)).unwrap();
    check_rejected(&mut fs, DRAFT, FINAL, Denied);
    fs.clear_acl_path(FINAL).unwrap();
    fs.set_permissions_path(FINAL, InodePermissions(0o444))
        .unwrap();
    check_rejected(&mut fs, DRAFT, FINAL, Denied);
    fs.set_permissions_path(FINAL, InodePermissions(0o666))
        .unwrap();
    fs.set_owner_path(FINAL, 5000, 5000).unwrap();
    check_rejected(&mut fs, DRAFT, FINAL, Denied);
    check_rejected(&mut fs, FINAL, DRAFT, Denied);
    fs.create_file_path(OTHER, b"other").unwrap();
    fs.set_permissions_path(SUB, InodePermissions(0o555))
        .unwrap();
    check_rejected(&mut fs, DRAFT, OTHER, Denied);
    check_rejected(&mut fs, OTHER, DRAFT, Denied);
    check_rejected(&mut fs, DRAFT, SUB, FsError::IsDirectory);
    check_rejected(&mut fs, SUB, DRAFT, FsError::IsDirectory);
    fs.create_hard_link_path("/etc/shared", "/home/user/link")
        .unwrap();
    fs.create_symlink_path("/home/user/sym", "/etc/shared")
        .unwrap();
    fs.create_file_path("/home/user/.orbita-profile", b"private")
        .unwrap();
    for path in [
        "/home/user/link",
        "/home/user/sym",
        "/home/user/.orbita-profile",
        "/etc/shared",
    ] {
        check_rejected(&mut fs, DRAFT, path, Denied);
        check_rejected(&mut fs, path, DRAFT, Denied);
    }
    assert_eq!(fs.read_file_path(DRAFT).unwrap(), b"new");
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"from-shell");
    assert_eq!(fs.read_file_path("/etc/shared").unwrap(), b"outside");
}

#[test]
fn copying_an_unleased_handle_cannot_redirect_writes_after_replacement() {
    let mut fs = pair();
    let mut first = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let open = first
        .open(FINAL, A::READ_WRITE, None, false, false, false)
        .unwrap();
    let snapshot = first.version(open).unwrap();
    let id = first.stat(open).unwrap().inode;
    let mut second = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        second.rename_file(DRAFT, FINAL, true, |inode| inode == id),
        Err(FsError::Busy)
    );
    // Only open_description retains a lease. A copied synchronous
    // handle cannot prevent replacement or redirect writes to a new inode.
    second.rename_file(DRAFT, FINAL, true, |_| false).unwrap();
    let mut resumed = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert!(resumed.read(open, 0, 10).is_err());
    assert!(resumed.write(open, None, b"stale").is_err());
    assert_eq!(snapshot.as_slice(), b"from-shell");
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"new");
}

#[test]
fn even_an_elevated_desktop_can_only_replace_the_active_login_file() {
    let mut fs = pair();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let previous = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open(FINAL, A::READ_WRITE, None, false, false, false)
        .unwrap();
    fs.select_desktop_home(1002, [1; 16], true).unwrap();
    assert!(DesktopFiles::bind(&mut fs, 1000).is_err());
    let mut view = DesktopFiles::bind(&mut fs, 1002).unwrap();
    for (path, bytes) in [(DRAFT, b"new"), (FINAL, b"old")] {
        let new = view
            .open(path, A::WRITE, Some(0o600), true, false, false)
            .unwrap();
        view.write(new, None, bytes).unwrap();
    }
    view.rename_file(DRAFT, FINAL, true, |_| false).unwrap();
    assert_eq!(
        view.write(previous, None, b"stale"),
        Err(FsError::InvalidHandle)
    );
    assert_eq!(
        view.rename_file(FINAL, "/etc/shared", true, |_| false),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"new");
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(previous, 0, 16), Err(FsError::InvalidHandle));
    assert_eq!(fs.read_file_path(FINAL).unwrap(), b"from-shell");
    assert_eq!(fs.read_file_path(DRAFT).unwrap(), b"new");
}

#[test]
fn moving_through_a_nested_reserved_basename_updates_the_protection_counter() {
    let mut fs = pair();
    let nested = "/home/user/sub/.orbita-settings";
    fs.create_file_path(nested, b"local").unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let source = view
        .open(DRAFT, A::READ, None, false, false, false)
        .unwrap();
    let moved = view.stat(source).unwrap().inode;
    view.rename_file(DRAFT, nested, true, |_| false).unwrap();
    assert_eq!(view.fs.node(moved).unwrap().desktop_names, 1);
    view.rename_file(nested, FINAL, true, |_| false).unwrap();
    assert_eq!(view.fs.node(moved).unwrap().desktop_names, 0);
    assert_eq!(view.read(source, 0, 3).unwrap(), b"new");
    view.fs
        .rename_path(FINAL, "/home/user/.orbita-settings")
        .unwrap();
    assert_eq!(view.read(source, 0, 3), Err(FsError::PermissionDenied));
}
