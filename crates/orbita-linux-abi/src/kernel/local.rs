//! Short same-root replies. Never service I/O, synchronization, changes to
//! mappings, thread state or credentials while a process is running.
use orbita_abi::context::linux::{Linux, Reply};

const LIMIT: u16 = 64;
const SECOND: u64 = 1_000_000_000;

/// Ordinary builds return only the number of successful same-root replies.
#[cfg(not(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome")))]
pub type LocalReplies = u16;

/// The optional scheduling suffix and fault belong to this entry, even if a fault
/// follows a batch of local replies. No task-global last-fault slot.
#[cfg(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LocalReplies {
    count: u16,
    #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
    pub(crate) tail: [u8; 2],
    #[cfg(feature = "source-outcome")]
    pub(crate) fault: [u8; 4],
}

#[cfg(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome"))]
impl LocalReplies {
    /// The second entry can contain the fatal stop even when it completed
    /// no new local replies. Preserve the original count and overflow rules.
    pub fn checked_add(self, next: Self) -> Option<Self> {
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
        let merged = match (self.count, next.count) {
            (0, _) => next,
            (_, 0) => self,
            _ => return None,
        };
        #[cfg(not(any(feature = "repeat-profile", feature = "worker-budget")))]
        let merged = Self { count: self.count.checked_add(next.count)?, ..self };
        #[cfg(feature = "source-outcome")]
        let merged = Self { fault: next.fault, ..merged };
        Some(merged)
    }

    #[cfg(test)]
    pub(crate) fn count_only(count: u16) -> Self {
        Self { count, ..Self::default() }
    }

    /// Accept only the architecture's closed exception categories for a
    /// dynamic stack. The observer may not return a guest-controlled value.
    #[cfg(feature = "source-outcome")]
    pub fn with_exception(mut self, class: [u8; 4]) -> Self {
        self.fault = match class {
            [1..=3 | 6, 0, 0, 1 | 5] | [4 | 5, 1..=3, 1 | 5, 1 | 5] => class,
            _ => [0; 4],
        };
        self
    }

    /// A stopped unresolved image/stack permission check, distinct from
    /// an exception observed by the architecture's fatal CPL3 handler.
    #[cfg(feature = "source-outcome")]
    pub fn with_page_denial(mut self, error: u64) -> Self {
        let access = match error { 4 => 1, 6 => 2, 20 => 3, _ => 0 };
        self.fault = [7, access, 0, 0];
        self
    }
}

/// Labels and number of successful replies since the last scheduler stop.
/// Rebuild after every full return, including a change of thread or process.
pub struct LocalCalls {
    labels: Linux,
    completed: u16,
    #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
    tail: [u8; 2],
}

impl LocalCalls {
    /// Start a bounded sequence at the point where the kernel enters ring 3.
    pub fn new(labels: Linux) -> Self {
        Self {
            labels,
            completed: 0,
            #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
            tail: [0; 2],
        }
    }

    /// Check the operation before copying a register frame.
    pub fn accepts(number: u64) -> bool {
        matches!(
            number,
            39 | 96 | 102 | 104 | 107 | 108 | 186 | 201 | 228 | 229
        )
    }

    /// Did the kernel use its entire reply budget for this entry?
    pub(crate) fn full(completed: u16) -> bool {
        completed == LIMIT
    }

    /// Count successful returns only. A refusal goes to the ordinary handler.
    pub fn completed(&self) -> u16 {
        self.completed
    }

    /// Return the accounting for this stopped entry along with its CPU time.
    pub fn snapshot(&self) -> LocalReplies {
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome"))]
        return LocalReplies {
            count: self.completed,
            #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
            tail: self.tail,
            #[cfg(feature = "source-outcome")]
            fault: [0; 4],
        };
        #[cfg(not(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome")))]
        self.completed
    }

    /// Read the same reply count in ordinary and diagnostic kernels.
    pub fn count(batch: LocalReplies) -> u16 {
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget", feature = "source-outcome"))]
        let batch = batch.count;
        batch
    }

    /// Compute one reply. The kernel supplies the monotonic clock in
    /// nanoseconds. It must validate the full destination
    /// before writing and return false without modifying it on failure.
    pub fn reply(
        &mut self,
        number: u64,
        args: [u64; 3],
        now: impl FnOnce() -> u64,
        write: impl FnOnce(u64, &[u8]) -> bool,
    ) -> Option<u64> {
        let result = self.with_wall(number, args, now, || (super::services()?.wall_ns)(), write);
        // Only successful replies 63 and 64 can form a contiguous ABAB
        // with the following two real traps on the very same worker.
        #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
        if result.is_some() && (LIMIT - 1..=LIMIT).contains(&self.completed) {
            self.tail[usize::from(self.completed - (LIMIT - 1))] =
                u8::try_from(number).unwrap_or_default();
        }
        result
    }

