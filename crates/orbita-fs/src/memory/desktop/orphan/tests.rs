use super::super::tests::workspace;
use super::*;
use crate::{AccessRequest as A, BlockDeviceError, FileSource};

const FILE: &str = "/home/user/seed";
const NEW: &str = "/home/user/new";

fn open(fs: &mut MemoryVolume, path: &str, access: A) -> DesktopDescription {
    DesktopFiles::bind(fs, 1000)
        .unwrap()
        .open_description(path, access, None, false, false, false)
        .unwrap()
}

#[test]
fn a_removed_inode_is_available_only_to_its_live_descriptions() {
    let mut fs = workspace();
    let first = open(&mut fs, FILE, A::READ_WRITE);
    let copy = first.clone();
    let peer = open(&mut fs, FILE, A::READ);
    let raw = first.handle();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let inode = first.stat(&view).unwrap().inode;
    let mapping = peer.version(&view).unwrap();
    let before = view.fs.volume_stats();
    view.unlink_file(FILE).unwrap();
    assert!(first.is_deleted() && peer.is_deleted());
    assert_eq!(view.lookup(FILE, A::NONE), Err(FsError::NotFound));
    assert_eq!(view.fs.stat_inode(inode), Err(FsError::NotFound));
    assert_eq!(
        view.fs.regular_file_range(inode, 0, 10),
        Err(FsError::NotFound)
    );
    assert!(view.read(raw, 0, 10).is_err());
    assert!(view.write(raw, None, b"raw").is_err());
    assert_eq!(view.fs.volume_stats().inodes, before.inodes);
    assert_eq!(view.space().free_blocks, before.space.free_blocks);
    let next = view
        .open_description(FILE, A::READ_WRITE, Some(0o600), true, false, false)
        .unwrap();
    assert_ne!(next.stat(&view).unwrap().inode, inode);
    assert!(!next.is_deleted());
    next.write(&mut view, None, b"new").unwrap();
    let stamp = view.fs.mirror_stamp();
    drop(first);
    assert_eq!(copy.write(&mut view, Some(12), b"!").unwrap(), 13);
    assert_eq!(peer.read(&view, 5, 30).unwrap(), b"shell\0\0!");
    assert_eq!(peer.read(&view, u64::MAX, 30).unwrap(), b"");
    assert_eq!(
        peer.write(&mut view, Some(0), b"?"),
        Err(FsError::InvalidHandle)
    );
    assert_eq!(peer.resize(&mut view, 1), Err(FsError::InvalidHandle));
    copy.resize(&mut view, 4).unwrap();
    copy.write(&mut view, None, b"-old").unwrap();
    copy.flush(&mut view).unwrap();
    assert_eq!(copy.stat(&view).unwrap().inode, inode);
    assert_eq!(peer.read(&view, 0, 30).unwrap(), b"from-old");
    assert_eq!(mapping.as_slice(), b"from-shell");
    assert_eq!(next.read(&view, 0, 30).unwrap(), b"new");
    assert_eq!(view.fs.mirror_stamp(), stamp);
    drop((copy, peer));
    assert_eq!(view.fs.volume_stats().inodes, before.inodes);
    assert_eq!(view.space().free_blocks, before.space.free_blocks);
    assert_eq!(mapping.as_slice(), b"from-shell");
}

#[test]
fn replace_retains_two_unrelated_inodes_when_an_old_name_is_reused_twice() {
    let mut fs = workspace();
    fs.create_file_path(NEW, b"next").unwrap();
    let old = open(&mut fs, FILE, A::READ_WRITE);
    let new = open(&mut fs, NEW, A::READ_WRITE);
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let free = view.space().free_blocks;
    assert_eq!(
        view.rename_posix(NEW, FILE, false),
        Err(FsError::AlreadyExists)
    );
    assert!(!old.is_deleted());
    view.rename_posix(NEW, FILE, true).unwrap();
    assert!(old.is_deleted() && !new.is_deleted());
    assert_eq!(
        view.lookup(FILE, A::NONE).unwrap().inode,
        new.stat(&view).unwrap().inode
    );
    new.write(&mut view, None, b"!").unwrap();
    view.unlink_file(FILE).unwrap();
    assert!(new.is_deleted());
    assert_eq!(new.read(&view, 0, 30).unwrap(), b"next!");
    assert_eq!(old.read(&view, 0, 30).unwrap(), b"from-shell");
    assert_eq!(view.space().free_blocks, free);
    // Even a trusted caller copying the wrong opaque token must fail.
    let mut forged = old.clone();
    forged.handle = new.handle();
    assert_eq!(forged.stat(&view), Err(FsError::InvalidHandle));
    drop((forged, old));
    new.write(&mut view, None, b"after").unwrap();
    assert_eq!(view.space().free_blocks, free + 1);
    assert_eq!(view.fs.desktop_orphans.len(), 1);
    drop(new);
    assert_eq!(view.space().free_blocks, free + 2);
    assert!(
        DesktopFiles::bind(&mut fs, 1000)
            .unwrap()
            .fs
            .desktop_orphans
            .is_empty()
    );
}

