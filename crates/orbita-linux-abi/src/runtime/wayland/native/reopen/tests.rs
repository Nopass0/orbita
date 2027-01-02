use super::*;
use crate::store::desktop::file::{DesktopFile, tests::Synthetic};
use core::sync::atomic::Ordering::Relaxed;

const SESSION: Epoch = (8, 14);
const LENGTH: usize = 5 << 20;

fn plan() -> (Arc<Synthetic>, Arc<dyn FileSource>, Arc<Startup>) {
    let source = Synthetic::new(LENGTH);
    let file: Arc<dyn FileSource> = source.clone();
    let mut plan = Startup::new(&file, 4096..8192, 12288..16384, usize::MAX).unwrap();
    plan.enable_blocks(usize::MAX);
    let bytes = [11; 4096];
    for pos in (0..LENGTH).step_by(bytes.len()) {
        plan.collect(pos, &bytes).unwrap();
    }
    (source, file, Arc::new(plan))
}

fn reader(file: &Arc<dyn FileSource>, bytes: &Arc<Startup>) -> DesktopFile {
    let mut input = DesktopFile::open(file.clone()).unwrap();
    input.startup = Some(Arc::downgrade(bytes));
    input
}

fn saved() -> (Arc<Synthetic>, Arc<dyn FileSource>, RecentProgram) {
    let (source, file, bytes) = plan();
    reader(&file, &bytes)
        .visit(12..15, 0, |b| {
            assert_eq!(b, &[11; 3]);
            Ok(())
        })
        .unwrap();
    let old_reader = Arc::downgrade(&bytes);
    let keep = ReadBlocks::from_verified(bytes).unwrap();
    assert!(old_reader.upgrade().is_none());
    (source, file, keep.save(SESSION, 123, usize::MAX).unwrap())
}

#[test]
fn bound_to_exact_file_version_and_desktop_login() {
    let (source, file, recent) = saved();
    assert!(recent.same_file(&file));
    let other = Synthetic::new(LENGTH) as Arc<dyn FileSource>;
    assert!(!recent.same_file(&other));
    assert!(
        recent
            .into_startup(&other, SESSION, 130, usize::MAX)
            .is_none()
    );
    for next in [(9, 14), (8, 15)] {
        let (_, input, recent) = saved();
        assert!(recent.into_startup(&input, next, 130, usize::MAX).is_none());
    }
    assert_eq!(source.totals(), (0, 0));
}

#[test]
fn reopens_only_used_blocks_without_another_program_read() {
    let (source, file, recent) = saved();
    let unit = if cfg!(feature = "source-tcp-slices") {
        256 << 10
    } else {
        2 << 20
    };
    assert_eq!(recent.retained_bytes(), unit);
    let data = recent
        .into_startup(&file, SESSION, 124, usize::MAX)
        .unwrap();
    let input = reader(&file, &data);
    input
        .visit(123..133, 0, |b| {
            assert_eq!(b, &[11; 10]);
            Ok(())
        })
        .unwrap();
    assert_eq!(source.totals(), (0, 0));
    input
        .visit(LENGTH - 3..LENGTH, 0, |b| {
            assert_eq!(b, &[(LENGTH / 4096) as u8; 3]);
            Ok(())
        })
        .unwrap();
    assert_eq!(source.totals(), (1, 3));
    drop(data);
    input
        .visit(123..133, 0, |b| {
            assert_eq!(b, &[1; 10]);
            Ok(())
        })
        .unwrap();
    assert_eq!(source.totals(), (2, 13));
}

#[test]
fn short_lifetime_and_free_heap_checked_before_reuse() {
    let (_, file, recent) = saved();
    assert_eq!(recent.age_ms(122), None);
    assert_eq!(recent.age_ms(123), Some(0));
    assert_eq!(recent.age_ms(123 + MAX_AGE_MS), Some(MAX_AGE_MS));
    assert!(recent.expired(122, usize::MAX));
    assert!(!recent.expired(123, usize::MAX));
    assert!(!recent.expired(122 + MAX_AGE_MS, usize::MAX));
    assert!(recent.expired(123 + MAX_AGE_MS, usize::MAX));
    assert!(recent.expired(125, 0));
    assert!(recent.into_startup(&file, SESSION, 125, 0).is_none());
    let (_, file, data) = plan();
    reader(&file, &data).visit(0..1, 0, |_| Ok(())).unwrap();
    assert!(
        ReadBlocks::from_verified(data)
            .unwrap()
            .save(SESSION, 123, 0)
            .is_none()
    );
}

#[test]
fn no_publication_after_retirement_length_change_or_without_access() {
    let (source, file, recent) = saved();
    source.len.store(LENGTH - 1, Relaxed);
    assert!(
        recent
            .into_startup(&file, SESSION, 200, usize::MAX)
            .is_none()
    );
    let (source, file, recent) = saved();
    source.fail.store(1, Relaxed);
    assert!(file.read_at(0, &mut [0; 3]).is_err());
    assert!(
        recent
            .into_startup(&file, SESSION, 200, usize::MAX)
            .is_none()
    );
    let (_, _, bytes) = plan();
    assert!(ReadBlocks::from_verified(bytes.clone()).is_none());
    assert!(ReadBlocks::from_verified(bytes).is_none());
}
