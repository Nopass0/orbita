//! Exercise the regular Linux descriptor paths against noncontiguous pages.
use super::{Cell, Machine, Rc};
use crate::{memory::PAGE, store::Store};

const BLOCK: u64 = 65536;
const MIB: u64 = 1 << 20;
const KEY: &str = "/home/blob";

fn open(root: &mut Store, limit: usize) -> (Machine<'_>, u64, u64, Rc<Cell<usize>>) {
    let live = root.test_blocks(limit);
    root.insert(KEY, b"seed".to_vec());
    let mut m = Machine::new(root, false);
    let p = m.vm.allocate(PAGE * 2, PAGE, 3).unwrap();
    m.vm.write(p, b"blob\0copy\0move\0").unwrap();
    let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    (m, p, fd, live)
}

#[test]
fn keep_size_gaps_boundary_reads_truncation_and_release() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 18);
    assert_eq!(m.files(285, [fd, 1, MIB, 1, 0, 0]), Ok(0));
    assert_eq!(live.get(), 17);
    assert!(!m.fs.files.contains_key(KEY));
    assert_eq!(m.files(8, [fd, 0, 2, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(1, [fd, p, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(18, [fd, p, 4, MIB - 2, 0, 0]), Ok(4));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(8));
    assert_eq!(m.files(17, [fd, p + 64, 8, MIB - 4, 0, 0]), Ok(6));
    assert_eq!(m.vm.read(p + 64, 6).unwrap(), b"\0\0blob");
    assert_eq!(m.files(17, [fd, p + 64, 8, 0, 0, 0]), Ok(8));
    assert_eq!(m.vm.read(p + 64, 8).unwrap(), b"seedblob");
    assert_eq!(m.files(5, [fd, p + 128, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 128 + 48), Ok(MIB + 2));
    assert_eq!(m.files(76, [p, MIB - 1, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 16);
    assert_eq!(m.files(77, [fd, MIB + 3, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(17, [fd, p + 64, 5, MIB - 2, 0, 0]), Ok(5));
    assert_eq!(m.vm.read(p + 64, 5).unwrap(), b"b\0\0\0\0");
    assert_eq!(m.files(77, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 0);
}

#[test]
fn failed_conversion_and_expansion_leave_no_pages_or_cursor_changes() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 17);
    let before = m.fs.file(KEY).unwrap();
    assert_eq!(m.files(18, [fd, p, 4, MIB + BLOCK, 0, 0]), Err(12));
    assert_eq!(live.get(), 0);
    assert!(Rc::ptr_eq(&before, &m.fs.file(KEY).unwrap()));
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 16);
    assert_eq!(m.files(8, [fd, MIB + BLOCK, 0, 0, 0, 0]), Ok(MIB + BLOCK));
    assert_eq!(m.files(1, [fd, p, 4, 0, 0, 0]), Err(12));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(MIB + BLOCK));
    assert_eq!(m.files(18, [fd, p + 2 * PAGE - 2, 4, 0, 0, 0]), Err(14));
    assert_eq!(m.files(18, [fd, p, 4, 512 << 20, 0, 0]), Err(27));
    assert_eq!(m.files(77, [fd, (512 << 20) + 1, 0, 0, 0, 0]), Err(27));
    assert_eq!(m.fs.file_len(KEY), Some(MIB as usize));
    assert_eq!(m.files(17, [fd, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"seed");
    assert_eq!(live.get(), 16);
    drop(m);
    drop(root);
    assert_eq!(live.get(), 0);
}

#[test]
fn snapshot_charges_only_detached_blocks_and_fails_before_any_overwrite() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 17);
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    let old = (*m.fs).clone();
    assert_eq!(m.files(18, [fd, p, 4, BLOCK - 2, 0, 0]), Err(12));
    assert_eq!(live.get(), 16);
    assert_eq!(m.files(17, [fd, p + 64, 4, BLOCK - 2, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), [0; 4]);
    assert_eq!(m.files(18, [fd, p, 4, 0, 0, 0]), Ok(4));
    assert_eq!(live.get(), 17);
    assert_eq!(&old.file(KEY).unwrap()[..4], b"seed");
    assert_eq!(m.files(17, [fd, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"blob");
    drop(old);
    assert_eq!(live.get(), 16);
}

#[test]
fn links_rename_and_last_descriptor_keep_one_charge() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 16);
    assert_eq!(m.files(86, [p, p + 5, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(86, [p, p + 10, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.fs.under("/home/").count(), 3);
    let alias = m.files(2, [p + 5, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(87, [p + 10, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(82, [p + 5, p + 10, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(87, [p + 10, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.fs.under("/home/").count(), 0);
    assert_eq!(m.files(1, [alias, p, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(0, [fd, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"blob");
    assert_eq!(m.files(3, [alias, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 16);
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 0);
}

#[test]
fn private_and_shared_mappings_honor_eof_and_flush_before_fixed_replacement() {
    let mut root = Store::new();
    let (mut m, p, fd, _) = open(&mut root, 17);
    assert_eq!(m.files(18, [fd, p, 4, MIB - 2, 0, 0]), Ok(4));
    let offset = MIB - PAGE;
    let private = m.mmap([0, 2 * PAGE, 3, 2, fd, offset]).unwrap();
    assert_eq!(m.vm.read(private + PAGE - 2, 6).unwrap(), b"blob\0\0");
    m.vm.write(private + PAGE - 2, b"priv").unwrap();
    assert_eq!(m.msync(private, 2 * PAGE, 4), Ok(0));
    let shared = m.mmap([0, 2 * PAGE, 3, 1, fd, offset]).unwrap();
    assert_eq!(m.vm.read(shared + PAGE - 2, 6).unwrap(), b"blob\0\0");
    m.vm.write(shared + PAGE - 2, b"fileZZ").unwrap();
    assert_eq!(m.mmap([shared, 2 * PAGE, 1, 0x12, fd, offset]), Ok(shared));
    assert_eq!(m.vm.read(shared + PAGE - 2, 6).unwrap(), b"file\0\0");
    assert_eq!(m.fs.file_len(KEY), Some(MIB as usize + 2));
    assert_eq!(m.vm.protect(shared, PAGE, 5), Err(13));
    assert_eq!(m.files(17, [fd, p + 64, 6, MIB - 2, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"file");
}

#[test]
fn permissions_and_seals_are_checked_before_allocation_or_fixed_replacement() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 16);
    let read = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    let write = m.files(2, [p, 1, 0, 0, 0, 0]).unwrap();
    let path = m.files(2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(18, [read, p, 4, MIB, 0, 0]), Err(9));
    assert_eq!(m.files(285, [read, 0, MIB, 4, 0, 0]), Err(9));
    assert_eq!(m.files(77, [read, MIB, 0, 0, 0, 0]), Err(22));
    let seal = m.files(319, [p, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(72, [seal, 1033, 4, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(77, [seal, MIB, 0, 0, 0, 0]), Err(1));
    assert_eq!(m.files(18, [seal, p, 4, MIB, 0, 0]), Err(1));
    assert_eq!(live.get(), 0);
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [write, p, 4, 0, 0, 0]), Err(9));
    assert_eq!(m.mmap([p, PAGE, 1, 0x12, path, 0]), Err(9));
    assert_eq!(m.mmap([p, PAGE, 1, 0x12, write, 0]), Err(13));
    assert_eq!(m.mmap([p, PAGE, 3, 0x11, read, 0]), Err(13));
    assert_eq!(m.mmap([p, PAGE, 5, 0x12, fd, 0]), Err(1));
    assert_eq!(m.vm.read(p, 4).unwrap(), b"blob");
    m.fs.modes.insert(KEY.into(), 0o777);
    assert_eq!(m.fs.code_file(KEY, false), Err(13));
}

#[test]
fn append_process_ranges_and_rollback_a_late_fault_in_reserved_bytes() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 20);
    // Keep the initial partial block reserved and shared with a snapshot.
    assert_eq!(m.files(285, [fd, 1, 0, MIB, 0, 0]), Ok(0));
    let old = (*m.fs).clone();
    let start = MIB as usize - 32;
    let result = m.fs.edit_blocks(KEY, |file, pool| {
        file.append(pool, start, start + 4096, |delta, part| {
            part.fill(0x55);
            if delta == 0 { Ok(()) } else { Err(14) }
        })
    });
    assert_eq!(result, Err(14));
    assert_eq!(live.get(), 16);
    assert_eq!(m.fs.file_len(KEY), Some(4));
    assert!(Rc::ptr_eq(&m.fs.blocks[KEY], &old.blocks[KEY]));
    drop(old);
    // Retry on the unique backing. A failed tail must not become visible
    // on a later ftruncate through the same reservation.
    assert_eq!(
        m.fs.edit_blocks(KEY, |file, pool| {
            file.append(pool, start, start + 4096, |delta, part| {
                part.fill(0xAA);
                if delta == 0 { Ok(()) } else { Err(14) }
            })
        }),
        Err(14)
    );
    assert_eq!(live.get(), 16);
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(17, [fd, p + 64, 32, MIB - 32, 0, 0]), Ok(32));
    assert_eq!(m.vm.read(p + 64, 32).unwrap(), [0; 32]);
    let append = m.files(2, [p, 2 | 1024, 0, 0, 0, 0]).unwrap();
    let data = [0x79; 4097];
    m.vm.write(p, &data).unwrap();
    assert_eq!(m.files(1, [append, p, 4097, 0, 0, 0]), Ok(4097));
    assert_eq!(m.files(8, [append, 0, 1, 0, 0, 0]), Ok(MIB + 4097));
    m.vm.write(p, &[0; 4097]).unwrap();
    assert_eq!(m.files(17, [fd, p, 4097, MIB, 0, 0]), Ok(4097));
    assert_eq!(m.vm.read(p, 4097).unwrap(), data);
}

#[test]
fn truncate_releases_blocks_without_losing_aliases() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 17);
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(86, [p, p + 5, 0, 0, 0, 0]), Ok(0));
    let alias = m.files(2, [p + 5, 2 | 512, 0, 0, 0, 0]).unwrap();
    assert_eq!(live.get(), 0);
    assert_eq!(m.fs.under("/home/").count(), 2);
    assert_eq!(m.files(1, [alias, p, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(0, [fd, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"blob");
    assert_eq!(m.fs.file_len("/home/copy"), Some(4));
}

#[test]
fn a_retired_file_can_grow_without_reusing_the_new_name_or_anonymous_memfd() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 16);
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    m.fs.insert(KEY, b"new".to_vec());
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 16);
    let memfd = m.files(319, [p, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(77, [memfd, MIB, 0, 0, 0, 0]), Ok(0));
    assert!(m.block_file(memfd as i32).is_none());
    assert_eq!(m.files(0, [fd, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"seed");
    assert_eq!(&**m.fs.file(KEY).unwrap(), b"new");
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(live.get(), 0);
}

#[test]
fn a_shared_mapping_writes_across_the_boundary_between_frames_and_heap() {
    let mut root = Store::new();
    let (mut m, p, fd, physical) = open(&mut root, 16);
    let heap = m.fs.test_heap_blocks(2, usize::MAX);
    assert_eq!(m.files(18, [fd, p, 4, MIB - 2, 0, 0]), Ok(4));
    assert_eq!((physical.get(), heap.get()), (16, 1));
    let mapped = m.mmap([0, PAGE * 2, 3, 1, fd, MIB - PAGE]).unwrap();
    assert_eq!(m.vm.read(mapped + PAGE - 2, 4).unwrap(), b"blob");
    m.vm.write(mapped + PAGE - 2, b"host").unwrap();
    assert_eq!(m.msync(mapped, PAGE * 2, 4), Ok(0));
    assert_eq!(m.files(17, [fd, p + 64, 4, MIB - 2, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"host");
    assert_eq!(m.files(77, [fd, MIB + 2 * BLOCK + 1, 0, 0, 0, 0]), Err(12));
    assert_eq!(m.fs.file_len(KEY), Some(MIB as usize + 2));
    assert_eq!((physical.get(), heap.get()), (16, 1));
    assert_eq!(m.files(77, [fd, MIB, 0, 0, 0, 0]), Ok(0));
    assert_eq!((physical.get(), heap.get()), (16, 0));
    assert_eq!(m.files(77, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!((physical.get(), heap.get()), (0, 0));
}

#[test]
fn a_live_snapshot_and_failed_copy_keep_each_original_charge() {
    let mut root = Store::new();
    let (mut m, p, fd, physical) = open(&mut root, 16);
    let heap = m.fs.test_heap_blocks(2, usize::MAX);
    assert_eq!(m.files(18, [fd, p, 4, MIB - 2, 0, 0]), Ok(4));
    let peer = (*m.fs).clone();
    assert_eq!(m.files(18, [fd, p + 5, 4, MIB - 2, 0, 0]), Err(12));
    assert_eq!((physical.get(), heap.get()), (16, 1));
    assert!(Rc::ptr_eq(&m.fs.blocks[KEY], &peer.blocks[KEY]));
    assert_eq!(m.files(18, [fd, p + 5, 2, MIB - 2, 0, 0]), Ok(2));
    assert_eq!((physical.get(), heap.get()), (16, 2));
    assert_eq!(m.files(17, [fd, p + 64, 4, MIB - 2, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"coob");
    assert_eq!(&peer.file(KEY).unwrap()[MIB as usize - 2..], b"blob");
    drop(peer);
    assert_eq!((physical.get(), heap.get()), (15, 2));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!((physical.get(), heap.get()), (0, 0));
}

#[test]
fn append_opens_at_zero_and_follows_the_latest_end_through_a_hard_link() {
    let mut root = Store::new();
    let (mut m, p, fd, live) = open(&mut root, 16);
    let heap = m.fs.test_heap_blocks(2, usize::MAX);
    assert_eq!(m.files(77, [fd, MIB + 1, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(86, [p, p + 5, 0, 0, 0, 0]), Ok(0));
    let flags = 2 | 1024;
    let first = m.files(2, [p, flags, 0, 0, 0, 0]).unwrap();
    let second = m.files(257, [(-100i64) as u64, p + 5, flags, 0, 0, 0]).unwrap();
    assert_eq!(m.files(8, [first, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(8, [second, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.fs.block(KEY).unwrap().bytes_read.get(), 0);
    assert_eq!(m.files(0, [first, p + 64, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(p + 64, 4).unwrap(), b"seed");
    assert_eq!(m.files(8, [first, 0, 1, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(1, [first, p, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(8, [first, 0, 1, 0, 0, 0]), Ok(MIB + 5));
    assert_eq!(m.files(8, [second, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(1, [second, p + 5, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(8, [second, 0, 1, 0, 0, 0]), Ok(MIB + 9));
    assert_eq!(m.fs.block(KEY).unwrap().bytes_read.get(), 4);
    assert_eq!((live.get(), heap.get()), (16, 1));
    assert_eq!(m.files(17, [fd, p + 64, 8, MIB + 1, 0, 0]), Ok(8));
    assert_eq!(m.vm.read(p + 64, 8).unwrap(), b"blobcopy");
    assert_eq!(m.fs.block(KEY).unwrap().bytes_read.get(), 12);
}
