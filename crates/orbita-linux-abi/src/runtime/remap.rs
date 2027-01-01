//! MAP_FIXED tests use the host page backend to observe reuse directly.
use super::{Machine, PAGE, Store};
use crate::context::{COMMIT, MAP_CHUNK, PROTECT, RELEASE};
use crate::prelude::*;
use core::cell::RefCell;
use orbita_abi::context::{ALIAS, COPY_RANGE};

const PRIVATE: u64 = 2;
const FIXED: u64 = 0x10;
const NOREPLACE: u64 = 0x100000;
type Change = (u64, u64, u64, u32);
std::thread_local! {
    static CHANGES: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    static LOOKUPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

pub(super) fn record_lookup() {
    LOOKUPS.set(LOOKUPS.get() + 1);
}

fn record(op: u64, start: u64, len: u64, prot: u32) -> bool {
    CHANGES.with_borrow_mut(|v| v.push((op, start, len, prot)));
    true
}

fn fixed(m: &mut Machine<'_>, at: u64, len: u64, prot: u64, fd: u64, offset: u64) -> Vec<Change> {
    m.vm.page_probe = Some(record);
    let result = m.mmap([at, len, prot, FIXED | PRIVATE, fd, offset]);
    m.vm.page_probe = None;
    assert_eq!(result, Ok(at));
    CHANGES.take()
}

fn setup(root: &mut Store, size: u64) -> (Machine<'_>, u64, u64) {
    let mut data = vec![0; size as usize];
    for (i, page) in data.chunks_mut(PAGE as usize).enumerate() {
        page.fill((i + 1) as u8);
    }
    root.insert("/home/lib.so", data);
    let mut m = Machine::new(root, false);
    let name = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(name, b"lib.so\0other.so\0").unwrap();
    let fd = m.files(2, [name, 0, 0, 0, 0, 0]).unwrap();
    (m, name, fd)
}

#[test]
fn linker_segment_changes_only_permissions_and_keeps_neighbouring_pages() {
    let mut root = Store::new();
    let len = MAP_CHUNK + PAGE;
    let (mut m, _, fd) = setup(&mut root, len + 3 * PAGE);
    let base = m
        .mmap([0, len + 2 * PAGE, 1, PRIVATE | 0x800, fd, PAGE])
        .unwrap();
    let at = base + PAGE;
    m.vm.page_probe = Some(record);
    assert_eq!(
        m.mmap([at, len, 5, FIXED | PRIVATE | 0x800, fd, 2 * PAGE]),
        Ok(at)
    );
    m.vm.page_probe = None;
    assert_eq!(
        CHANGES.take(),
        [
            (PROTECT, at, MAP_CHUNK, 5),
            (PROTECT, at + MAP_CHUNK, PAGE, 5),
        ]
    );
    assert!(fixed(&mut m, at, len, 5, fd, 2 * PAGE).is_empty());
    assert_eq!(m.vm.read(at - 1, 2).unwrap(), [2, 3]);
    assert_eq!(m.vm.read(at + len - 1, 2).unwrap(), [3, 4]);
    assert_eq!(m.vm.write(at, b"x"), Err(14));
    for p in [at, at + len - 1] {
        assert!(m.vm.executable_at(p));
    }
    for p in [at - 1, at + len] {
        assert!(!m.vm.executable_at(p));
    }

    // Same path, descriptor and bytes, but a different backing object.
    // This exercises the full replacement for exactly the same segment.
    let copy = m.file_data(fd as i32).unwrap().to_vec();
    m.fs.insert("/home/lib.so", copy);
    let first = MAP_CHUNK - at % MAP_CHUNK;
    assert_eq!(
        fixed(&mut m, at, len, 5, fd, 2 * PAGE),
        [
            (RELEASE, at, MAP_CHUNK, 0),
            (RELEASE, at + MAP_CHUNK, PAGE, 0),
            (COMMIT, at, first, 5),
            (COMMIT, at + first, len - first, 5),
        ]
    );
    assert!(fixed(&mut m, at, len, 5, fd, 2 * PAGE).is_empty());
}

#[test]
fn failed_second_chunk_restores_original_rights_and_bytes() {
    let mut root = Store::new();
    let len = MAP_CHUNK + PAGE;
    let (mut m, _, fd) = setup(&mut root, len);
    let base = m.mmap([0, len, 1, PRIVATE, fd, 0]).unwrap();
    for (fixed, prot) in [(false, 0u32), (false, 5), (true, 5), (true, 3)] {
        m.vm.page_probe = Some(|op, start, n, prot| {
            record(op, start, n, prot);
            !(op == PROTECT && n == PAGE && prot != 1)
        });
        let result = if fixed {
            m.mmap([base, len, u64::from(prot), FIXED | PRIVATE, fd, 0])
        } else {
            m.vm.protect(base, len, prot).map(|()| base)
        };
        m.vm.page_probe = None;
        assert_eq!(result, Err(12));
        assert_eq!(
            CHANGES.take(),
            [
                (PROTECT, base, MAP_CHUNK, prot),
                (PROTECT, base + MAP_CHUNK, PAGE, prot),
                (PROTECT, base, MAP_CHUNK, 1),
            ]
        );
        assert!(!m.vm.executable_at(base));
        assert_eq!(m.vm.write(base, b"x"), Err(14));
        assert_eq!(
            &m.vm.read(base, len as usize).unwrap()[..],
            &**m.file_data(fd as i32).unwrap()
        );
    }
}

#[test]
fn denied_fixed_request_preserves_the_old_mapping_and_its_bytes() {
    let mut root = Store::new();
    let (mut m, name, fd) = setup(&mut root, PAGE);
    let at = m.mmap([0, PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let write_only = m.files(2, [name, 1, 0, 0, 0, 0]).unwrap();
    let path_only = m.files(2, [name, 0x20_0000, 0, 0, 0, 0]).unwrap();
    m.vm.page_probe = Some(record);
    for flags in [PRIVATE, 1] {
        for (invalid, error) in [(write_only, 13), (path_only, 9)] {
            assert_eq!(m.mmap([at, PAGE, 1, FIXED | flags, invalid, 0]), Err(error));
        }
        for rights in [6, 7] {
            assert_eq!(m.mmap([at, PAGE, rights, FIXED | flags, fd, 0]), Err(13));
            assert_eq!(m.vm.protect(at, PAGE, rights as u32), Err(13));
        }
    }
    m.vm.page_probe = None;
    assert!(CHANGES.take().is_empty());
    assert_eq!(m.vm.read(at, 3).unwrap(), [1, 1, 1]);
    assert_eq!(m.vm.write(at, b"z"), Err(14));
    assert!(!m.vm.executable_at(at));
    assert_eq!(fixed(&mut m, at, PAGE, 5, fd, 0), [(PROTECT, at, PAGE, 5)]);
}

#[test]
fn failed_initial_protection_does_not_leave_private_writable_pages() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, PAGE);
    let at = m.vm.allocate(PAGE, PAGE, 0).unwrap();
    m.vm.release(at, PAGE).unwrap();
    m.vm.page_probe = Some(|op, _, _, _| op != PROTECT);
    // NOREPLACE retains the copy + protect path.
    assert_eq!(m.mmap([at, PAGE, 5, PRIVATE | NOREPLACE, fd, 0]), Err(12));
    m.vm.page_probe = None;
    assert_eq!(m.vm.read(at, 1), Err(14));
    assert_eq!(m.vm.write(at, b"z"), Err(14));
    assert_eq!(m.mmap([at, PAGE, 1, PRIVATE | NOREPLACE, fd, 0]), Ok(at));
}

#[test]
fn private_initialization_never_grants_a_temporary_write_and_rolls_back_shortages() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, PAGE + 3);
    let at = crate::context::MAP_BASE + 2 * MAP_CHUNK - PAGE;
    m.vm.page_probe = Some(|op, start, n, prot| {
        record(op, start, n, prot);
        !(op == COMMIT && start.is_multiple_of(MAP_CHUNK))
    });
    assert_eq!(m.mmap([at, 2 * PAGE, 5, PRIVATE | FIXED, fd, 0]), Err(12));
    m.vm.page_probe = None;
    assert_eq!(
        CHANGES.take(),
        [
            (COMMIT, at, PAGE, 5),
            (COMMIT, at + PAGE, PAGE, 5),
            (RELEASE, at, PAGE, 0),
        ]
    );
    assert!(m.vm.read(at, 1).is_err());
    assert!(m.vm.read(at + PAGE, 1).is_err());
    for (rights, writable, executable) in [(1, false, false), (3, true, false), (5, false, true)] {
        m.vm.page_probe = Some(record);
        assert_eq!(m.mmap([at, PAGE + 3, rights, PRIVATE, fd, 0]), Ok(at));
        m.vm.page_probe = None;
        assert_eq!(
            CHANGES.take(),
            [
                (COMMIT, at, PAGE, rights as u32),
                (COMMIT, at + PAGE, PAGE, rights as u32),
            ]
        );
        assert_eq!(m.vm.read(at + PAGE - 1, 5).unwrap(), [1, 2, 2, 2, 0]);
        assert_eq!(m.vm.executable_at(at), executable);
        assert_eq!(m.vm.writable(at, 1).is_ok(), writable);
        m.vm.release(at, 2 * PAGE).unwrap();
    }
}

