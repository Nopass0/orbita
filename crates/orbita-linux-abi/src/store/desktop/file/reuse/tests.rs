use super::super::{DesktopFile, IO, TEST_ROOT, tests::Synthetic};
use super::*;
use core::sync::atomic::Ordering::Relaxed;

#[test]
fn plan_is_bounded_lazy_and_rejects_low_memory_or_invalid_spans() {
    let raw = Synthetic::new(80 << 20);
    let file: Arc<dyn FileSource> = raw.clone();
    let make = |ro, rw, free| Startup::new(&file, ro, rw, free);
    let ro = 4096..33 << 20;
    let rw = 35 << 20..76 << 20;
    assert!(make(ro.clone(), rw.clone(), MIN_FREE - 1).is_none());
    assert!(make(0..0, 1..2, MIN_FREE).is_none());
    assert!(make(64..512, 256..2048, MIN_FREE).is_none());
    assert!(make(64..512, 512..usize::MAX, MIN_FREE).is_none());
    let mut plan = make(ro.clone(), rw.clone(), MIN_FREE).unwrap();
    assert_eq!(plan.pieces[0].range, ro.start..ro.start + READ_ONLY);
    assert_eq!(plan.pieces[1].range, rw.start..rw.start + WRITABLE);
    assert!(plan.pieces.iter().all(|p| p.bytes.capacity() == 0));
    assert!(plan.collect(usize::MAX, &[42]).is_none());
    assert!(plan.collect(ro.start + 1, &[42]).is_none());
    assert!(!plan.matches(&file));
    assert_eq!(raw.totals(), (0, 0));
}

fn attach() -> (Arc<Synthetic>, Arc<Startup>, DesktopFile) {
    let raw = Synthetic::new(2 << 20);
    let file: Arc<dyn FileSource> = raw.clone();
    let mut plan = Startup::new(&file, 8192..262_144, 270_011..378_905, MIN_FREE).unwrap();
    let mut bytes = alloc::vec![0; 512 << 10];
    for (index, b) in bytes.iter_mut().enumerate() {
        *b = (index / 4096 + 1) as u8;
    }
    for (n, data) in bytes.chunks(65_531).enumerate() {
        plan.collect(n * 65_531, data).unwrap();
    }
    let captured = Arc::new(plan);
    assert!(captured.matches(&file));
    assert!(!captured.matches(&(Synthetic::new(2 << 20) as Arc<dyn FileSource>)));
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&captured));
    (raw, captured, input)
}

#[test]
fn hits_cross_arbitrary_transfer_boundaries_and_misses_read_the_original() {
    let (raw, captured, input) = attach();
    assert_eq!(input.copy(65_535..65_538).unwrap(), [16, 17, 17]);
    assert_eq!(input.copy(270_011..270_012).unwrap(), [66]);
    assert_eq!(input.copy(378_903..378_905).unwrap(), [93, 93]);
    assert_eq!(raw.totals(), (0, 0));
    assert_eq!(input.copy(8191..8193).unwrap(), [2, 3]);
    assert_eq!(input.copy(378_903..378_906).unwrap(), [93, 93, 93]);
    assert_eq!(raw.totals(), (2, 5));
    drop(captured);
    assert_eq!(input.copy(65_535..65_538).unwrap(), [16, 17, 17]);
    assert_eq!(raw.totals(), (3, 8));
}

#[cfg(feature = "source-tcp-cache")]
#[test]
fn complete_file_is_tied_to_its_source_and_owner_until_the_last_lease() {
    let len = blocks::BLOCK.max(1 << 20) + 131_072;
    let raw = Synthetic::new(len);
    let file: Arc<dyn FileSource> = raw.clone();
    let other: Arc<dyn FileSource> = Synthetic::new(len);
    let mut plan = Startup::new(&file, 64..128, 144..201, usize::MAX).unwrap();
    plan.enable_blocks(MIN_FREE + len - 1);
    assert!(!plan.has_blocks());
    plan.enable_blocks(MIN_FREE + len);
    assert!(plan.has_blocks());
    plan.collect(0, &alloc::vec![3; len - 1]).unwrap();
    assert!(!plan.matches(&file));
    plan.collect(len - 1, &[4]).unwrap();
    assert!(!plan.matches(&other));
    assert!(plan.matches(&file));
    let captured = Arc::new(plan);
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&captured));
    assert_eq!(input.copy(len - 2..len).unwrap(), [3, 4]);
    let at = blocks::BLOCK - 65_536;
    #[cfg(feature = "source-r128")]
    assert_eq!(
        input.visit_primary_pair(at..at + 131_072, |_| Ok(())),
        Ok(None)
    );
    assert_eq!(
        input.copy(at..at + 131_072).unwrap(),
        alloc::vec![3; 131_072]
    );
    assert_eq!(raw.totals(), (0, 0));
    drop(captured);
    input.copy(at..at + 64).unwrap();
    assert_eq!(raw.totals(), (1, 64));

    for kind in 0..3 {
        let raw = Synthetic::new(1 << 20);
        let file: Arc<dyn FileSource> = raw.clone();
        let mut plan = Startup::new(&file, 64..128, 144..201, usize::MAX).unwrap();
        plan.enable_blocks(usize::MAX);
        plan.collect(0, &alloc::vec![6; 1 << 20]).unwrap();
        let lease = Arc::new(plan);
        let mut input = DesktopFile::open(file).unwrap();
        input.startup = Some(Arc::downgrade(&lease));
        assert_eq!(input.copy(0..1).unwrap(), [6]);
        match kind {
            0 => TEST_ROOT.set(Some(8192)),
            1 => raw.len.store(2048, Relaxed),
            _ => {
                raw.fail.store(1, Relaxed);
                assert!(raw.read_at(0, &mut [0]).is_err());
                assert!(raw.range_failed());
            }
        }
        assert_eq!(input.copy(0..1).err(), Some(IO));
        assert_eq!(raw.totals(), (usize::from(kind == 2), 0));
        TEST_ROOT.set(Some(4096));
    }
}

