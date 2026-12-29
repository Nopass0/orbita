//! Difference of two samples from the same immutable source and launch.
//! Map construction precedes entry. A change to metadata or the extent
//! count would make this interval ambiguous, as would an unreadable clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Payload {
    pub(crate) commands: u64,
    pub(crate) sectors: u64,
    pub(crate) reads: u64,
    pub(crate) bytes: u64,
    pub(crate) wait_ns: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sample {
    pub(crate) metadata: [u64; 3],
    pub(crate) good: bool,
    pub(crate) payload: Payload,
}

impl Sample {
    pub(crate) fn since(self, first: Self) -> Option<Payload> {
        if !first.good || !self.good || first.metadata != self.metadata {
            return None;
        }
        let a = first.payload;
        let b = self.payload;
        Some(Payload {
            commands: b.commands.checked_sub(a.commands)?,
            sectors: b.sectors.checked_sub(a.sectors)?,
            reads: b.reads.checked_sub(a.reads)?,
            bytes: b.bytes.checked_sub(a.bytes)?,
            wait_ns: b.wait_ns.checked_sub(a.wait_ns)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launch_only_reports_its_own_io() {
        let mut a = Sample { metadata: [2, 4, 1], good: true, payload: Payload {
            commands: 3, sectors: 56, reads: 2, bytes: 28031, wait_ns: 97,
        }};
        let mut b = a;
        assert_eq!(a.since(a), Some(Payload::default()));
        b.payload = Payload { commands: 4, sectors: 64, reads: 3, bytes: 32127, wait_ns: 119 };
        assert_eq!(b.since(a), Some(Payload {
            commands: 1, sectors: 8, reads: 1, bytes: 4096, wait_ns: 22,
        }));
        assert_eq!(a.since(b), None);
        b.payload.wait_ns = 96;
        assert_eq!(b.since(a), None);
        a.good = false;
        assert_eq!(a.since(a), None);
    }

    #[test]
    fn a_new_map_or_lost_clock_suppresses_the_entire_observation() {
        let first = Sample { good: true, ..Sample::default() };
        for metadata in [[0, 0, 1], [0, 1, 0], [1, 0, 0]] {
            assert!(Sample { metadata, ..first }.since(first).is_none());
        }
        assert!(Sample::default().since(first).is_none());
        assert!(first.since(Sample::default()).is_none());
    }
}