#[test]
fn changing_the_file_offset_contents_or_descriptor_reloads_the_bytes() {
    for case in 0..3 {
        let mut root = Store::new();
        let (mut m, name, fd) = setup(&mut root, 3 * PAGE);
        let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
        let (source, offset, expected) = match case {
            0 => (fd, 2 * PAGE, 3),
            1 => {
                let file = m.fs.files.get_mut("/home/lib.so").unwrap();
                crate::store::edit(file).unwrap()[PAGE as usize] = 77;
                (fd, PAGE, 77)
            }
            _ => {
                m.fs.insert("/home/other.so", vec![92; 2 * PAGE as usize]);
                let other = m.files(2, [name + 7, 0, 0, 0, 0, 0]).unwrap();
                (other, PAGE, 92)
            }
        };
        let at = base + PAGE;
        let ops = fixed(&mut m, at, PAGE, 5, source, offset);
        assert_eq!(ops[0].0, RELEASE);
        assert_eq!(ops[1].0, COMMIT);
        assert_eq!(m.vm.read(at, 1).unwrap(), [expected]);
        assert_eq!(m.vm.read(base, 1).unwrap(), [1]);
    }
}

#[test]
fn fork_and_temporary_write_access_cannot_reuse_modified_pages() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 3 * PAGE);
    let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let at = base + PAGE;
    let mut parked = m.vm.fork(1).unwrap();
    m.vm.exchange(&mut parked).unwrap();
    assert_eq!(fixed(&mut m, at, PAGE, 5, fd, PAGE)[0].0, RELEASE);
    m.vm.exchange(&mut parked).unwrap();
    assert_eq!(
        fixed(&mut m, at, PAGE, 3, fd, PAGE),
        [(PROTECT, at, PAGE, 3)]
    );
    m.vm.write(at, b"x").unwrap();
    m.vm.protect(at, PAGE, 1).unwrap();
    assert_eq!(fixed(&mut m, at, PAGE, 5, fd, PAGE)[0].0, RELEASE);
    assert_eq!(m.vm.read(at, 1).unwrap(), [2]);
    assert_eq!(parked.read(at, 1).unwrap(), [2]);
}

