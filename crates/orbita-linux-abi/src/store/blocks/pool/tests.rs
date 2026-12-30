use super::*;

#[test]
fn only_live_owners_may_use_the_heap_and_limits_are_independent() {
    let mut pool = Pool {
        test_heap: Some((2, HEADROOM + COST)),
        ..Pool::default()
    };
    assert!(pool.take().is_err());
    assert_eq!(pool.sample.get().counts[Event::MissingOwner as usize], 1);
    assert_eq!(pool.heap.get(), 0);
    pool.allocate = Some(|| Err(FrameRefusal::Reserve));
    let one = pool.take().unwrap();
    assert_eq!(pool.sample.get().counts[Event::ReservedFrames as usize], 1);
    pool.allocate = Some(|| Err(FrameRefusal::Short));
    let two = pool.take().unwrap();
    assert_eq!(pool.sample.get().counts[Event::ShortBatch as usize], 1);
    assert_eq!(pool.heap.get(), 2);
    assert_eq!(pool.live.get(), 0);
    assert!(pool.take().is_err());
    assert_eq!(pool.sample.get().counts[Event::HeapLimit as usize], 1);
    drop(one);
    pool.test_heap = Some((2, HEADROOM + COST - 1));
    assert!(pool.take().is_err());
    assert_eq!(pool.sample.get().counts[Event::HeapReserve as usize], 1);
    drop(two);
    assert_eq!(pool.heap.get(), 0);
}

#[test]
fn scattered_pages_cover_the_entire_group_and_a_short_set_cannot_escape() {
    let mut failed = 0;
    assert!(
        HeapBlock::new(|len| {
            if len == SIZE {
                return None;
            }
            failed += 1;
            (failed < BLOCK_PAGES).then(|| zeroed(len)).flatten()
        })
        .is_none()
    );
    assert_eq!(failed, BLOCK_PAGES);
    let mut data = HeapBlock::new(|len| (len == PAGE).then(|| zeroed(len)).flatten()).unwrap();
    for index in 0..BLOCK_PAGES {
        assert!(data.page(index).iter().all(|b| *b == 0));
        data.page_mut(index).fill(index as u8);
    }
    for index in (0..BLOCK_PAGES).rev() {
        assert!(data.page(index).iter().all(|b| *b == index as u8));
    }
}

#[test]
fn the_per_owner_cap_cannot_be_disabled_by_the_test_allocator() {
    let pool = Pool {
        allocate: Some(|| panic!("no frame request beyond the budget")),
        limit: Some(usize::MAX),
        test_heap: Some((usize::MAX, usize::MAX)),
        ..Pool::default()
    };
    pool.live.set(MAX / SIZE);
    pool.heap.set(MAX / SIZE);
    assert!(pool.take().is_err());
    let sample = pool.sample.get();
    assert_eq!(sample.peaks, [8192, 8192]);
    assert_eq!(sample.counts[Event::PhysicalLimit as usize], 1);
    assert_eq!(sample.counts[Event::HeapLimit as usize], 1);
}

#[test]
fn a_peak_survives_a_release_and_a_retry_in_the_same_edit() {
    let mut pool = Pool {
        allocate: Some(|| Ok(Box::new(HeapBlock::new(zeroed).unwrap()))),
        test_heap: Some((2, HEADROOM + COST)),
        ..Pool::default()
    };
    let first = pool.take().unwrap();
    let second = pool.take().unwrap();
    drop((first, second));
    pool.allocate = Some(|| Err(FrameRefusal::Reserve));
    let retry = pool.take().unwrap();
    assert_eq!(pool.sample.get().peaks, [2, 1]);
    drop(retry);
    pool.allocate = None;
    assert!(pool.take().is_err());
    assert_eq!(pool.sample.get().peaks, [2, 1]);
    assert_eq!((pool.live.get(), pool.heap.get()), (0, 0));
}
