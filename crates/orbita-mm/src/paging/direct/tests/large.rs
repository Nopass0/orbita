use super::*;
use crate::paging::{HUGE_ADDR_MASK, PageTableMapper, Virt, cow::CowRegion};

const FIRST: usize = (LAYOUT.base / PAGE_SIZE_2M) as usize;
const END: usize = FIRST + (LAYOUT.size / PAGE_SIZE_2M) as usize;

fn storage(count: usize) -> Source {
    Source(vec![Page([u64::MAX; ENTRIES]); count], Cell::new(0))
}

fn pool_of(regions: &[MemoryRegion]) -> Pool {
    Mutex::new(Some(PersistentFrameAllocator::new(regions, 0, 0)))
}

#[test]
fn three_private_tables_match_all_4096_small_pages_and_filter_the_same_slots() {
    assert_eq!(LAYOUT.base, orbita_abi::APP_BASE);
    assert_eq!(LAYOUT.base + LAYOUT.size, orbita_abi::APP_END);
    let (src, source) = source();
    let before = src.0.clone();
    let mut ram = storage(16);
    let pool = pool_of(&[
        region(&mut ram.0[14..15]),
        region(&mut ram.0[12..13]),
        region(&mut ram.0[13..14]),
        region(&mut ram.0[1..12]),
    ]);
    let large = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    assert_eq!(src.1.get(), 3);
    assert_eq!(
        large.tables,
        [14, 12, 13].map(|i| ram.0[i].0.as_ptr() as u64)
    );
    assert_eq!(large.address(), large.tables[0]);
    assert_eq!(pool.lock().as_ref().unwrap().stats(), (0, 3));
    assert!(large.validate(&ram));
    assert_eq!(ram.1.get(), 3);

    let mut small = Vec::new();
    map_direct_with(&pool, &src, source, LAYOUT, &mut small).unwrap();
    assert_eq!(small.len(), 11);
    assert!(src.0 == before);
    for level in 0..2 {
        let old = ram.frame(small[level]).unwrap();
        let new = ram.frame(large.tables[level]).unwrap();
        assert_eq!(new[0], large.tables[level + 1] | LINK);
        assert_eq!(new[1..], old[1..]);
    }
    let root = ram.frame(large.address()).unwrap();
    assert_eq!(root[arena::SLOT], 0);
    assert_eq!(root[sparse::SLOTS.start], 0);
    let old = ram.frame(small[2]).unwrap();
    let new = ram.frame(large.tables[2]).unwrap();
    assert_eq!(new[..FIRST], old[..FIRST]);
    assert_eq!(new[END..], old[END..]);
    assert_eq!(new[1], PAGE_SIZE_2M | PRESENT | WRITABLE | HUGE);
    for index in FIRST..END {
        let base = index as u64 * PAGE_SIZE_2M;
        let pde = new[index];
        assert_eq!(pde, base | PRESENT | WRITABLE | HUGE);
        assert_eq!(old[index], small[3 + index - FIRST] | LINK);
        let pt = ram.frame(old[index] & ADDR_MASK).unwrap();
        for (slot, &pte) in pt.iter().enumerate() {
            let phys = (pde & HUGE_ADDR_MASK) + (slot * PAGE_SIZE) as u64;
            assert_eq!(pte & ADDR_MASK, phys);
            // The large-page PAT is bit 12. On a 4 KiB page it is bit 7.
            // Both must stay clear, as must PWT, PCD, USER, NX and GLOBAL.
            assert_eq!(pde & !(HUGE_ADDR_MASK | HUGE), pte & !ADDR_MASK);
            assert_eq!(pte & !ADDR_MASK, PRESENT | WRITABLE);
        }
    }
    assert_eq!(ram.0[0].0, [u64::MAX; ENTRIES]);
    assert_eq!(ram.0[15].0, [u64::MAX; ENTRIES]);
    large.release_with(&pool);
    let mut guard = pool.lock();
    let frames = guard.as_mut().unwrap();
    assert_eq!(frames.stats(), (3, 11));
    give_back(frames, &small);
    assert_eq!(frames.stats(), (14, 0));
}