#[test]
fn private_fork_copies_only_the_tail_of_a_clean_file_across_tables() {
    let at = crate::context::MAP_BASE + 2 * MAP_CHUNK - PAGE;
    let len = MAP_CHUNK + 2 * PAGE;
    for rights in [1, 5] {
        let mut root = Store::new();
        let (mut m, _, fd) = setup(&mut root, len - PAGE + 3);
        assert_eq!(m.mmap([at, len, rights, FIXED | PRIVATE, fd, 0]), Ok(at));
        let operations = |m: &mut Machine<'_>| {
            m.vm.page_probe = Some(record);
            let child = m.vm.fork(1).unwrap();
            m.vm.page_probe = None;
            assert_eq!(
                child.read(at + len - PAGE, 4),
                m.vm.read(at + len - PAGE, 4)
            );
            CHANGES
                .take()
                .into_iter()
                .filter(|&(_, addr, _, _)| (at..at + len).contains(&addr))
                .collect::<Vec<_>>()
        };
        let prot = rights as u32;
        // A single page before a PT boundary, then a full table. Only
        // the partial file page takes the private allocation/copy path.
        assert_eq!(
            operations(&mut m),
            [
                (ALIAS, at, PAGE, prot),
                (ALIAS, at + PAGE, MAP_CHUNK, prot),
                (COPY_RANGE, at + PAGE + MAP_CHUNK, PAGE, prot),
            ]
        );
        // The very same 514 pages must all be copied after even temporary
        // write permission. Restoring R/RX cannot prove file provenance.
        m.vm.protect(at, len, 3).unwrap();
        m.vm.protect(at, len, prot).unwrap();
        assert_eq!(
            operations(&mut m),
            [
                (COPY_RANGE, at, MAP_CHUNK, prot),
                (COPY_RANGE, at + MAP_CHUNK, 2 * PAGE, prot),
            ]
        );
    }
}

