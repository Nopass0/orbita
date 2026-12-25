//! The gateway DNS address asks the host's configured resolver for A or
//! AAAA records. Explicit nameserver addresses stay in ordinary UDP/TCP flows.
use super::ROUTER;
use std::{
    io,
    net::{IpAddr, ToSocketAddrs},
};

fn word(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(buf.get(at..at + 2)?.try_into().ok()?))
}

#[derive(Debug)]
pub(super) struct Question {
    packet: Vec<u8>,
    name: String,
    kind: u16,
}

impl Question {
    pub(super) fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() > 1472
            || raw.len() < 17
            || word(raw, 2)? & 0xf800 != 0
            || word(raw, 4)? != 1
            || word(raw, 6)? != 0
            || word(raw, 8)? != 0
        {
            return None;
        }
        let mut offset = 12;
        let mut name = String::new();
        loop {
            let size = *raw.get(offset)? as usize;
            offset += 1;
            if size == 0 {
                break;
            }
            if size > 63 || offset + size - 12 > 254 {
                return None;
            }
            let label = raw.get(offset..offset + size)?;
            if !label
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return None;
            }
            name.push_str(std::str::from_utf8(label).ok()?);
            name.push('.');
            offset += size;
        }
        if name.is_empty() || word(raw, offset + 2)? != 1 {
            return None;
        }
        let kind = word(raw, offset)?;
        Some(Self {
            packet: raw.get(..offset + 4)?.to_vec(),
            name,
            kind,
        })
    }

    pub(super) fn answer(self, host_loopback: bool) -> Vec<u8> {
        if host_loopback && self.name.eq_ignore_ascii_case("host.orbita.test.") {
            return self.reply(Ok(vec![ROUTER.into()]));
        }
        if !matches!(self.kind, 1 | 28) {
            return self.reply(Ok(Vec::new()));
        }
        // Fully qualified to avoid suffix searches for guest-provided names.
        let addresses = (self.name.as_str(), 0)
            .to_socket_addrs()
            .map(|answers| answers.take(32).map(|addr| addr.ip()).collect());
        self.reply(addresses)
    }

    fn reply(self, addresses: io::Result<Vec<IpAddr>>) -> Vec<u8> {
        let mut out = self.packet;
        out[2] = 0x80 | (out[2] & 1); // Response with the original RD bit, no claim of AD.
        out[3] = 0x80;
        out[6..12].fill(0);
        let mut seen = Vec::new();
        match addresses {
            Ok(addresses) => {
                for ip in addresses {
                    let len = match (self.kind, ip) {
                        (1, IpAddr::V4(_)) => 4,
                        (28, IpAddr::V6(_)) => 16,
                        _ => continue,
                    };
                    if out.len() + 12 + len > 512 || seen.len() >= 8 {
                        break;
                    }
                    if seen.contains(&ip) {
                        continue;
                    }
                    seen.push(ip);
                    out.extend_from_slice(&[0xc0, 12]);
                    out.extend_from_slice(&self.kind.to_be_bytes());
                    out.extend_from_slice(&[0, 1, 0, 0, 0, 30, 0, len as u8]);
                    match ip {
                        IpAddr::V4(a) => out.extend_from_slice(&a.octets()),
                        IpAddr::V6(a) => out.extend_from_slice(&a.octets()),
                    }
                }
            }
            Err(e) => {
                // Do not cache temporary resolver failures as missing names.
                let missing = matches!(e.kind(), io::ErrorKind::NotFound)
                    || matches!(e.raw_os_error(), Some(11001) | Some(-2));
                out[3] |= if missing { 3 } else { 2 };
            }
        }
        out[7] = seen.len() as u8;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const Q:&[u8]=b"\x12\x34\x01\x20\0\x01\0\0\0\0\0\x01\x04host\x06orbita\x04test\0\0\x01\0\x01\0\0\x29\x10\0\0\0\0\0\0\0";
    #[test]
    fn strips_edns_without_faking_authenticated_dns() {
        let answer = Question::parse(Q).unwrap().answer(true);
        assert_eq!(&answer[..12], b"\x12\x34\x81\x80\0\x01\0\x01\0\0\0\0");
        assert_eq!(answer[answer.len() - 4..], ROUTER.octets());
        let failed = Question::parse(Q)
            .unwrap()
            .reply(Err(io::ErrorKind::TimedOut.into()));
        assert_eq!(failed[3], 0x82);
    }
    #[test]
    fn malformed_questions_are_not_forwarded() {
        for n in 0..Q.len() - 11 {
            assert!(Question::parse(&Q[..n]).is_none());
        }
        for (at, value) in [(2, 128), (5, 2), (7, 1), (12, 192), (13, b'/'), (13, 0)] {
            let mut q = Q.to_vec();
            q[at] = value;
            assert!(Question::parse(&q).is_none());
        }
    }
}
