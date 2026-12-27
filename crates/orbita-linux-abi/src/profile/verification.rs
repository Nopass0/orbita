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

    fn claim(&self) -> Option<usize> {
        if self.failed.load(Ordering::Acquire) {
            return None;
        }
        let size = self.size();
        self.next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                (next < size).then_some((next + BLOCK).min(size))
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
