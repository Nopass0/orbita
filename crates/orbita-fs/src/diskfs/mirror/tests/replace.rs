use super::*;
use crate::{AccessRequest, DesktopFiles};

const DRAFT: &str = "/home/user/draft";
const FINAL: &str = "/home/user/letter";

fn saved_pair() -> (Disk, OrbitaDiskFs, MemoryVolume) {
    let (mut dev, mut fs, mut memory) = setup();
    memory.create_dir_all("/home/user").unwrap();
    memory.create_file_path(FINAL, b"old").unwrap();
    memory.create_file_path(DRAFT, b"new").unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 0);
    (dev, fs, memory)
}

fn restored(dev: &mut Disk) -> MemoryVolume {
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
fn failed_target_publication_keeps_both_disk_versions_until_retry() {
    let (mut dev, mut fs, mut memory) = saved_pair();
    DesktopFiles::bind(&mut memory, 1000)
        .unwrap()
        .rename_file(DRAFT, FINAL, true, |_| false)
        .unwrap();
    let slot = fs.resolve_index(FINAL).unwrap();
    let sector = fs.inode_table_sector + (slot / INODES_PER_SECTOR) as u32;
    dev.fail_write = Some(sector);
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.failed, report.removed), (0, 1, 0));
    dev.fail_write = None;
    let mut disk = restored(&mut dev);
    assert_eq!(disk.read_file_path(FINAL).unwrap(), b"old");
    assert_eq!(disk.read_file_path(DRAFT).unwrap(), b"new");
    assert_eq!(memory.read_file_path(FINAL).unwrap(), b"new");
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.failed, report.removed), (1, 0, 1));
    assert_eq!(fs.flush_mirror(&mut dev, &memory), MirrorReport::default());
    let mut disk = restored(&mut dev);
    assert_eq!(disk.read_file_path(FINAL).unwrap(), b"new");
    assert_eq!(disk.stat_path(DRAFT), Err(FsError::NotFound));
}

#[test]
fn in_flight_save_cannot_publish_the_previous_inode_after_replace() {
    let (mut dev, mut fs, mut memory) = saved_pair();
    let size = 20 * BLOCK_PAYLOAD;
    memory.replace_file_path(DRAFT, &vec![7; size]).unwrap();
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 0);
    memory.replace_file_path(FINAL, &vec![3; size]).unwrap();
    assert!(fs.poll_mirror(&mut dev, &memory, 2).pending);
    DesktopFiles::bind(&mut memory, 1000)
        .unwrap()
        .rename_file(DRAFT, FINAL, true, |_| false)
        .unwrap();
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.failed, report.removed), (1, 0, 1));
    let mut disk = restored(&mut dev);
    assert_eq!(disk.read_file_path(FINAL).unwrap(), vec![7; size]);
    assert_eq!(disk.stat_path(DRAFT), Err(FsError::NotFound));
}

#[test]
fn replacement_in_one_home_does_not_remove_a_different_logins_draft() {
    let (mut dev, mut fs, mut memory) = saved_pair();
    memory.select_desktop_home(1002, [5; 16], false).unwrap();
    let mut view = DesktopFiles::bind(&mut memory, 1002).unwrap();
    for (name, body) in [(DRAFT, b"mine"), (FINAL, b"last")] {
        let file = view
            .open(name, AccessRequest::WRITE, Some(0o600), true, false, false)
            .unwrap();
        view.write(file, None, body).unwrap();
    }
    let flush = |fs: &mut OrbitaDiskFs, dev: &mut Disk, memory: &mut MemoryVolume| {
        for _ in 0..64 {
            let report = fs.poll_desktop_mirror(dev, memory, 1);
            assert_eq!(report.failed, 0);
            if !report.pending {
                return;
            }
        }
        panic!("mirror failed to settle")
    };
    flush(&mut fs, &mut dev, &mut memory);
    DesktopFiles::bind(&mut memory, 1002)
        .unwrap()
        .rename_file(DRAFT, FINAL, true, |_| false)
        .unwrap();
    flush(&mut fs, &mut dev, &mut memory);
    let mut disk = restored(&mut dev);
    disk.select_desktop_home(1002, [5; 16], false).unwrap();
    assert_eq!(disk.read_file_path(FINAL).unwrap(), b"mine");
    assert_eq!(disk.stat_path(FINAL).unwrap().uid, 1002);
    assert_eq!(disk.stat_path(DRAFT), Err(FsError::NotFound));
    disk.select_desktop_home(1000, [0; 16], false).unwrap();
    assert_eq!(disk.read_file_path(FINAL).unwrap(), b"old");
    assert_eq!(disk.read_file_path(DRAFT).unwrap(), b"new");
}

#[test]
fn live_unlinked_files_never_reappear_on_disk_even_after_an_in_flight_flush() {
    let (mut dev, mut fs, mut memory) = saved_pair();
    memory
        .replace_file_path(FINAL, &vec![9; 20 * BLOCK_PAYLOAD])
        .unwrap();
    assert!(fs.poll_mirror(&mut dev, &memory, 2).pending);
    let mut view = DesktopFiles::bind(&mut memory, 1000).unwrap();
    let deleted = view
        .open_description(FINAL, AccessRequest::READ_WRITE, None, false, false, false)
        .unwrap();
    view.unlink_file(FINAL).unwrap();
    assert!(deleted.is_deleted());
    let stamp = memory.mirror_stamp();
    let mut view = DesktopFiles::bind(&mut memory, 1000).unwrap();
    deleted.write(&mut view, None, b"private").unwrap();
    assert_eq!(memory.mirror_stamp(), stamp);
    let report = fs.flush_mirror(&mut dev, &memory);
    assert_eq!((report.saved, report.failed, report.removed), (0, 0, 1));
    assert_eq!(restored(&mut dev).stat_path(FINAL), Err(FsError::NotFound));
    let mut view = DesktopFiles::bind(&mut memory, 1000).unwrap();
    view.rename_posix(DRAFT, FINAL, true).unwrap();
    deleted.write(&mut view, Some(0), b"stale").unwrap();
    assert_eq!(deleted.read(&view, 0, 5).unwrap(), b"stale");
    assert_eq!(fs.flush_mirror(&mut dev, &memory).failed, 0);
    let mut disk = restored(&mut dev);
    assert_eq!(disk.read_file_path(FINAL).unwrap(), b"new");
    assert_eq!(disk.stat_path(DRAFT), Err(FsError::NotFound));
}
