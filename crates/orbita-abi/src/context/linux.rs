//! Optional Linux x86-64 convention for CONTEXT_RUN. Only local identity,
//! thread-local storage, clocks and short entropy requests can complete in
//! place. The values in this descriptor grant no access to any OS object.
use super::{HIGH, MAP_BASE};

const FLAG: u64 = 1 << 63;
const LIMIT: u64 = i32::MAX as u64;

/// Caller-visible process and thread numbers. These are labels for results
/// within a private context, never kernel PIDs, file handles or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Linux {
    pid: u32,
    tid: u32,
    origin: u64,
}

/// A possible return from a local operation. The kernel checks destinations
/// in the current page tables and can always defer to a full user stop.
#[derive(Debug, Eq, PartialEq)]
pub enum Reply {
    /// Set only the integer return register.
    Value(u64),
    /// Change this context's thread pointer. Never updates the parent.
    SetFs(u64),
    /// Write one unaligned little-endian word at the given user address.
    GetFs(u64),
    /// Write an unaligned timespec to this context's private memory.
    Time {
        /// Address of the 16-byte result.
        at: u64,
        /// Seconds.
        seconds: u64,
        /// Remainder in nanoseconds.
        nanos: u64,
    },
    /// A short getrandom request, filled by the same OS provider as the SDK.
    Random {
        /// Address of the result.
        at: u64,
        /// Nonzero number of bytes, at most the SDK request limit.
        len: usize,
    },
}

impl Linux {
    /// Encode two positive signed identifiers and the process's monotonic
    /// start time in milliseconds. Use ordinary CONTEXT_RUN when unsupported.
    pub fn new(pid: u64, tid: u64, origin: u64) -> Option<Self> {
        if !(1..=LIMIT).contains(&pid) || !(1..=LIMIT).contains(&tid) {
            return None;
        }
        Some(Self {
            pid: pid as u32,
            tid: tid as u32,
            origin,
        })
    }

    /// The third and fourth arguments of CONTEXT_RUN.
    pub fn words(self) -> (u64, u64) {
        (
            FLAG | u64::from(self.pid) << 32 | u64::from(self.tid),
            self.origin,
        )
    }

    /// Unpack an explicitly tagged request. Other encodings are reserved.
    pub fn decode(tag: u64, origin: u64) -> Option<Self> {
        if tag & FLAG == 0 {
            return None;
        }
        Self::new((tag & !FLAG) >> 32, tag & 0xffff_ffff, origin)
    }

    /// Elapsed nanoseconds relative to the same start encoded in `words`.
    /// A sample before the process origin cannot be used for a short reply.
    pub fn elapsed_ns(self, sample_ns: u64) -> Option<u64> {
        sample_ns.checked_sub(self.origin.checked_mul(1_000_000)?)
    }

    /// Select only calls whose effects are fully local to this context.
    /// Invalid or unsupported arguments always take the ordinary path.
    pub fn reply(self, number: u64, args: [u64; 3], now: impl FnOnce() -> u64) -> Option<Reply> {
        let [a, b, c] = args;
        Some(match number {
            39 => Reply::Value(u64::from(self.pid)),
            186 => Reply::Value(u64::from(self.tid)),
            102 | 104 | 107 | 108 => Reply::Value(1000),
            158 if a == 0x1002 && (b == 0 || (MAP_BASE..HIGH).contains(&b)) => Reply::SetFs(b),
            158 if a == 0x1003 => Reply::GetFs(b),
            228 if matches!(a, 1..=4 | 6 | 7) => {
                let elapsed = now().checked_sub(self.origin)?;
                Reply::Time {
                    at: b,
                    seconds: elapsed / 1000,
                    nanos: elapsed % 1000 * 1_000_000,
                }
            }
            229 if a <= 7 && b == 0 => Reply::Value(0),
            229 if a <= 7 => Reply::Time {
                at: b,
                seconds: 0,
                nanos: if matches!(a, 5 | 6) { 1_000_000 } else { 1 },
            },
            318 if c <= 7 && c & 6 != 6 && b <= crate::nr::RANDOM_MAX as u64 => {
                if b == 0 {
                    Reply::Value(0)
                } else {
                    Reply::Random {
                        at: a,
                        len: b as usize,
                    }
                }
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precise_sample_keeps_submillisecond_ticks_without_changing_wire_units() {
        let label = Linux::new(7, 8, 2_500).unwrap();
        let (tag, start) = label.words();
        assert_eq!(start, 2_500);
        let restored = Linux::decode(tag, start).unwrap();
        assert_eq!(restored.elapsed_ns(2_500_000_007), Some(7));
        assert_eq!(restored.elapsed_ns(2_499_999_999), None);
        assert_eq!(
            Linux::new(1, 1, u64::MAX).unwrap().elapsed_ns(u64::MAX),
            None
        );
    }

    #[test]
    fn only_explicit_local_labels_fit_the_request() {
        for (pid, tid) in [(1, 2), (LIMIT, LIMIT), (31, 1)] {
            let profile = Linux::new(pid, tid, 9876).unwrap();
            let (tag, start) = profile.words();
            assert_eq!(Linux::decode(tag, start), Some(profile));
            assert_eq!(Linux::decode(tag & !FLAG, start), None);
            assert_eq!(
                profile.reply(39, [0; 3], || unreachable!()),
                Some(Reply::Value(pid))
            );
            assert_eq!(
                profile.reply(186, [0; 3], || unreachable!()),
                Some(Reply::Value(tid))
            );
        }
        for (pid, tid) in [(0, 1), (1, 0), (LIMIT + 1, 1), (3, LIMIT + 1)] {
            assert!(Linux::new(pid, tid, 0).is_none());
        }
        assert!(Linux::decode(FLAG, 0).is_none());
        assert!(Linux::decode(u64::MAX, 0).is_none());
    }

    #[test]
    fn file_and_process_operations_stop_and_only_short_local_requests_continue() {
        let p = Linux::new(1, 9, 800).unwrap();
        let reply = |nr, args| p.reply(nr, args, || 1942);
        for nr in [0, 1, 2, 3, 9, 10, 11, 12, 41, 56, 60, 158, 202, 231, 257] {
            assert_eq!(reply(nr, [0; 3]), None);
        }
        assert_eq!(
            reply(228, [1, MAP_BASE, 0]),
            Some(Reply::Time {
                at: MAP_BASE,
                seconds: 1,
                nanos: 142_000_000
            })
        );
        assert_eq!(reply(228, [0, MAP_BASE, 0]), None);
        assert!(p.reply(228, [1, MAP_BASE, 0], || 799).is_none());
        assert_eq!(
            reply(158, [0x1002, MAP_BASE, 0]),
            Some(Reply::SetFs(MAP_BASE))
        );
        for bad in [1, MAP_BASE - 1, HIGH, u64::MAX] {
            assert_eq!(reply(158, [0x1002, bad, 0]), None);
        }
        assert_eq!(
            reply(318, [MAP_BASE, 32, 1]),
            Some(Reply::Random {
                at: MAP_BASE,
                len: 32
            })
        );
        assert_eq!(reply(318, [MAP_BASE, 257, 0]), None);
        assert_eq!(reply(318, [MAP_BASE, 16, 6]), None);
    }
}