#[test]
fn cached_bytes_are_unavailable_after_owner_change_or_media_loss() {
    for kind in 0..3 {
        let (raw, _captured, input) = attach();
        match kind {
            0 => TEST_ROOT.set(Some(8192)),
            1 => raw.len.store(1 << 20, Relaxed),
            _ => {
                raw.fail.store(1, Relaxed);
                assert_eq!(input.copy(0..4), Err(IO));
            }
        }
        assert_eq!(input.copy(65_535..65_538), Err(IO));
        TEST_ROOT.set(Some(4096));
        raw.len.store(2 << 20, Relaxed);
        assert_eq!(input.copy(65_535..65_538), Err(IO));
        assert_eq!(raw.totals().0, usize::from(kind == 2));
    }
}

#[cfg(feature = "source-r128")]
#[test]
fn a_complete_pair_uses_the_window_only_while_the_same_file_is_live() {
    let (raw, captured, input) = attach();
    let copy = || input.visit_primary_pair(131_072..262_144, |x| Ok((x.len(), x[0], x[131_071])));
    assert_eq!(copy(), Ok(Some((131_072, 33, 64))));
    assert_eq!(raw.totals(), (0, 0));
    drop(captured);
    assert_eq!(copy(), Ok(None));
    let (raw, _captured, input) = attach();
    raw.len.store(0, Relaxed);
    assert_eq!(
        input.visit_primary_pair(131_072..262_144, |_| Ok(1)),
        Err(IO)
    );
}

#[test]
fn one_piece_is_borrowed_only_for_exact_hits_without_a_zero_prefix() {
    let (raw, captured, input) = attach();
    let span = 65_536..131_072;
    let expected = captured.get(&span).unwrap();
    input
        .visit(span.clone(), 0, |data| {
            assert!(core::ptr::eq(expected, data));
            Ok(())
        })
        .unwrap();
    assert!(input.scratch.take().is_empty());
    let mut calls = 0;
    let rejected = input.visit::<()>(span.clone(), 0, |_| {
        calls += 1;
        Err(12)
    });
    assert_eq!(rejected, Err(12));
    assert_eq!(calls, 1);
    let span = 88_888..90_009;
    input
        .visit(span.clone(), 19, |data| {
            assert_eq!(&data[..19], &[0; 19]);
            assert_eq!(&data[19..], captured.get(&span).unwrap());
            Ok(())
        })
        .unwrap();
    assert_eq!(raw.totals(), (0, 0));
    drop(captured);
    input.visit(span.clone(), 0, |_| Ok(())).unwrap();
    assert_eq!(raw.totals(), (1, span.len()));
}

#[test]
fn one_piece_never_reaches_the_consumer_after_owner_or_length_change() {
    for owner in [false, true] {
        let (raw, _captured, input) = attach();
        if owner {
            TEST_ROOT.set(Some(8192));
        } else {
            raw.len.store(4096, Relaxed);
        }
        let try_visit = || input.visit::<()>(8192..8193, 0, |_| panic!("stale bytes"));
        assert_eq!(try_visit(), Err(IO));
        TEST_ROOT.set(Some(4096));
        raw.len.store(2 << 20, Relaxed);
        assert_eq!(try_visit(), Err(IO));
        assert_eq!(raw.totals(), (0, 0));
    }
}

#[cfg(feature = "source-tcp-cache")]
#[test]
fn block_seams_are_copied_once_but_contiguous_blocks_are_borrowed() {
    let len = blocks::BLOCK.max(1 << 20) + 65_536;
    let raw = Synthetic::new(len);
    let file: Arc<dyn FileSource> = raw.clone();
    let mut plan = Startup::new(&file, 64..128, 144..201, usize::MAX).unwrap();
    plan.enable_blocks(usize::MAX);
    plan.collect(0, &alloc::vec![2; blocks::BLOCK]).unwrap();
    plan.collect(blocks::BLOCK, &alloc::vec![7; len - blocks::BLOCK])
        .unwrap();
    let held = Arc::new(plan);
    let mut input = DesktopFile::open(file).unwrap();
    input.startup = Some(Arc::downgrade(&held));
    for at in [0, blocks::BLOCK - 65_536, blocks::BLOCK] {
        let span = at..at + 65_536;
        input
            .visit(span.clone(), 0, |data| {
                assert!(core::ptr::eq(data, held.get(&span).unwrap()));
                Ok(())
            })
            .unwrap();
    }
    assert!(input.scratch.take().is_empty());
    input
        .visit(blocks::BLOCK - 1..blocks::BLOCK + 2, 0, |data| {
            assert_eq!(data, [2, 7, 7]);
            Ok(())
        })
        .unwrap();
    assert_eq!(raw.totals(), (0, 0));
}
