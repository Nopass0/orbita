//! Terminal I/O observations from one exec'd process. A fresh image, fork
//! or wait for a different child starts with no inherited observations.
//! No endpoint, pathname, register, descriptor number or file bytes survive.
use core::fmt;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Attempts {
    calls: u16,
    failure: u8,
}

impl Attempts {
    fn observe(&mut self, error: Option<i32>) {
        self.calls = self.calls.saturating_add(1);
        // The first failure survives a successful retry. Exclude arbitrary
        // register values and private control codes from the receipt.
        if self.failure == 0 && let Some(n) = error {
            self.failure = match n {
                1..=133 => n as u8,
                _ => 255,
            };
        }
    }
}

// Only coarse sizes and a closed operation vocabulary leave this module.
// ENOMEM does not necessarily mean that the physical allocator ran out.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Allocation {
    mask: u16,
    first: u8,
    last: u8,
    requested: u16,
    free: u16,
    resident: u16,
    capacity: u16,
    extent: u16,
}

fn mib(bytes: u64) -> u16 {
    bytes.div_ceil(1 << 20).min(u16::MAX as u64) as u16
}

// Match scripts/desktop_failure.py. Read lengths only from size arguments.
// No address, descriptor, socklen pointer or iovec count is a byte length.
fn operation(nr: u64, args: &[u64; 6]) -> (u8, u64) {
    match nr {
        9 if args[3] & 32 != 0 => (1, args[1]),
        9 => (2, args[1]),
        10 => (3, args[1]),
        25 => (4, args[2]),
        28 => (5, args[1]),
        56..=58 | 435 => (6, 0),
        1 | 18 => (7, args[2]),
        20 | 296 | 328 => (8, 0),
        0 | 17 => (9, args[2]),
        76 | 77 => (10, args[1]),
        285 => (11, args[3]),
        41..=55 | 288 | 299 | 307 => (12, 0),
        59 | 322 => (13, 0),
        40 | 275 | 326 => (14, 0),
        _ => (0, 0),
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) struct ToolIo {
    stream: Attempts,
    datagram: Attempts,
    resolver: Attempts,
    trust: Attempts,
    space: Attempts,
    no_space: u16,
    quota: u16,
    read_only: u16,
    allocation: u16,
    detail: Allocation,
    pub(in crate::runtime) blocks: crate::store::blocks::Sample,
    pending_growth: (u16, u16),
    pending: u8,
}

impl ToolIo {
    // Use only a path already resolved by a real open. Classify the lookup
    // now and associate it with the result of this same dispatch.
    pub(in crate::runtime) fn opening(&mut self, path: &str) {
        self.pending = match path {
            "/etc/resolv.conf" => 1,
            "/etc/ssl/certs/ca-certificates.crt" | "/etc/ssl/cert.pem"
            | "/etc/pki/tls/certs/ca-bundle.crt" => 2,
            _ => 0,
        };
    }

    pub(in crate::runtime) fn growth(&mut self, capacity: usize, extent: usize) {
        self.pending_growth = (mib(capacity as u64), mib(extent as u64));
    }

    pub(in crate::runtime) fn allocation_failure(
        &mut self,
        nr: u64,
        args: &[u64; 6],
        resident_kib: u64,
        free: impl FnOnce() -> Option<usize>,
    ) {
        let (kind, size) = operation(nr, args);
        let d = &mut self.detail;
        if d.mask == 0 {
            d.first = kind;
            d.requested = mib(size);
            d.resident = (resident_kib / 1024).min(u16::MAX as u64) as u16;
            d.free = free().map_or(u16::MAX, |n| (n >> 20).min(65534) as u16);
        }
        d.mask |= 1 << kind;
        d.last = kind;
        if d.extent == 0 {
            (d.capacity, d.extent) = self.pending_growth;
        }
    }

    pub(in crate::runtime) fn record(&mut self, nr: u64, a: u64, b: u64, error: Option<i32>) {
        // A vectored write can return partial success after a failed growth.
        // Do not attribute that reserve failure to a later syscall.
        self.pending_growth = (0, 0);
        let open = core::mem::take(&mut self.pending);
        match (nr, a, b & !0x80800, open) {
            (59 | 322, _, _, _) if error.is_none() => *self = Self::default(),
            (41, 2 | 10, 1, _) => self.stream.observe(error),
            (41, 2 | 10, 2, _) => self.datagram.observe(error),
            (2 | 257 | 437, _, _, 1) => self.resolver.observe(error),
            (2 | 257 | 437, _, _, 2) => self.trust.observe(error),
            (137 | 138, _, _, _) => self.space.observe(error),
            _ => {}
        }
        let count = match error {
            Some(28) => &mut self.no_space,
            Some(122) => &mut self.quota,
            Some(30) => &mut self.read_only,
            Some(12) => &mut self.allocation,
            _ => return,
        };
        *count = count.saturating_add(1);
    }
}

impl fmt::Display for ToolIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self == &Self::default() {
            return Ok(());
        }
        f.write_str(" io=")?;
        for item in [self.stream, self.datagram, self.resolver, self.trust, self.space] {
            write!(f, "{}/{}/", item.calls, item.failure)?;
        }
        write!(f, "{}/{}/{}/{}", self.no_space, self.quota, self.read_only, self.allocation)?;
        let d = self.detail;
        if d.mask != 0 {
            write!(f, " oom={}/{}/{}/{}/{}/{}/{}/{}",
                d.mask, d.first, d.last, d.requested, d.free, d.resident, d.capacity, d.extent)?;
        }
        if self.blocks != Default::default() {
            write!(f, " blocks={}/{}", self.blocks.peaks[0], self.blocks.peaks[1])?;
            for count in self.blocks.counts {
                write!(f, "/{count}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn group_peaks_and_reasons_are_aggregate_and_reset_on_successful_exec() {
        use crate::store::blocks::Sample;
        let mut io = ToolIo::default();
        io.blocks.merge(Sample { peaks: [8192, 9], counts: [65535, 1, 0, 0, 0, 0, 0, 0, 0] });
        io.blocks.merge(Sample { peaks: [7, 12], counts: [1, 0, 1, 0, 0, 0, 0, 2, 0] });
        assert!(io.to_string().ends_with(" blocks=8192/12/65535/1/1/0/0/0/0/2/0"));
        io.record(59, 0, 0, Some(13));
        assert_ne!(io.to_string(), "");
        io.record(59, 0, 0, None);
        assert_eq!(io.to_string(), "");
    }

    #[test]
    fn only_ip_requests_and_selected_opens_survive_retries() {
        let mut io = ToolIo::default();
        io.opening("/home/user/private");
        io.record(257, 0, 49177, Some(2));
        io.record(41, 1, 1, Some(97));
        io.record(41, 16, 2, Some(97));
        assert_eq!(io.to_string(), "");
        io.opening("/etc/resolv.conf");
        io.record(257, 0, 49177, Some(2));
        io.record(257, 0, 49177, Some(13));
        io.opening("/etc/ssl/certs/ca-certificates.crt");
        io.record(2, 0, 0, None);
        io.record(41, 2, 0x80802, Some(97));
        io.record(41, 10, 2, Some(13));
        io.record(41, 2, 1, None);
        io.record(137, 0, 0, None);
        io.record(138, 0, 0, Some(9));
        for e in [28, 28, 122, 30, 12] {
            io.record(1, 0, 0, Some(e));
        }
        assert_eq!(io.to_string(), " io=1/0/2/97/1/2/1/0/2/9/2/1/1/1");
    }

    #[test]
    fn bounded_values_reset_only_on_successful_replacement() {
        let mut io = ToolIo::default();
        io.opening("/etc/resolv.conf");
        io.record(41, 2, 1, Some(49177));
        io.record(2, 0, 0, Some(2));
        for _ in 0..=u16::MAX {
            io.record(41, 2, 1, Some(12));
        }
        io.record(59, 0, 0, Some(2));
        assert_eq!(io.to_string(), " io=65535/255/0/0/0/0/0/0/0/0/0/0/0/65535");
        io.record(322, 0, 0, None);
        assert_eq!(io.to_string(), "");
    }

    #[test]
    fn first_allocation_snapshot_and_first_failed_growth_are_independent() {
        let mut io = ToolIo::default();
        io.growth(7, 8);
        io.record(20, 0, 0, None);
        io.allocation_failure(9, &[123456789, (3 << 20) + 1, 0, 32, 0, 0], 2050, || {
            Some((257 << 20) - 1)
        });
        io.record(9, 0, 0, Some(12));
        assert!(io.to_string().ends_with(" oom=2/1/1/4/256/2/0/0"));
        io.growth(64 << 20, (64 << 20) + 4);
        io.allocation_failure(1, &[0; 6], 0, || unreachable!());
        io.record(1, 0, 0, Some(12));
        io.growth(99 << 20, 100 << 20);
        io.allocation_failure(77, &[0; 6], 0, || unreachable!());
        io.record(77, 0, 0, Some(12));
        assert!(io.to_string().ends_with("/3 oom=1154/1/10/4/256/2/64/65"));
        io.record(59, 0, 0, None);
        assert_eq!(io.to_string(), "");
    }

    #[test]
    fn unsupported_and_pointer_fields_are_never_used_as_lengths() {
        for n in [20, 41, 56, 59, 435, u64::MAX] {
            assert_eq!(operation(n, &[u64::MAX; 6]).1, 0);
        }
        assert_eq!(operation(25, &[1, 2, 3, 4, 5, 6]), (4, 3));
        assert_eq!(operation(285, &[1, 2, 3, 4, 5, 6]), (11, 4));
        let mut io = ToolIo::default();
        io.allocation_failure(9, &[0, u64::MAX, 0, 0, 0, 0], u64::MAX, || None);
        io.record(9, 0, 0, Some(12));
        assert!(io.to_string().ends_with(" oom=4/2/2/65535/65535/65535/0/0"));
    }
}