    fn with_wall(
        &mut self,
        number: u64,
        args: [u64; 3],
        now: impl FnOnce() -> u64,
        wall: impl FnOnce() -> Option<u64>,
        write: impl FnOnce(u64, &[u8]) -> bool,
    ) -> Option<u64> {
        if self.completed == LIMIT || !Self::accepts(number) {
            return None;
        }
        // Wall time comes from the same boot service as the slow path.
        // Never consult CMOS or use monotonic time as a substitute here.
        let [a, b, _] = args;
        let reply = match number {
            201 => {
                let seconds = wall()? / SECOND;
                if a != 0 && !write(a, &seconds.to_le_bytes()) {
                    return None;
                }
                self.completed += 1;
                return Some(seconds);
            }
            96 if b == 0 => {
                let t = wall()?;
                if !write(a, &pair(t / SECOND, t % SECOND / 1_000)) {
                    return None;
                }
                self.completed += 1;
                return Some(0);
            }
            228 if a <= 7 => {
                let t = match a {
                    0 | 5 => wall()?,
                    // Process and thread CPU clocks need the owner's totals,
                    // including the current entry and all local replies.
                    2 | 3 => return None,
                    _ => self.labels.elapsed_ns(now())?,
                };
                let fraction = t % SECOND;
                Reply::Time {
                    at: b,
                    seconds: t / SECOND,
                    nanos: if matches!(a, 5 | 6) {
                        fraction / 1_000_000 * 1_000_000
                    } else {
                        fraction
                    },
                }
            }
            _ => self.labels.reply(number, args, || now() / 1_000_000)?,
        };
        let result = match reply {
            Reply::Value(value) => value,
            Reply::Time { at, seconds, nanos } => {
                if !write(at, &pair(seconds, nanos)) {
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

fn pair(seconds: u64, fraction: u64) -> [u8; 16] {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&seconds.to_le_bytes());
    out[8..].copy_from_slice(&fraction.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{Memory, PAGE};

    #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
    #[test]
    fn full_reply_tail_counts_only_successes_and_survives_an_empty_retry() {
        let mut batch = LocalCalls::new(Linux::new(1, 17, 0).unwrap());
        for _ in 0..62 {
            assert_eq!(batch.reply(104, [0; 3], || 0, |_, _| false), Some(1000));
        }
        assert_eq!(batch.snapshot().tail, [0; 2]);
        assert_eq!(batch.reply(228, [1, 8, 0], || 1, |_, _| false), None);
        assert_eq!(batch.reply(39, [0; 3], || 0, |_, _| false), Some(1));
        assert_eq!(batch.reply(186, [0; 3], || 0, |_, _| false), Some(17));
        let full = batch.snapshot();
        assert_eq!(full.tail, [39, 186]);
        assert_eq!(LocalCalls::count(full), LIMIT);
        assert_eq!(batch.reply(104, [0; 3], || 0, |_, _| false), None);
        assert_eq!(batch.snapshot(), full);
        let empty = LocalReplies::default();
        assert_eq!(empty.checked_add(full), Some(full));
        assert_eq!(full.checked_add(empty), Some(full));
        assert_eq!(full.checked_add(full), None);
    }

    #[cfg(feature = "source-outcome")]
    #[test]
    fn fault_is_attached_only_to_the_current_entry_after_any_local_batch() {
        let empty = LocalReplies::default();
        let prior = LocalReplies::count_only(7);
        for raw in [[1, 0, 0, 5], [2, 0, 0, 5], [3, 0, 0, 1],
                    [4, 3, 5, 5], [5, 2, 1, 5], [6, 0, 0, 1]] {
            let end = prior.checked_add(empty.with_exception(raw)).unwrap();
            assert_eq!(LocalCalls::count(end), 7);
            assert_eq!(end.fault, raw);
            assert_eq!(end.checked_add(empty).unwrap().fault, [0; 4]);
        }
        for bad in [[0, 0, 0, 1], [9, 3, 5, 5], [2, 1, 0, 5], [5, 3, 7, 5], [4, 1, 1, 99]] {
            assert_eq!(empty.with_exception(bad), empty);
        }
        assert_eq!(prior.with_page_denial(20).fault, [7, 3, 0, 0]);
        assert_eq!(prior.with_page_denial(u64::MAX).fault, [7, 0, 0, 0]);
        #[cfg(not(any(feature = "repeat-profile", feature = "worker-budget")))]
        assert!(LocalReplies::count_only(u16::MAX).checked_add(prior).is_none());
    }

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
            batch.reply(
                228,
                [1, at, 0],
                || 1_645_086_721,
                |p, v| m.write(p, v).is_ok()
            ),
            None
        );
        assert_eq!(m.read(at, 16).unwrap(), [0xaa; 16]);
        assert_eq!(batch.completed(), 0);
        m.protect(data + PAGE, PAGE, 3).unwrap();
        assert_eq!(
            batch.reply(
                228,
                [1, at, 0],
                || 1_645_086_721,
                |p, v| m.write(p, v).is_ok()
            ),
            Some(0)
        );
        assert_eq!(m.word(at).unwrap(), 1);
        assert_eq!(m.word(at + 8).unwrap(), 345_086_721);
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
    fn wall_seconds_use_one_sample_and_an_optional_unaligned_eight_byte_store() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 0).unwrap());
        let tick = || unreachable!();
        let clock = || Some(4_567_890_123_456_789_123);
        let mut m = Memory::default();
        let data = m.allocate(2 * PAGE, PAGE, 3).unwrap();
        let at = data + PAGE - 3;
        let seconds = 4_567_890_123;
        assert_eq!(
            batch.with_wall(201, [0; 3], tick, clock, |_, _| unreachable!()),
            Some(seconds)
        );
        m.write(at - 1, &[0xaa; 10]).unwrap();
        m.protect(data + PAGE, PAGE, 1).unwrap();
        assert_eq!(
            batch.with_wall(201, [at, 0, 0], tick, clock, |p, v| m.write(p, v).is_ok()),
            None
        );
        assert_eq!(m.read(at - 1, 10).unwrap(), [0xaa; 10]);
        m.protect(data + PAGE, PAGE, 3).unwrap();
        assert_eq!(
            batch.with_wall(201, [at, 0, 0], tick, clock, |p, v| m.write(p, v).is_ok()),
            Some(seconds)
        );
        assert_eq!(m.word(at).unwrap(), seconds);
        assert_eq!(m.read(at - 1, 1).unwrap(), [0xaa]);
        assert_eq!(m.read(at + 8, 1).unwrap(), [0xaa]);
        assert_eq!(batch.completed(), 2);
    }

    #[test]
    fn local_monotonic_and_coarse_share_origin_across_a_second() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 314).unwrap());
        for (sample, secs, nanos) in [
            (314_000_001_u64, 0, 1),
            (1_313_999_999, 0, 999_999_999),
            (1_314_000_021, 1, 21),
        ] {
            for clock in [1, 4, 6, 7] {
                let expected = if clock == 6 {
                    nanos / 1_000_000 * 1_000_000
                } else {
                    nanos
                };
                let mut seen = false;
                let answer = batch.reply(
                    228,
                    [clock, 83, 0],
                    || sample,
                    |at, bytes| {
                        assert_eq!(at, 83);
                        assert_eq!(bytes, pair(secs, expected));
                        seen = true;
                        true
                    },
                );
                assert_eq!(answer, Some(0));
                assert!(seen);
            }
        }
        assert_eq!(batch.completed(), 12);
    }

    #[test]
    fn wall_time_distinguishes_units_falls_back_and_obeys_the_shared_budget() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 0).unwrap());
        let tick = || unreachable!();
        for (number, args, fraction) in [
            (96, [123, 0, 0], 456_789),
            (228, [0, 123, 0], 456_789_123),
            (228, [5, 123, 0], 456_000_000),
        ] {
            assert_eq!(
                batch.with_wall(number, args, tick, || None, |_, _| unreachable!()),
                None
            );
            assert_eq!(
                batch.with_wall(
                    number,
                    args,
                    tick,
                    || Some(23_456_789_123),
                    |at, bytes| {
                        assert_eq!(at, 123);
                        assert_eq!(bytes.len(), 16);
                        assert_eq!(u64::from_le_bytes(bytes[..8].try_into().unwrap()), 23);
                        assert_eq!(u64::from_le_bytes(bytes[8..].try_into().unwrap()), fraction);
                        true
                    }
                ),
                Some(0)
            );
        }
        assert_eq!(
            batch.with_wall(
                96,
                [123, 345, 0],
                tick,
                || unreachable!(),
                |_, _| unreachable!()
            ),
            None
        );
        assert_eq!(
            batch.with_wall(201, [0; 3], tick, || None, |_, _| unreachable!()),
            None
        );
        assert_eq!(batch.completed(), 3);
        for _ in 3..LIMIT {
            assert_eq!(
                batch.with_wall(
                    201,
                    [0; 3],
                    tick,
                    || Some(999_999_999),
                    |_, _| unreachable!()
                ),
                Some(0)
            );
        }
        assert_eq!(
            batch.with_wall(201, [0; 3], tick, || unreachable!(), |_, _| unreachable!()),
            None
        );
    }

    #[test]
    fn unrelated_calls_and_unknown_clocks_always_defer_without_touching_memory() {
        let mut batch = LocalCalls::new(Linux::new(1, 2, 100).unwrap());
        for n in 0..=512 {
            if !matches!(n, 39 | 96 | 102 | 104 | 107 | 108 | 186 | 201 | 228 | 229) {
                assert_eq!(
                    batch.reply(n, [0; 3], || unreachable!(), |_, _| unreachable!()),
                    None
                );
            }
        }
        for clock in [0, 2, 3, 5, 8, u64::MAX] {
            assert_eq!(
                batch.reply(228, [clock, 0, 0], || unreachable!(), |_, _| unreachable!()),
                None
            );
        }
        assert_eq!(
            batch.reply(228, [1, 0, 0], || 99_999_999, |_, _| unreachable!()),
            None
        );
        assert_eq!(batch.completed(), 0);
    }
}