#[test]
fn fixed_replacement_and_partial_unmap_keep_private_fork_snapshots_isolated() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 5 * PAGE);
    let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let mut peer = m.vm.fork(1).unwrap();
    // The parent's exact-offset hint is still valid. Reusing the
    // mapping for a writable segment must detach before the first store.
    assert_eq!(
        fixed(&mut m, base, PAGE, 3, fd, 0),
        [(PROTECT, base, PAGE, 3)]
    );
    m.vm.write(base, b"a").unwrap();
    assert_eq!(peer.read(base, 1).unwrap(), [1]);
    // Replace a different offset and unmap the last shared leaf.
    assert_eq!(
        fixed(&mut m, base + PAGE, PAGE, 5, fd, 3 * PAGE)[0].0,
        RELEASE
    );
    m.vm.release(base + 2 * PAGE, PAGE).unwrap();
    assert_eq!(m.vm.read(base + 2 * PAGE, 1), Err(14));
    m.vm.exchange(&mut peer).unwrap();
    for i in 0..3 {
        let p = base + i * PAGE;
        assert_eq!(m.vm.read(p, 1).unwrap(), [1 + i as u8]);
        m.vm.protect(p, PAGE, 3).unwrap();
        m.vm.write(p, b"z").unwrap();
    }
    m.vm.exchange(&mut peer).unwrap();
    assert_eq!(m.vm.read(base, 1).unwrap(), b"a");
    assert_eq!(m.vm.read(base + PAGE, 1).unwrap(), [4]);
    assert_eq!(m.vm.read(base + 2 * PAGE, 1), Err(14));
    assert!(m.vm.executable_at(base + PAGE));
}

#[test]
fn fork_keeps_shared_and_private_views_of_one_file_independent() {
    let mut root = Store::new();
    let (mut m, name, fd) = setup(&mut root, PAGE);
    let rw = m.files(2, [name, 2, 0, 0, 0, 0]).unwrap();
    let private = m.mmap([0, PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let shared = m.mmap([0, PAGE, 1, 1, rw, 0]).unwrap();
    let mut peer = m.vm.fork(1).unwrap();
    m.vm.protect(shared, PAGE, 3).unwrap();
    m.vm.write(shared, b"s").unwrap();
    assert_eq!(peer.read(shared, 1).unwrap(), b"s");
    for view in [&m.vm, &peer] {
        assert_eq!(view.read(private, 1).unwrap(), [1]);
    }
    m.vm.exchange(&mut peer).unwrap();
    assert_eq!(m.vm.write(shared, b"x"), Err(14));
    m.vm.protect(private, PAGE, 3).unwrap();
    m.vm.write(private, b"p").unwrap();
    assert_eq!(peer.read(private, 1).unwrap(), [1]);
    assert_eq!(m.vm.read(shared, 1).unwrap(), b"s");
    assert_eq!(peer.read(shared, 1).unwrap(), b"s");
}

#[test]
fn partial_pages_holes_and_recreated_reservations_need_fresh_frames() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 3 * PAGE + 3);
    for recreate in [false, true] {
        let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
        m.vm.release(base + PAGE, PAGE).unwrap();
        if recreate {
            m.vm.map(base + PAGE, PAGE, 1).unwrap();
        }
        let ops = fixed(&mut m, base, 3 * PAGE, 5, fd, 0);
        assert!(ops.iter().any(|change| change.0 == COMMIT));
        assert_eq!(m.vm.read(base + PAGE, 1).unwrap(), [2]);
    }
    let base = m.mmap([0, 5 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let end = base + 3 * PAGE;
    assert_eq!(fixed(&mut m, end, PAGE, 5, fd, 3 * PAGE)[0].0, RELEASE);
    assert_eq!(m.vm.read(end, 4).unwrap(), [4, 4, 4, 0]);
    assert_eq!(
        fixed(&mut m, end + PAGE, PAGE, 5, fd, 4 * PAGE)[0].0,
        RELEASE
    );
    assert_eq!(
        m.vm.read(end + PAGE, PAGE as usize).unwrap(),
        vec![0; PAGE as usize]
    );
    assert_eq!(fixed(&mut m, base, PAGE - 1, 5, fd, 0)[0].0, RELEASE);
}

#[test]
fn temporarily_hidden_pages_stay_backed_but_anonymous_replacements_start_zeroed() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 3 * PAGE);
    let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let at = base + PAGE;
    m.vm.protect(at, PAGE, 0).unwrap();
    assert_eq!(m.vm.read(at, 1), Err(14));
    assert_eq!(
        fixed(&mut m, at, PAGE, 5, fd, PAGE),
        [(PROTECT, at, PAGE, 5)]
    );
    assert_eq!(m.vm.read(at, 1).unwrap(), [2]);
    assert_eq!(
        m.mmap([at, PAGE, 3, 0x20 | FIXED | PRIVATE, fd, PAGE]),
        Ok(at)
    );
    assert_eq!(m.vm.read(at, 1).unwrap(), [0]);
    m.vm.write(at, b"x").unwrap();
    m.vm.advise(at, PAGE, 4).unwrap();
    assert_eq!(m.vm.read(at, 1).unwrap(), [0]);
    assert_eq!(fixed(&mut m, at, PAGE, 5, fd, PAGE)[0].0, RELEASE);
    assert_eq!(m.vm.read(at, 1).unwrap(), [2]);
    assert_eq!(m.vm.advise(at, PAGE, 4), Err(22));
}

