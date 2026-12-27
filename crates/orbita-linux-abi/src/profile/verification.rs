//! Independent, bounded integrity checks over a single immutable snapshot.
//! A reservation advances only the work cursor. Mounting requires the sum
//! of the lengths of *successfully verified* disjoint blocks to match
//! the size pinned by the table. No worker has access to a user mapping.
use super::{BLOCK, Telegram};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Shared verification of one profile. A dropped or delayed claim can
/// never make an incomplete profile appear ready. A failed block poisons
/// this job but not any independent verification of a new allocation.
pub struct Verification {
    image: Telegram,
    next: AtomicUsize,
    accepted: AtomicUsize,
    failed: AtomicBool,
}

impl Verification {
    /// Retain the exact version and reuse its previously verified prefix.
    pub fn new(image: &Telegram) -> Self {
        Self {
            image: image.clone(),
            next: AtomicUsize::new(image.checked),
            accepted: AtomicUsize::new(image.checked),
            failed: AtomicBool::new(false),
        }
    }

    fn size(&self) -> usize {
        self.image.volume.len() - self.image.first
    }

    /// Number of work items not yet claimed. This is a scheduling hint
    /// only. A value of zero includes jobs with checks still in progress.
    pub fn unclaimed(&self) -> usize {
        (self.size() - self.next.load(Ordering::Relaxed)).div_ceil(BLOCK)
    }

    /// Match the exact immutable boot snapshot, never just a length or name.
    pub fn matches(&self, source: &Telegram) -> bool {
        self.image.matches(&source.volume)
    }

    /// At least two blocks have not been claimed, and no known mismatch.
    /// This hint never reserves a block or signals readiness to mount.
    pub fn has_spare(&self) -> bool {
        self.unclaimed() > 1 && !self.failed.load(Ordering::Acquire)
    }

    /// Help only if the launch thread can still claim the final block.
    /// The reservation and last-block guard use the same atomic update.
    pub fn check_spare(&self) -> bool {
        self.reserve(BLOCK).is_some_and(|at| self.verify(at))
    }

    fn claim(&self) -> Option<usize> {
        self.reserve(0)
    }

