use super::{Counted, RamFrames, cow_fixture};
use crate::PAGE_SIZE;
use crate::paging::{
    ADDR_MASK, FrameMemory, HUGE, NO_EXEC, PAGE_SIZE_2M, PRESENT, PageTableMapper, Phys, USER,
    UserSpaceLayout, Virt, WRITABLE, index_at, map_direct_user_space,
};
use core::cell::Cell;

const PAGE: u64 = PAGE_SIZE as u64;

#[test]
fn direct_window_validates_all_eight_tables_without_rewriting_hidden_pages() {
    let (mut ram, _, source) = cow_fixture(16);
    let layout = UserSpaceLayout {
        base: 0x1000_0000,
        size: 8 * PAGE_SIZE_2M,
    };
    let root = map_direct_user_space(&mut ram, source, layout).unwrap();
    let map = PageTableMapper::new(root);
    let mut mem = Counted(ram, Cell::new(0), 0);
    map.hide_user_pages(&mut mem, Virt(layout.base), layout.size)
        .unwrap();
    assert_eq!(mem.1.get(), 8 * 4);
    assert_eq!(mem.2, 0);

    // A hidden leaf is legal only for the matching identity address.
    // Even the very last one must still be examined on the read-only path.
    let last = Virt(layout.base + layout.size - PAGE);
    let mut pt = root;
    for level in 0..3 {
        pt = mem.0.frame(pt).unwrap()[index_at(last, level)] & ADDR_MASK;
    }
    mem.0.frame_mut(pt).unwrap()[index_at(last, 3)] ^= PAGE;
    assert!(
        map.hide_user_pages(&mut mem, Virt(layout.base), layout.size)
            .is_none()
    );
    assert_eq!(mem.2, 0);
}

#[test]
fn partial_tables_preserve_neighbors_addresses_and_other_rights_across_each_level() {
    for edge in [PAGE_SIZE_2M, 1 << 30, 1 << 39] {
        let mut ram = RamFrames::new(8);
        let mut map = PageTableMapper::new(ram.alloc_frame().unwrap());
        let addr = |i| Virt(edge - 3 * PAGE + i * PAGE);
        let phys = |i| Phys((16 + i) * PAGE);
        let flags = |i| USER | (1 << 9) | if i % 2 == 0 { WRITABLE } else { NO_EXEC };
        for i in 0..6 {
            map.map_page(&mut ram, addr(i), phys(i), flags(i)).unwrap();
        }
        let mut mem = Counted(ram, Cell::new(0), 0);
        map.deny_execute(&mut mem, addr(1), 4 * PAGE).unwrap();
        assert_eq!(mem.2, 2);
        map.deny_execute(&mut mem, addr(1), 4 * PAGE).unwrap();
        assert_eq!(mem.2, 2);
        map.hide_user_pages(&mut mem, addr(1), 4 * PAGE).unwrap();
        assert_eq!(mem.2, 4);
        for i in 0..6 {
            let original = PRESENT | flags(i);
            let want = if (1..5).contains(&i) {
                (original | NO_EXEC) & !USER
            } else {
                original
            };
            assert_eq!(map.translate(&mem.0, addr(i)), Some((phys(i), want)));
        }
    }
}

#[test]
fn invalid_second_branch_never_changes_the_first_page() {
    let second = Virt(1 << 39);
    let first = Virt(second.0 - PAGE);
    let mut ram = RamFrames::new(8);
    let mut map = PageTableMapper::new(ram.alloc_frame().unwrap());
    for at in [first, second] {
        map.map_page(&mut ram, at, Phys(at.0), USER | WRITABLE)
            .unwrap();
    }
    let mut mem = Counted(ram, Cell::new(0), 0);
    let mut table = map.pml4_frame;
    for level in 0..3 {
        let slot = index_at(second, level);
        let link = mem.0.frame(table).unwrap()[slot];
        for bad in [link & !PRESENT, link & !USER, link | HUGE] {
            mem.0.frame_mut(table).unwrap()[slot] = bad;
            assert!(map.hide_user_pages(&mut mem, first, 2 * PAGE).is_none());
            assert!(map.deny_execute(&mut mem, first, 2 * PAGE).is_none());
            assert_eq!(mem.2, 0);
        }
        mem.0.frame_mut(table).unwrap()[slot] = link;
        table = link & ADDR_MASK;
    }
    let slot = index_at(second, 3);
    let leaf = mem.0.frame(table).unwrap()[slot];
    mem.0.frame_mut(table).unwrap()[slot] = leaf & !PRESENT;
    assert!(map.hide_user_pages(&mut mem, first, 2 * PAGE).is_none());
    assert!(map.deny_execute(&mut mem, first, 2 * PAGE).is_none());
    mem.0.frame_mut(table).unwrap()[slot] = leaf & !USER;
    assert!(map.deny_execute(&mut mem, first, 2 * PAGE).is_none());
    assert_eq!(mem.2, 0);
    map.hide_user_pages(&mut mem, first, 2 * PAGE).unwrap();
    for at in [first, second] {
        assert_eq!(map.translate(&mem.0, at).unwrap().1 & USER, 0);
    }
}

#[test]
fn last_canonical_page_is_accepted_and_invalid_ranges_do_not_walk_tables() {
    let end = 1 << 47;
    let last = Virt(end - PAGE);
    let mut ram = RamFrames::new(4);
    let mut map = PageTableMapper::new(ram.alloc_frame().unwrap());
    map.map_page(&mut ram, last, Phys(last.0), USER).unwrap();
    let mut mem = Counted(ram, Cell::new(0), 0);
    for (start, len) in [
        (last.0, 0),
        (last.0, PAGE - 1),
        (last.0 - 1, PAGE),
        (last.0, 2 * PAGE),
        (u64::MAX - PAGE + 1, PAGE),
    ] {
        assert!(map.hide_user_pages(&mut mem, Virt(start), len).is_none());
        assert!(map.deny_execute(&mut mem, Virt(start), len).is_none());
    }
    assert_eq!((mem.1.get(), mem.2), (0, 0));
    map.deny_execute(&mut mem, last, PAGE).unwrap();
    map.hide_user_pages(&mut mem, last, PAGE).unwrap();
    assert_eq!(
        map.translate(&mem.0, last).unwrap().1 & (NO_EXEC | USER),
        NO_EXEC
    );
}