#[test]
fn current_acl_and_original_access_both_limit_reopen_after_replacement() {
    let mut fs = workspace();
    let acl = [
        AclEntry::new(crate::ACL_USER_OBJ, 0, 6),
        AclEntry::new(crate::ACL_GROUP_OBJ, 0, 0),
        AclEntry::new(crate::ACL_OTHER, 0, 0),
    ];
    fs.set_acl_path(FILE, &acl).unwrap();
    let rw = open(&mut fs, FILE, A::READ_WRITE);
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let read = rw.reopen(&view, A::READ).unwrap();
    // Querying current permissions on a linked file does not add
    // rights to the existing description.
    assert_eq!(read.check_access(&view, A::WRITE), Ok(()));
    assert_eq!(rw.check_access(&view, A::EXECUTE), Err(FsError::PermissionDenied));
    assert!(read.reopen(&view, A::WRITE).is_err());
    assert!(rw.reopen(&view, A::EXECUTE).is_err());
    rw.chmod(&mut view, 0o400).unwrap();
    assert_eq!(rw.check_access(&view, A::WRITE), Err(FsError::PermissionDenied));
    assert!(rw.reopen(&view, A::WRITE).is_err());
    view.unlink_file(FILE).unwrap();
    let fresh = view
        .open_description(FILE, A::READ_WRITE, Some(0o600), true, false, false)
        .unwrap();
    assert!(rw.reopen(&view, A::READ_WRITE).is_err());
    assert!(read.reopen(&view, A::READ).is_ok());
    assert_eq!(rw.chmod(&mut view, 0o4755), Err(FsError::PermissionDenied));
    rw.chmod(&mut view, 0o200).unwrap();
    assert_eq!(rw.check_access(&view, A::WRITE), Ok(()));
    assert_eq!(read.check_access(&view, A::WRITE), Err(FsError::PermissionDenied));
    assert_eq!(read.check_access(&view, A::READ), Err(FsError::PermissionDenied));
    assert!(read.reopen(&view, A::READ).is_err());
    assert!(rw.reopen(&view, A::READ).is_err());
    let write = rw.reopen(&view, A::WRITE).unwrap();
    assert!(write.read(&view, 0, 30).is_err());
    assert!(write.version(&view).is_err());
    write.write(&mut view, None, b"!").unwrap();
    assert_eq!(read.read(&view, 0, 30).unwrap(), b"from-shell!");
    assert_eq!(
        read.stat(&view).unwrap().permissions,
        InodePermissions(0o200)
    );
    assert_eq!(
        fresh.stat(&view).unwrap().permissions,
        InodePermissions(0o600)
    );
    assert_eq!(fresh.read(&view, 0, 30).unwrap(), b"");
}

#[test]
fn previous_folder_grants_and_previous_logins_cannot_reach_an_orphan() {
    let mut fs = workspace();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let grant = DesktopGrant::select(&mut fs, 1000, "/home/user/sub").unwrap();
    let child = "/home/user/sub/seed";
    fs.create_file_path(child, b"inside").unwrap();
    let small = grant
        .bind(&mut fs)
        .unwrap()
        .open_description(FILE, A::READ, None, false, false, false)
        .unwrap();
    let wide = open(&mut fs, child, A::READ);
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    home.rename(child, NEW).unwrap();
    home.unlink_file(NEW).unwrap();
    assert_eq!(wide.read(&home, 0, 8).unwrap(), b"inside");
    assert!(small.read(&home, 0, 8).is_err());
    let small_view = grant.bind(&mut fs).unwrap();
    assert_eq!(
        small.read(&small_view, 0, 8),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(wide.read(&small_view, 0, 8), Err(FsError::InvalidHandle));
    assert_eq!(wide.check_access(&small_view, A::NONE), Err(FsError::InvalidHandle));
    assert_eq!(small.check_access(&small_view, A::READ), Err(FsError::PermissionDenied));
    assert!(fs.select_desktop_home(1001, [0; 16], false).is_err());
    assert!(
        wide.stat(&DesktopFiles::bind(&mut fs, 1000).unwrap())
            .is_ok()
    );
    fs.select_desktop_home(1001, [7; 16], true).unwrap();
    assert!(fs.desktop_orphans.is_empty());
    let other = DesktopFiles::bind(&mut fs, 1001).unwrap();
    assert_eq!(wide.read(&other, 0, 8), Err(FsError::InvalidHandle));
    assert_eq!(wide.check_access(&other, A::NONE), Err(FsError::InvalidHandle));
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let current = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(wide.read(&current, 0, 8), Err(FsError::InvalidHandle));
    assert!(grant.bind(&mut fs).is_err());
}

#[test]
fn directory_alias_link_and_parent_permissions_stay_closed() {
    let mut fs = workspace();
    let leased = open(&mut fs, FILE, A::READ);
    fs.create_hard_link_path(FILE, NEW).unwrap();
    fs.create_symlink_path("/home/user/sym", FILE).unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    for path in [
        FILE,
        NEW,
        "/home/user/sym",
        "/home/user/.orbita-profile",
        "/etc/shared",
    ] {
        assert_eq!(view.unlink_file(path), Err(FsError::PermissionDenied));
    }
    assert_eq!(
        view.unlink_file("/home/user/sub"),
        Err(FsError::IsDirectory)
    );
    let dir = view
        .open_description("/home/user/sub", A::READ, None, false, false, true)
        .unwrap();
    assert!(dir.reopen(&view, A::READ).is_err());
    assert_eq!(view.remove("/home/user/sub", true), Err(FsError::Busy));
    assert!(!leased.is_deleted());
    let mut fs = workspace();
    fs.set_permissions_path(HOME, InodePermissions(0o500))
        .unwrap();
    let leased = open(&mut fs, FILE, A::READ);
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.unlink_file(FILE), Err(FsError::PermissionDenied));
    assert!(!leased.is_deleted());
}