    fn reserve(&self, leave: usize) -> Option<usize> {
        if self.failed.load(Ordering::Acquire) {
            return None;
        }
        let size = self.size();
        self.next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                (size - next > leave).then_some((next + BLOCK).min(size))
            })
            .ok()
    }

    fn verify(&self, at: usize) -> bool {
        let Ok(n) = self.image.check_at(at) else {
            self.failed.store(true, Ordering::Release);
            return false;
        };
        self.accepted.fetch_add(n, Ordering::Release);
        true
    }

    /// Check at most one 256 KiB block. False indicates that this caller
    /// should yield. Use [Self::finish] to distinguish failure, waiting
    /// for the last worker and successful completion.
    pub fn check_one(&self) -> bool {
        self.claim().is_some_and(|at| self.verify(at))
    }

    /// Percentage of verified bytes. Excludes claims still in progress.
    pub fn percent(&self) -> u8 {
        (self.accepted.load(Ordering::Acquire) as u64 * 100 / self.size() as u64) as u8
    }

    /// Return the original version with a complete verification cursor.
    /// No pending claim can contribute until it has checked its whole range.
    pub fn finish(&self) -> Result<Option<Telegram>, &'static str> {
        if self.failed.load(Ordering::Acquire) {
            return Err("profile data verification failed");
        }
        let size = self.size();
        if self.accepted.load(Ordering::Acquire) != size {
            return Ok(None);
        }
        let mut complete = self.image.clone();
        complete.checked = size;
        Ok(Some(complete))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use alloc::sync::Arc;
    use sha2::{Digest, Sha256};

    fn image(size: usize, damage: Option<usize>) -> Telegram {
        let mut body = vec![0; size];
        for (i, piece) in body.chunks_mut(BLOCK).enumerate() {
            piece.fill(i as u8 + 1);
        }
        let mut file = b"ORBRDY01".to_vec();
        file.extend_from_slice(&(size as u64).to_le_bytes());
        file.extend_from_slice(&[0x97; 32]);
        for piece in body.chunks(BLOCK) {
            file.extend_from_slice(&Sha256::digest(piece));
        }
        let pin = format!("{size} {:x}", Sha256::digest(&file));
        if let Some(at) = damage {
            body[at] ^= 1;
        }
        file.extend_from_slice(&body);
        Telegram::begin(Arc::new(file), &pin).unwrap()
    }

    #[test]
    fn idle_prefix_reuses_only_verified_whole_blocks_of_the_same_version() {
        let source = image(2 * BLOCK + 512, None);
        for (slices, blocks) in [(0, 0), (1, 0), (31, 0), (32, 1), (63, 1), (64, 2), (70, 2)] {
            let mut work = crate::profile::IdlePrefix::new(&source);
            for ordinal in 1..=slices {
                assert_eq!(work.advance(), ordinal < 64);
            }
            let mut session = source.clone();
            assert_eq!(work.transfer(&mut session), blocks);
            assert_eq!(session.checked, blocks * BLOCK);
            assert!(!session.complete());
            assert!(session.mount().is_err());
            while !session.check_block().unwrap() {}
            assert!(session.complete());
        }
        let mut work = crate::profile::IdlePrefix::new(&source);
        while work.advance() {}
        let mut replaced = image(2 * BLOCK + 512, None);
        assert_eq!(work.transfer(&mut replaced), 0);
        assert_eq!(replaced.checked, 0);
        assert_eq!(source.checked, 0);
    }

    #[test]
    fn idle_corruption_is_never_skipped_by_launch() {
        for at in [0, BLOCK - 1, BLOCK, BLOCK + 811, 2 * BLOCK - 1, 2 * BLOCK + 511] {
            let mut source = image(2 * BLOCK + 512, Some(at));
            let mut work = crate::profile::IdlePrefix::new(&source);
            while work.advance() {}
            assert!(!work.advance());
            assert_eq!(work.transfer(&mut source), at / BLOCK);
            assert!(source.check_block().is_err());
            assert!(!source.complete());
            assert!(source.mount().is_err());
        }
    }

    #[test]
    fn single_block_and_existing_progress_are_never_overwritten() {
        for size in [512, BLOCK, 2 * BLOCK] {
            let mut source = image(size, None);
            let mut work = crate::profile::IdlePrefix::new(&source);
            while work.advance() {}
            assert_eq!(work.transfer(&mut source), usize::from(size > BLOCK));
            let mut late = crate::profile::IdlePrefix::new(&source);
            assert!(!late.advance());
            assert!(source.check_block().unwrap());
            assert_eq!(late.transfer(&mut source), 0);
            assert!(source.complete());
        }
    }

    #[test]
    fn parallel_idle_callbacks_leave_the_last_block_to_the_launch_thread() {
        let source = image(7 * BLOCK + 512, None);
        let work = Verification::new(&source);
        assert!(work.matches(&source.clone()));
        assert!(!work.matches(&image(7 * BLOCK + 512, None)));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| while work.check_spare() {});
            }
        });
        assert!(!work.has_spare());
        assert_eq!(work.unclaimed(), 1);
        assert!(work.finish().unwrap().is_none());
        assert!(!work.check_spare());
        assert!(work.check_one());
        assert!(work.finish().unwrap().unwrap().complete());
    }

    #[test]
    fn bad_idle_block_poisons_only_its_own_parallel_job() {
        let damaged = image(3 * BLOCK, Some(BLOCK - 1));
        let work = Verification::new(&damaged);
        assert!(work.has_spare());
        assert!(!work.check_spare());
        assert!(!work.has_spare());
        assert!(!work.check_one());
        assert!(work.finish().is_err());
        let next = image(3 * BLOCK, None);
        let fresh = Verification::new(&next);
        assert!(!work.matches(&next));
        assert!(fresh.check_spare());
        assert!(fresh.check_spare());
        assert!(!fresh.check_spare());
        assert_eq!(fresh.unclaimed(), 1);
        assert!(fresh.check_one());
        assert!(fresh.finish().unwrap().is_some());
    }

    #[test]
    fn finishing_out_of_order_never_releases_an_unchecked_prefix() {
        let source = image(2 * BLOCK + 512, None);
        let work = Verification::new(&source);
        assert_eq!(work.unclaimed(), 3);
        let first = work.claim().unwrap();
        assert_eq!(work.unclaimed(), 2);
        assert_eq!(first, 0);
        assert!(work.check_one());
        assert!(work.check_one());
        assert!(!work.check_one());
        assert_eq!(work.unclaimed(), 0);
        assert_eq!(work.percent(), 50);
        assert!(work.finish().unwrap().is_none());
        assert!(work.verify(first));
        let done = work.finish().unwrap().unwrap();
        assert_eq!(work.percent(), 100);
        assert!(done.complete());
        assert!(done.matches(&source.volume));
        assert!(!source.complete());
        assert!(!Verification::new(&done).check_one());
    }

    #[test]
    fn failure_is_sticky_even_if_another_worker_finishes_after_it() {
        let source = image(BLOCK + 512, Some(BLOCK + 511));
        let work = Verification::new(&source);
        let first = work.claim().unwrap();
        assert!(!work.check_one());
        assert!(work.finish().is_err());
        assert!(work.verify(first));
        assert!(!work.check_one());
        assert!(work.percent() < 100);
        assert!(work.finish().is_err());
        assert!(source.mount().is_err());
    }

    #[test]
    fn concurrent_workers_share_only_unchecked_blocks_then_return_the_exact_version() {
        let mut source = image(9 * BLOCK + 512, None);
        assert_eq!(source.check_block(), Ok(false));
        let work = Verification::new(&source);
        let claimed = std::thread::scope(|threads| {
            let jobs: Vec<_> = (0..4)
                .map(|_| {
                    threads.spawn(|| {
                        let mut n = 0;
                        while work.check_one() {
                            n += 1;
                        }
                        n
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap()).sum::<usize>()
        });
        assert_eq!(claimed, 9);
        let done = work.finish().unwrap().unwrap();
        assert!(done.complete());
        assert!(done.matches(&source.volume));
        assert!(!done.matches(&Arc::new((*source.volume).clone())));
        assert_eq!(source.percent(), 11);
    }
}
