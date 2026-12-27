//! Short same-root replies. Never service I/O, synchronization, changes to
//! mappings, thread state or credentials while a process is running.
use orbita_abi::context::linux::{Linux, Reply};

const LIMIT: u16 = 64;

/// Labels and number of successful replies since the last scheduler stop.
/// Rebuild after every full return, including a change of thread or process.
pub struct LocalCalls {
    labels: Linux,
    completed: u16,
}

impl LocalCalls {
    /// Start a bounded sequence at the point where the kernel enters ring 3.
    pub fn new(labels: Linux) -> Self {
        Self {
            labels,
            completed: 0,
        }
    }

    /// Check the operation before copying a register frame.
    pub fn accepts(number: u64) -> bool {
        matches!(number, 39 | 102 | 104 | 107 | 108 | 186 | 228 | 229)
    }

    /// Count successful returns only. A refusal goes to the ordinary handler.
    pub fn completed(&self) -> u16 {
        self.completed
    }

    /// Compute one reply. The kernel must validate the full destination
    /// before writing and return false without modifying it on failure.
    pub fn reply(
        &mut self,
        number: u64,
        args: [u64; 3],
        now: impl FnOnce() -> u64,
        write: impl FnOnce(u64, &[u8; 16]) -> bool,
    ) -> Option<u64> {
        if self.completed == LIMIT || !Self::accepts(number) {
            return None;
        }
        let result = match self.labels.reply(number, args, now)? {
            Reply::Value(value) => value,
            Reply::Time { at, seconds, nanos } => {
                let mut out = [0; 16];
                out[..8].copy_from_slice(&seconds.to_le_bytes());
                out[8..].copy_from_slice(&nanos.to_le_bytes());
                if !write(at, &out) {
                    return None;
                }
                0
            }
            _ => return None,
        };
        self.completed += 1;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{Memory, PAGE};

    #[test]
    fn exact_budget_requires_a_scheduler_stop_and_new_labels() {
        let mut batch = LocalCalls::new(Linux::new(13, 17, 100).unwrap());
        for i in 0..LIMIT {
            let (n, expected) = match i % 4 {
                0 => (39, 13),
                1 => (186, 17),
                2 => (104, 1000),
                _ => (229, 0),
            };
            assert_eq!(
                batch.reply(n, [0; 3], || unreachable!(), |_, _| unreachable!()),
                Some(expected)
            );
        }
        assert_eq!(batch.completed(), LIMIT);
        assert_eq!(
            batch.reply(228, [1, 0, 0], || unreachable!(), |_, _| unreachable!()),
            None
        );
        let mut next = LocalCalls::new(Linux::new(91, 92, 100).unwrap());
        assert_eq!(next.completed(), 0);
        assert_eq!(
            next.reply(186, [0; 3], || unreachable!(), |_, _| unreachable!()),
            Some(92)
        );
    }

    #[test]
    fn timespec_can_cross_a_page_but_never_writes_a_prefix_on_failure() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 300).unwrap());
        let mut m = Memory::default();
        let data = m.allocate(2 * PAGE, PAGE, 3).unwrap();
        let at = data + PAGE - 5;
        m.write(at, &[0xaa; 16]).unwrap();
        m.protect(data + PAGE, PAGE, 1).unwrap();
        assert_eq!(
            batch.reply(228, [1, at, 0], || 1645, |p, v| m.write(p, v).is_ok()),
            None
        );
        assert_eq!(m.read(at, 16).unwrap(), [0xaa; 16]);
        assert_eq!(batch.completed(), 0);
        m.protect(data + PAGE, PAGE, 3).unwrap();
        assert_eq!(
            batch.reply(228, [1, at, 0], || 1645, |p, v| m.write(p, v).is_ok()),
            Some(0)
        );
        assert_eq!(m.word(at).unwrap(), 1);
        assert_eq!(m.word(at + 8).unwrap(), 345_000_000);
        assert_eq!(
            batch.reply(
                229,
                [6, at, 0],
                || unreachable!(),
                |p, v| m.write(p, v).is_ok()
            ),
            Some(0)
        );
        assert_eq!(m.word(at).unwrap(), 0);
        assert_eq!(m.word(at + 8).unwrap(), 1_000_000);
        assert_eq!(batch.completed(), 2);
    }

    #[test]
    fn unrelated_calls_and_unknown_clocks_always_defer_without_touching_memory() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 100).unwrap());
        for n in 0..=512 {
            if !matches!(n, 39 | 102 | 104 | 107 | 108 | 186 | 228 | 229) {
                assert_eq!(
                    batch.reply(n, [0; 3], || unreachable!(), |_, _| unreachable!()),
                    None
                );
            }
        }
        for clock in [0, 5, 8, u64::MAX] {
            assert_eq!(
                batch.reply(228, [clock, 0, 0], || unreachable!(), |_, _| unreachable!()),
                None
            );
        }
        assert_eq!(
            batch.reply(228, [1, 0, 0], || 99, |_, _| unreachable!()),
            None
        );
        assert_eq!(batch.completed(), 0);
    }
}
