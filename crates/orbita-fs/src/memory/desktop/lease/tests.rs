use super::super::tests::workspace;
use super::*;
use crate::AccessRequest as A;

const SOURCE: &str = "/home/user/next";
const FILE: &str = "/home/user/seed";

#[test]
fn readers_across_independent_views_block_replacement_until_the_last_copy_closes() {
    let mut fs = workspace();
    fs.create_file_path(SOURCE, b"new").unwrap();
    let stamp = fs.mirror_stamp();
    let first = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open_description(FILE, A::READ, None, false, false, false)
        .unwrap();
    let duplicate = first.clone();
    let second = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open_description(FILE, A::READ_WRITE, None, false, false, false)
        .unwrap();
    assert!(Arc::ptr_eq(&first._lease, &second._lease));
    drop(first);
    assert_eq!(fs.remove_path(FILE), Err(FsError::Busy));
    let mut next = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(next.remove(FILE, false), Err(FsError::Busy));
    assert_eq!(
        next.rename_file(SOURCE, FILE, true, |_| false),
        Err(FsError::Busy)
    );
    drop(duplicate);
    assert_eq!(
        next.rename_file(SOURCE, FILE, true, |_| false),
        Err(FsError::Busy)
    );
    assert_eq!(next.fs.mirror_stamp(), stamp);
    let previous = next.version(second.handle()).unwrap();
    drop(second);
    next.rename_file(SOURCE, FILE, true, |_| false).unwrap();
    assert_eq!(previous.as_slice(), b"from-shell");
    assert_eq!(fs.read_file_path(FILE).unwrap(), b"new");
}

#[test]
fn active_leases_follow_the_inode_across_renames_and_different_folder_grants() {
    let mut fs = workspace();
    let grant = DesktopGrant::select(&mut fs, 1000, "/home/user/sub").unwrap();
    let nested = "/home/user/sub/seed";
    fs.create_file_path(nested, b"nested").unwrap();
    let open = grant
        .bind(&mut fs)
        .unwrap()
        .open_description(FILE, A::READ, None, false, false, false)
        .unwrap();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(home.read(open.handle(), 0, 6), Err(FsError::InvalidHandle));
    assert_eq!(
        home.rename_file(FILE, nested, true, |_| false),
        Err(FsError::Busy)
    );
    let moved = "/home/user/sub/other";
    home.rename(nested, moved).unwrap();
    assert_eq!(home.remove(moved, false), Err(FsError::Busy));
    home.remove(FILE, false).unwrap();
    assert_eq!(
        grant
            .bind(&mut fs)
            .unwrap()
            .read(open.handle(), 0, 6)
            .unwrap(),
        b"nested"
    );
    drop(open);
    fs.remove_path(moved).unwrap();
}

#[test]
fn an_old_login_cannot_keep_the_new_login_busy_or_release_its_lease() {
    let mut fs = workspace();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let old = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open_description(FILE, A::READ, None, false, false, false)
        .unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut current = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        current.read(old.handle(), 0, 3),
        Err(FsError::InvalidHandle)
    );
    assert!(!current.fs.desktop_busy(old.handle().inode));
    let fresh = current
        .open_description(FILE, A::READ, None, false, false, false)
        .unwrap();
    assert!(!Arc::ptr_eq(&old._lease, &fresh._lease));
    drop(old);
    assert_eq!(current.remove(FILE, false), Err(FsError::Busy));
    drop(fresh);
    current.remove(FILE, false).unwrap();
}

#[test]
fn a_long_sequence_of_short_reads_reclaims_dead_weak_references() {
    let mut fs = workspace();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let root = home
        .open_description("/home/user/sub", A::READ, None, false, false, true)
        .unwrap();
    for _ in 0..768 {
        let file = home
            .open_description(SOURCE, A::READ, Some(0o600), true, false, false)
            .unwrap();
        drop(file);
        home.remove(SOURCE, false).unwrap();
    }
    assert_eq!(home.fs.desktop_leases.len(), 1);
    assert_eq!(home.remove("/home/user/sub", true), Err(FsError::Busy));
    drop(root);
    home.remove("/home/user/sub", true).unwrap();
}

#[test]
fn reopening_one_file_among_many_live_ones_does_not_sweep_every_time() {
    let mut fs = workspace();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let mut live = Vec::new();
    for i in 0..255 {
        let path = alloc::format!("/home/user/held-{i}");
        live.push(
            home.open_description(&path, A::READ, Some(0o600), true, false, false)
                .unwrap(),
        );
    }
    let revision = home.fs.revision();
    for _ in 0..128 {
        drop(
            home.open_description(FILE, A::READ, None, false, false, false)
                .unwrap(),
        );
    }
    assert_eq!(home.fs.desktop_leases.len(), 256);
    assert!(home.fs.desktop_lease_sweep > home.fs.desktop_leases.len());
    assert_eq!(home.fs.revision(), revision);
    assert_eq!(home.remove("/home/user/held-0", false), Err(FsError::Busy));
    drop(live);
    home.remove("/home/user/held-0", false).unwrap();
    let old = home.lookup(FILE, A::NONE).unwrap().inode;
    home.rename_file("/home/user/held-1", FILE, true, |_| false)
        .unwrap();
    assert!(!home.fs.desktop_leases.contains_key(&old));
}
