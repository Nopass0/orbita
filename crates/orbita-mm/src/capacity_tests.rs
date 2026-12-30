//! Differential checks against a complete walk of the firmware ranges.
//! Only address metadata is issued. No synthetic page is dereferenced.
use super::*;

const P: u64 = PAGE_SIZE as u64;

fn usable(start: u64, len_bytes: u64) -> MemoryRegion {
    MemoryRegion {
        start: PhysAddr(start),
        len_bytes,
        kind: MemoryRegionKind::Usable,
    }
}

fn scan(pool: &PersistentFrameAllocator) -> u64 {
    // Count whole page numbers with wide arithmetic, including a descriptor
    // that ends in the final, unusable partial page of the address space.
    let mut total = pool.free_frames;
    for i in pool.region_index..pool.region_count {
        let r = pool.regions[i];
        if r.kind != MemoryRegionKind::Usable {
            continue;
        }
        let cursor = if i == pool.region_index { pool.next_addr } else { 0 };
        let first = u128::from(r.start.0.max(cursor)).div_ceil(P.into()).max(1);
        let last = (u128::from(r.start.0) + u128::from(r.len_bytes)) / u128::from(P);
        total += last.saturating_sub(first) as u64;
    }
    total
}

#[test]
fn counts_match_full_walk_during_mixed_batches_recycling_and_exhaustion() {
    let regions = core::array::from_fn::<_, MAX_PERSISTENT_REGIONS, _>(|i| {
        let mut r = usable(i as u64 * 13 * P + i as u64 % 3, i as u64 % 11 * P + 7);
        if i % 5 == 1 {
            r.kind = MemoryRegionKind::Acpi;
        }
        r
    });
    for start in [0, 1, 2, 37, 191, 255, 256, usize::MAX] {
        let cursor = regions.get(start).map_or(0, |r| r.start.0 + P + 7);
        let mut pool = PersistentFrameAllocator::new(&regions, start, cursor);
        assert_eq!(pool.available(), scan(&pool));
        for n in [1, 3, 19, 35, 64, 8, 0, 17, 511, 512, 512, 32, 1] {
            let mut out = [0; 512];
            let prior = pool.available();
            let got = pool.take_batch(&mut out[..n]);
            assert_eq!(got, n.min(prior as usize));
            assert_eq!(pool.available(), prior - got as u64);
            assert_eq!(pool.available(), scan(&pool));
            for &addr in out[..got].iter().step_by(7) {
                let page = PageFrame { start: PhysAddr(addr) };
                assert!(pool.free_frame(page));
                assert!(!pool.free_frame(page));
                assert_eq!(pool.available(), scan(&pool));
            }
        }
    }
}

#[test]
fn top_partial_page_never_wraps_or_hides_later_descriptors() {
    let regions = [
        usable(0, P),
        usable(u64::MAX - 15, 15),
        usable(u64::MAX - P * 2, P * 2),
        usable(P * 9, P),
    ];
    let mut pool = PersistentFrameAllocator::new(&regions, 0, 0);
    assert_eq!(pool.available(), 2);
    assert_eq!(pool.bump().unwrap().start.0, u64::MAX - 2 * P + 1);
    assert_eq!(pool.available(), 1);
    assert_eq!(pool.bump().unwrap().start.0, P * 9);
    assert_eq!(pool.available(), 0);
    assert_eq!(pool.bump(), None);
    assert_eq!(pool.available(), scan(&pool));
}