#[test]
fn shared_replacement_flushes_before_loading_and_detaches_private_bytes() {
    let mut root = Store::new();
    let (mut m, name, fd) = setup(&mut root, PAGE);
    let rw = m.files(2, [name, 2, 0, 0, 0, 0]).unwrap();
    let peer = m.mmap([0, PAGE, 3, 1, rw, 0]).unwrap();
    let base = m.mmap([0, PAGE, 1, PRIVATE, fd, 0]).unwrap();
    m.vm.write(peer, b"live").unwrap();
    assert_eq!(m.mmap([base, PAGE, 3, FIXED | 1, rw, 0]), Ok(base));
    assert_eq!(m.vm.read(base, 4).unwrap(), b"live");
    m.vm.write(base, b"sync").unwrap();
    assert_eq!(fixed(&mut m, base, PAGE, 3, fd, 0)[0].0, RELEASE);
    assert_eq!(m.vm.read(base, 4).unwrap(), b"sync");
    m.vm.write(base, b"copy").unwrap();
    assert_eq!(m.vm.read(peer, 4).unwrap(), b"sync");
    assert_eq!(&m.file_data(fd as i32).unwrap()[..4], b"sync");
}

#[test]
fn noreplace_bad_requests_and_noexec_seals_keep_their_normal_checks() {
    let mut root = Store::new();
    let (mut m, name, fd) = setup(&mut root, PAGE);
    let at = m.mmap([0, PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let file = m.file_data(fd as i32).unwrap();
    let flags = FIXED | PRIVATE;
    assert_eq!(m.mmap([at, PAGE, 5, flags | NOREPLACE, fd, 0]), Err(17));
    assert_eq!(m.mmap([at, PAGE, 5, flags, fd, 1]), Err(22));
    assert_eq!(m.mmap([at + 1, PAGE, 5, flags, fd, 0]), Err(22));
    assert_eq!(m.mmap([at, PAGE, 5, flags, u64::MAX, 0]), Err(9));
    for prot in [6, 7] {
        assert_eq!(m.vm.remap_file(at, PAGE, prot, &file, 0), Ok(false));
    }
    let memfd = m.files(319, [name, 2, 0, 0, 0, 0]).unwrap();
    m.files(77, [memfd, PAGE, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.mmap([at, PAGE, 5, flags, memfd, 0]), Err(1));
    assert_eq!(m.vm.read(at, 1).unwrap(), [1]);
    assert!(!m.vm.executable_at(at));
    assert_eq!(fixed(&mut m, at, PAGE, 1, memfd, 0)[0].0, RELEASE);
    assert_eq!(m.vm.protect(at, PAGE, 5), Err(13));
    assert_eq!(fixed(&mut m, at, PAGE, 5, fd, 0)[0].0, RELEASE);
    assert!(m.vm.executable_at(at));
}

#[test]
fn program_aliases_and_locked_subranges_never_qualify() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 2 * PAGE);
    let file = m.file_data(fd as i32).unwrap();
    let base = m.mmap([0, 2 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    m.vm.freeze_program(&file, base, 0, PAGE, 1);
    m.vm.noexec(base + PAGE, PAGE).unwrap();
    let parked = m.vm.fork(1).unwrap();
    assert_eq!(m.vm.remap_file(base, PAGE, 5, &file, 0), Ok(false));
    assert_eq!(
        m.vm.remap_file(base + PAGE, PAGE, 5, &file, PAGE),
        Ok(false)
    );
    assert_eq!(m.vm.remap_file(base, 2 * PAGE, 5, &file, 0), Ok(false));
    assert_eq!(fixed(&mut m, base, PAGE, 3, fd, 0)[0].0, RELEASE);
    m.vm.write(base, b"x").unwrap();
    assert_eq!(parked.read(base, 1).unwrap(), [1]);
    assert_eq!(m.vm.protect(base + PAGE, PAGE, 5), Err(13));
}

#[test]
fn excluded_file_page_is_neither_copied_nor_aliased_and_a_replacement_resets_it() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 3 * PAGE);
    let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let hole = base + PAGE;
    assert_eq!(m.vm.advise(hole, PAGE, 10), Ok(0));
    m.vm.page_probe = Some(record);
    let child = m.vm.fork(1).unwrap();
    m.vm.page_probe = None;
    let ops = CHANGES.take();
    assert!(
        ops.iter()
            .all(|&(_, at, len, _)| at >= hole + PAGE || at + len <= hole)
    );
    assert!(ops.contains(&(ALIAS, base, PAGE, 1)));
    assert!(ops.contains(&(ALIAS, hole + PAGE, PAGE, 1)));
    assert_eq!(child.read(hole, 1), Err(14));
    // Only the two surviving neighbors became shared private snapshots.
    // Replacing the middle page from the exact same file and offset
    // must not preserve the old VMA's DONTFORK bit.
    assert_eq!(fixed(&mut m, hole, PAGE, 1, fd, PAGE)[0].0, RELEASE);
    let fresh = m.vm.fork(2).unwrap();
    assert_eq!(fresh.read(hole, 1).unwrap(), [2]);
    m.vm.protect(base, 3 * PAGE, 3).unwrap();
    m.vm.write(hole + PAGE, &[77]).unwrap();
    assert_eq!(child.read(hole + PAGE, 1).unwrap(), [3]);
    assert_eq!(fresh.read(hole + PAGE, 1).unwrap(), [3]);
}

#[cfg(all(feature = "desktop-profile", not(target_os = "orbita")))]
mod telegram;

#[test]
fn consecutive_private_segments_use_one_version_lookup_per_checked_mapping() {
    let mut root = Store::new();
    let (mut m, _, fd) = setup(&mut root, 16 * PAGE);
    let base = m.mmap([0, 16 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    LOOKUPS.set(0);
    for page in 0..16 {
        let offset = page * PAGE;
        let at = base + offset;
        assert_eq!(fixed(&mut m, at, PAGE, 5, fd, offset), [(PROTECT, at, PAGE, 5)]);
        assert_eq!(m.vm.read(at, 1).unwrap(), [page as u8 + 1]);
        assert!(m.vm.write(at, b"x").is_err());
    }
    assert_eq!(LOOKUPS.get(), 16);
}

#[test]
fn replacing_a_dirty_shared_neighbour_reloads_the_version_after_writeback() {
    let mut root = Store::new();
    let (mut m, name, fd) = setup(&mut root, 3 * PAGE);
    let writable = m.files(2, [name, 2, 0, 0, 0, 0]).unwrap();
    let base = m.mmap([0, 3 * PAGE, 1, PRIVATE, fd, 0]).unwrap();
    let middle = base + PAGE;
    m.mmap([middle, PAGE, 3, FIXED | 1, writable, PAGE]).unwrap();
    m.vm.write(middle, b"dirty").unwrap();
    LOOKUPS.set(0);
    let actions = fixed(&mut m, base, 3 * PAGE, 5, fd, 0);
    assert!(actions.iter().any(|op| op.0 == COMMIT));
    assert_eq!(LOOKUPS.get(), 2);
    assert_eq!(m.vm.read(middle, 5).unwrap(), b"dirty");
    assert_eq!(&m.file_data(fd as i32).unwrap()[PAGE as usize..][..5], b"dirty");
    assert_eq!(m.vm.read(base, 1).unwrap(), [1]);
    assert_eq!(m.vm.read(base + 2 * PAGE, 1).unwrap(), [3]);
    assert!(m.vm.write(middle, b"x").is_err());
}
