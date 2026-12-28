use super::*;
use crate::{AccessRequest as A, DesktopFiles};

fn bytes(home: &mut DesktopFiles<'_>, path: &str) -> Vec<u8> {
    let file = home.open(path, A::READ, None, false, false, false).unwrap();
    home.read(file, 0, 32).unwrap().to_vec()
}

fn restore(dev: &mut Disk) -> MemoryVolume {
    let mut mounted = OrbitaDiskFs::mount(dev).unwrap();
    let mut next = ram();
    assert_eq!(
        mounted
            .restore_mirror(dev, &mut next, ROOTS, include)
            .failed,
        0
    );
    next
}

#[test]
fn cold_restore_keeps_distinct_leaf_spellings_after_atomic_replacement() {
    let (mut dev, mut disk, mut memory) = setup();
    memory.create_dir_all("/home/user").unwrap();
    let plain = "/home/user/letter";
    let spaced = "/home/user/letter ";
    let draft = "/home/user/draft";
    memory.create_file_path(plain, b"plain").unwrap();
    memory.create_file_path(draft, b"new").unwrap();
    let mut app = DesktopFiles::bind(&mut memory, 1000).unwrap();
    let opened = app
        .open(spaced, A::WRITE, Some(0o600), true, false, false)
        .unwrap();
    app.write(opened, None, b"old").unwrap();
    assert_eq!(disk.flush_mirror(&mut dev, &memory).failed, 0);
    let mut app = DesktopFiles::bind(&mut memory, 1000).unwrap();
    app.rename_file(draft, spaced, true, |_| false).unwrap();
    assert_eq!(bytes(&mut app, plain), b"plain");
    assert_eq!(bytes(&mut app, spaced), b"new");
    let report = disk.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.removed, report.failed), (1, 1, 0));
    assert_eq!(disk.read_file(&mut dev, plain).unwrap(), b"plain");
    assert_eq!(disk.read_file(&mut dev, spaced).unwrap(), b"new");
    let mut restored = restore(&mut dev);
    let mut app = DesktopFiles::bind(&mut restored, 1000).unwrap();
    assert_eq!(bytes(&mut app, plain), b"plain");
    assert_eq!(bytes(&mut app, spaced), b"new");
    assert_eq!(app.lookup(draft, A::NONE), Err(FsError::NotFound));
}

#[test]
fn scans_walk_actual_parent_inodes_instead_of_trimming_component_names() {
    let (mut dev, mut disk, mut memory) = setup();
    memory.create_dir_all("/home/user/work").unwrap();
    let first = "/home/user/work/data";
    let second = "/home/user/ work/data";
    memory.create_file_path(first, b"alice").unwrap();
    let mut app = DesktopFiles::bind(&mut memory, 1000).unwrap();
    app.mkdir("/home/user/ work", 0o700).unwrap();
    let opened = app
        .open(second, A::WRITE, Some(0o600), true, false, false)
        .unwrap();
    app.write(opened, None, b"bob").unwrap();
    assert_eq!(disk.flush_mirror(&mut dev, &memory).failed, 0);
    assert_eq!(disk.read_file(&mut dev, first).unwrap(), b"alice");
    assert_eq!(disk.read_file(&mut dev, second).unwrap(), b"bob");
    let mut restored = restore(&mut dev);
    let mut app = DesktopFiles::bind(&mut restored, 1000).unwrap();
    assert_eq!(bytes(&mut app, first), b"alice");
    assert_eq!(bytes(&mut app, second), b"bob");
}

#[test]
fn preexisting_aliases_in_ram_are_not_rewritten_by_restore() {
    let (mut dev, mut disk, _) = setup();
    assert!(disk.write_file(&mut dev, "/home/user/letter", b"disk"));
    let mut disk = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut next = ram();
    next.create_dir_all("/home/user").unwrap();
    next.create_file_path("/outside", b"original").unwrap();
    next.create_hard_link_path("/outside", "/home/user/letter")
        .unwrap();
    let report = disk.restore_mirror(&mut dev, &mut next, ROOTS, include);
    assert_eq!(report.failed, 1);
    assert_eq!(next.read_file_path("/outside").unwrap(), b"original");
    assert_eq!(
        disk.read_file(&mut dev, "/home/user/letter").unwrap(),
        b"disk"
    );
}

#[test]
fn restore_cannot_merge_physical_homes_into_a_logged_in_alias() {
    let (mut dev, mut disk, _) = setup();
    assert!(disk.write_file(&mut dev, "/home/user/letter", b"first"));
    let mut mounted = OrbitaDiskFs::mount(&mut dev).unwrap();
    let mut next = ram();
    next.select_desktop_home(1002, [1; 16], false).unwrap();
    let before = next.mirror_stamp();
    assert_eq!(
        mounted
            .restore_mirror(&mut dev, &mut next, ROOTS, include)
            .failed,
        1
    );
    assert_eq!(next.mirror_stamp(), before);
    assert_eq!(next.stat_path("/home/user/letter"), Err(FsError::NotFound));
    next.leave_desktop_home();
    assert_eq!(
        mounted
            .restore_mirror(&mut dev, &mut next, ROOTS, include)
            .failed,
        0
    );
    assert_eq!(next.read_file_path("/home/user/letter").unwrap(), b"first");
}
