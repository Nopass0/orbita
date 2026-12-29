use super::*;
use super::tests::workspace;
use crate::{AccessRequest as A, BlockDeviceError, FileSource};

const FILE: &str = "/home/user/seed";
const OTHER: &str = "/home/user/sub/other";

fn open(view: &mut DesktopFiles<'_>, path: &str) -> DesktopDescription {
    view.open_description(path, A::READ_WRITE, None, false, false, false).unwrap()
}

#[test]
fn reserve_then_consume_the_tail_across_snapshots_and_rename() {
    let mut fs = workspace();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let file = open(&mut view, FILE);
    let before = view.space().free_blocks;
    let version = file.version(&view).unwrap();
    assert!(!file.allocate(&mut view, 1537, true).unwrap());
    assert_eq!(view.space().free_blocks, before - 3);
    let pinned = file.version(&view).unwrap();
    assert_eq!(pinned.as_slice(), b"from-shell");
    assert!(pinned.capacity() >= 1537);
    view.rename(FILE, OTHER).unwrap();
    file.write(&mut view, Some(5), b"test").unwrap();
    let edited = file.version(&view).unwrap();
    assert!(edited.capacity() >= 1537);
    assert_eq!(edited.as_slice(), b"from-testl");
    assert_eq!(&*version, &*pinned);
    assert!(file.allocate(&mut view, 1024, false).unwrap());
    assert_eq!(file.stat(&view).unwrap().blocks, 4);
    assert_eq!(file.read(&view, 1016, 32).unwrap(), &[0; 8]);
    assert!(!file.allocate(&mut view, 100, false).unwrap());
    assert_eq!(file.stat(&view).unwrap().size_bytes, 1024);
    file.resize(&mut view, 1024).unwrap();
    assert_eq!(file.stat(&view).unwrap().blocks, 2);
    assert_eq!(view.space().free_blocks, before - 1);
    file.resize(&mut view, 0).unwrap();
    assert_eq!(view.space().free_blocks, before + 1);
    assert_eq!(fs.read_file_path(OTHER).unwrap(), b"");
}

#[test]
fn a_partial_block_reservation_survives_copy_on_write() {
    let mut fs = workspace();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let file = open(&mut view, FILE);
    assert!(!file.allocate(&mut view, 491, true).unwrap());
    let reserved = file.version(&view).unwrap();
    file.write(&mut view, Some(25), b"next").unwrap();
    assert_eq!(&*reserved, b"from-shell");
    assert!(file.version(&view).unwrap().capacity() >= 491);
    file.resize(&mut view, 0).unwrap();
    assert_eq!(file.version(&view).unwrap().capacity(), 0);
}

#[test]
fn reserved_blocks_cannot_be_spent_twice_even_after_unlink() {
    let mut fs = workspace();
    fs.create_file_path(OTHER, b"").unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let file = open(&mut view, FILE);
    let fresh = open(&mut view, OTHER);
    let capacity = (view.space().free_blocks + 1) * view.block_size().as_u64();
    assert!(!file.allocate(&mut view, capacity, true).unwrap());
    assert_eq!(view.space().free_blocks, 0);
    let original = file.stat(&view).unwrap();
    assert_eq!(file.allocate(&mut view, capacity + 1, false), Err(FsError::NoSpace));
    assert_eq!(file.allocate(&mut view, u64::MAX, true), Err(FsError::NoSpace));
    assert_eq!(file.stat(&view).unwrap(), original);
    view.unlink_file(FILE).unwrap();
    assert_eq!(fresh.allocate(&mut view, 1, false), Err(FsError::NoSpace));
    let pinned = file.version(&view).unwrap();
    file.write(&mut view, Some(capacity - 1), b"!").unwrap();
    assert_eq!(file.read(&view, capacity - 2, 2).unwrap(), b"\0!");
    assert_eq!(pinned.as_slice(), b"from-shell");
    drop(file);
    assert_eq!(view.space().free_blocks, capacity / 512);
    assert!(fresh.allocate(&mut view, capacity, false).unwrap());
    assert_eq!(view.space().free_blocks, 0);
}

#[test]
fn reserve_checks_live_authority_and_never_loads_over_quota() {
    struct Missing;
    const IO: FsError = FsError::Device(BlockDeviceError::IoError);
    impl FileSource for Missing {
        fn load(&self) -> Result<Arc<Vec<u8>>, FsError> { Err(IO) }
    }
    let mut fs = workspace();
    fs.install_source(FILE, 10, Arc::new(Missing)).unwrap();
    let stamp = fs.mirror_stamp();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let file = open(&mut view, FILE);
    let ro = view.open_description(FILE, A::READ, None, false, false, false).unwrap();
    let before = view.space().free_blocks;
    let old = file.stat(&view).unwrap();
    assert_eq!(ro.allocate(&mut view, 1, false), Err(FsError::InvalidHandle));
    assert_eq!(file.allocate(&mut view, 2 << 20, false), Err(FsError::NoSpace));
    assert_eq!(file.allocate(&mut view, 1024, true), Err(IO));
    assert_eq!(file.allocate(&mut view, 128, false), Err(IO));
    assert_eq!(file.stat(&view).unwrap(), old);
    assert_eq!(view.space().free_blocks, before);
    assert_eq!(fs.mirror_stamp(), stamp);
    let sub = DesktopGrant::select(&mut fs, 1000, "/home/user/sub").unwrap();
    let mut narrowed = sub.bind(&mut fs).unwrap();
    assert_eq!(file.allocate(&mut narrowed, 10, true), Err(FsError::InvalidHandle));
}
