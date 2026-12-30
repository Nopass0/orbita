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

    pub(in crate::runtime) fn record(&mut self, nr: u64, a: u64, b: u64, error: Option<i32>) {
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
        write!(f, "{}/{}/{}/{}", self.no_space, self.quota, self.read_only, self.allocation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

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
}