#[test]
fn quota_tracks_only_live_files_across_open_views_and_reclaims_before_growth() {
    let mut fs = workspace();
    let original = open(&mut fs, FILE, A::READ_WRITE);
    let copy = original.clone();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    view.unlink_file(FILE).unwrap();
    let fresh = view
        .open_description(FILE, A::READ_WRITE, Some(0o600), true, false, false)
        .unwrap();
    let capacity = 512 * (1 + view.space().free_blocks);
    original.resize(&mut view, capacity).unwrap();
    assert_eq!(view.space().free_blocks, 0);
    let before = copy.stat(&view).unwrap();
    assert_eq!(
        copy.write(&mut view, None, b"overflow"),
        Err(FsError::NoSpace)
    );
    assert_eq!(copy.resize(&mut view, u64::MAX), Err(FsError::NoSpace));
    assert_eq!(copy.stat(&view).unwrap(), before);
    assert_eq!(copy.read(&view, 0, 10).unwrap(), b"from-shell");
    drop(original);
    assert_eq!(fresh.write(&mut view, None, b"new"), Err(FsError::NoSpace));
    drop(copy);
    assert_eq!(view.space().free_blocks * 512, capacity);
    fresh.resize(&mut view, capacity).unwrap();
    assert!(view.fs.desktop_orphans.is_empty());
    assert_eq!(view.space().free_blocks, 0);
}

#[test]
fn windows_denial_reaches_posix_peers_until_every_blocking_description_closes() {
    let mut fs = workspace();
    fs.create_file_path(NEW, b"new").unwrap();
    let allowed = open(&mut fs, FILE, A::READ);
    let blocker = open(&mut fs, FILE, A::READ).deny_delete();
    let duplicate = blocker.clone();
    let second = open(&mut fs, FILE, A::READ).deny_delete();
    let before = fs.mirror_stamp();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    drop(blocker);
    assert_eq!(view.rename_posix(FILE, NEW, true), Err(FsError::Busy));
    assert_eq!(
        view.rename_posix(FILE, "/home/user/moved", true),
        Err(FsError::Busy)
    );
    assert_eq!(view.rename(FILE, "/home/user/moved"), Err(FsError::Busy));
    assert_eq!(view.unlink_file(FILE), Err(FsError::Busy));
    drop(second);
    assert_eq!(view.rename_posix(NEW, FILE, true), Err(FsError::Busy));
    assert_eq!(view.fs.mirror_stamp(), before);
    assert!(!allowed.is_deleted());
    drop(duplicate);
    view.rename_posix(NEW, FILE, true).unwrap();
    assert!(allowed.is_deleted());
    assert_eq!(allowed.read(&view, 0, 16).unwrap(), b"from-shell");
    assert_eq!(fs.read_file_path(FILE).unwrap(), b"new");
}

#[test]
fn failed_target_load_cannot_remove_a_name_or_mark_it_deleted() {
    struct Broken;
    const IO: FsError = FsError::Device(BlockDeviceError::IoError);
    impl FileSource for Broken {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
            Err(IO)
        }
    }
    let mut fs = workspace();
    fs.install_source(FILE, 10, Arc::new(Broken)).unwrap();
    fs.create_file_path(NEW, b"new").unwrap();
    let leased = open(&mut fs, FILE, A::READ);
    let before = fs.mirror_stamp();
    let inode = fs.stat_path(FILE).unwrap().inode;
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.unlink_file(FILE), Err(IO));
    assert_eq!(view.rename_posix(NEW, FILE, true), Err(IO));
    assert!(!leased.is_deleted());
    assert_eq!(leased.stat(&view).unwrap().inode, inode);
    assert_eq!(fs.mirror_stamp(), before);
    assert_eq!(fs.read_file_path(NEW).unwrap(), b"new");
    assert_eq!(fs.stat_path(FILE).unwrap().inode, inode);
}