#[test]
fn validation_accepts_only_hardware_changes_and_never_follows_a_substitute() {
    let (mut src, source) = source();
    src.0[0].0[0] |= ACCESSED;
    src.0[1].0[0] |= ACCESSED;
    let mut ram = storage(3);
    let pool = pool_of(&[region(&mut ram.0)]);
    let root = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    assert!(!root.validate(&src));
    for level in 0..3 {
        let slots = if level == 2 { FIRST..END } else { 0..1 };
        for slot in slots {
            let value = ram.0[level].0[slot];
            for bit in 0..64 {
                let mask = 1u64 << bit;
                let allowed = mask == ACCESSED || (level == 2 && mask == DIRTY);
                ram.0[level].0[slot] = value ^ mask;
                ram.1.set(0);
                assert_eq!(
                    root.validate(&ram),
                    allowed,
                    "level={level} slot={slot} bit={bit}"
                );
                assert_eq!(ram.1.get(), if allowed { 3 } else { level + 1 });
                assert_eq!(ram.0[level].0[slot], value ^ mask);
            }
            ram.0[level].0[slot] = value | ACCESSED | if level == 2 { DIRTY } else { 0 };
        }
    }
    assert!(root.validate(&ram));
    root.release_with(&pool);
}

#[test]
fn sdk_restrictions_and_cow_still_reject_the_large_window() {
    let (src, source) = source();
    let mut ram = storage(3);
    let pool = pool_of(&[region(&mut ram.0)]);
    let root = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    let map = PageTableMapper::new(root.address());
    let mut cow = CowRegion::new(LAYOUT).unwrap();
    let before = ram.0.clone();
    for va in [LAYOUT.base, LAYOUT.base + LAYOUT.size - PAGE_SIZE as u64] {
        assert!(
            map.hide_user_pages(&mut ram, Virt(va), PAGE_SIZE as u64)
                .is_none()
        );
        assert!(
            map.deny_execute(&mut ram, Virt(va), PAGE_SIZE as u64)
                .is_none()
        );
        assert!(
            cow.resolve(&mut ram, root.address(), va, 7, |_| panic!())
                .is_none()
        );
    }
    assert!(ram.0 == before);
    root.release_with(&pool);
}

#[test]
fn invalid_geometry_and_bad_source_links_fail_before_any_allocation() {
    let (mut src, source) = source();
    let mut ram = storage(3);
    let pool = pool_of(&[region(&mut ram.0)]);
    let limit = 1 << 30;
    for (base, size) in [
        (0, PAGE_SIZE_2M),
        (LAYOUT.base, 0),
        (LAYOUT.base + PAGE_SIZE as u64, LAYOUT.size),
        (LAYOUT.base, LAYOUT.size - PAGE_SIZE as u64),
        (limit - PAGE_SIZE_2M, 2 * PAGE_SIZE_2M),
        (limit, PAGE_SIZE_2M),
        (u64::MAX - PAGE_SIZE_2M + 1, PAGE_SIZE_2M),
    ] {
        assert!(
            DirectRoot::new_with(&pool, &src, source, UserSpaceLayout { base, size }).is_none()
        );
    }
    for bad in [0, source | 1, source | NO_EXEC, LAYOUT.base] {
        assert!(DirectRoot::new_with(&pool, &src, bad, LAYOUT).is_none());
    }
    assert_eq!(src.1.get(), 0);
    for level in 0..2 {
        let link = src.0[level].0[0];
        for bad in [
            link & !PRESENT,
            link & !USER,
            link & !WRITABLE,
            link | HUGE,
            link | NO_EXEC,
            link | DIRTY,
            link | (1 << 4),
            LINK,
            source | LINK,
            src.0[level].0.as_ptr() as u64 | LINK,
            LAYOUT.base | LINK,
        ] {
            src.0[level].0[0] = bad;
            src.1.set(0);
            assert!(DirectRoot::new_with(&pool, &src, source, LAYOUT).is_none());
            assert_eq!(src.1.get(), level + 1);
        }
        src.0[level].0[0] = link;
    }
    assert_eq!(pool.lock().as_ref().unwrap().cursor(), (0, 0));
    assert!(ram.0.iter().all(|p| p.0 == [u64::MAX; ENTRIES]));

    let last = UserSpaceLayout {
        base: limit - PAGE_SIZE_2M,
        size: PAGE_SIZE_2M,
    };
    src.0[2].0[ENTRIES - 2] = 0x7000 | PRESENT;
    let root = DirectRoot::new_with(&pool, &src, source, last).unwrap();
    assert!(root.validate(&ram));
    assert_eq!(ram.0[2].0[ENTRIES - 2], 0x7000 | PRESENT);
    assert_eq!(
        ram.0[2].0[ENTRIES - 1],
        last.base | PRESENT | WRITABLE | HUGE
    );
    root.release_with(&pool);
}

#[test]
fn every_short_batch_and_source_or_reservation_alias_rolls_back_without_writing() {
    let (src, source) = source();
    let before = src.0.clone();
    for n in 0..DirectRoot::TABLE_COUNT {
        let mut ram = storage(n + 1);
        let pool = pool_of(&[region(&mut ram.0)]);
        let live = pool.lock().as_mut().unwrap().allocate_frame().unwrap();
        ram.0[0].0.fill(13);
        assert!(DirectRoot::new_with(&pool, &src, source, LAYOUT).is_none());
        assert_eq!(ram.0[0].0, [13; ENTRIES]);
        assert!(ram.0[1..].iter().all(|p| p.0 == [u64::MAX; ENTRIES]));
        let mut guard = pool.lock();
        let frames = guard.as_mut().unwrap();
        assert_eq!(frames.stats(), (n as u64, 1));
        assert!(frames.free_frame(live));
    }
    let page = PAGE_SIZE as u64;
    for bad in [
        source,
        source + page,
        source + 2 * page,
        LAYOUT.base,
        LAYOUT.base + LAYOUT.size - page,
    ] {
        let mut ram = storage(2);
        // Invalid firmware descriptor. Even the final frame must be
        // rejected before any address in the batch is dereferenced.
        let alias = MemoryRegion {
            start: PhysAddr(bad),
            len_bytes: page,
            kind: MemoryRegionKind::Usable,
        };
        let pool = pool_of(&[region(&mut ram.0), alias]);
        assert!(DirectRoot::new_with(&pool, &src, source, LAYOUT).is_none());
        assert_eq!(pool.lock().as_ref().unwrap().stats(), (3, 0));
        assert!(ram.0.iter().all(|p| p.0 == [u64::MAX; ENTRIES]));
        assert!(src.0 == before);
    }
}

#[test]
fn damaged_links_cannot_redirect_release_or_reclaim_another_live_root() {
    let (src, source) = source();
    let mut ram = storage(6);
    let pool = pool_of(&[region(&mut ram.0)]);
    let a = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    let b = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    assert!(a.tables.iter().all(|at| !b.tables.contains(at)));
    assert!(a.validate(&ram) && b.validate(&ram));
    let owned = a.tables;
    ram.0[0].0[0] = b.tables[1] | LINK;
    ram.0[1].0[0] = b.tables[2] | LINK;
    ram.0[2].0[FIRST] = b.address() | LINK;
    assert!(!a.validate(&ram));
    let before = ram.0.clone();
    a.release_with(&pool);
    assert!(ram.0 == before);
    {
        let mut guard = pool.lock();
        let frames = guard.as_mut().unwrap();
        assert_eq!(frames.stats(), (3, 3));
        for at in owned {
            assert!(!frames.free_frame(PageFrame {
                start: PhysAddr(at)
            }));
        }
        assert!(b.tables.iter().all(|&at| frames.ledger.owns(at)));
    }
    let c = DirectRoot::new_with(&pool, &src, source, LAYOUT).unwrap();
    assert!(c.tables.iter().all(|at| owned.contains(at)));
    assert!(b.validate(&ram) && c.validate(&ram));
    c.release_with(&pool);
    b.release_with(&pool);
    assert_eq!(pool.lock().as_ref().unwrap().stats(), (6, 0));
}
