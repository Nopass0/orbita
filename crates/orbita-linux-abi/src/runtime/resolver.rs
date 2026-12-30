//! Process-local DNS adapter for ELF libraries that expect resolv.conf.
//! Only UDP questions to the private resolver address reach this adapter.
//! Orbita performs the actual lookup using its configured network stack.
use super::Result;
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use core::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
#[cfg(feature = "tools")]
use std::{collections::VecDeque, net::ToSocketAddrs};
#[cfg(not(feature = "tools"))]
mod native;
#[cfg(not(feature = "tools"))]
pub(super) use native::{Endpoint, Service};

pub(super) const ADDRESS: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 53), 53));
pub(super) const CONFIG: &[u8] =
    b"nameserver 127.0.0.53\noptions single-request timeout:4 attempts:2\n";
const MAX_REPLIES: usize = 8;
const MAX_WIRE_SIZE: usize = 512;

#[cfg(feature = "tools")]
#[derive(Default)]
pub(super) struct Resolver {
    pub(super) connected: bool,
    pub(super) trace: bool,
    replies: VecDeque<Vec<u8>>,
}

#[cfg(feature = "tools")]
impl Resolver {
    pub(super) fn readable(&self) -> bool {
        !self.replies.is_empty()
    }

    pub(super) fn read(&mut self, dest: &mut [u8], peek: bool) -> Result<usize> {
        let packet = self.replies.front().ok_or(11)?;
        let n = dest.len().min(packet.len());
        dest[..n].copy_from_slice(&packet[..n]);
        if !peek {
            self.replies.pop_front();
        }
        Ok(n)
    }

    pub(super) fn request(&mut self, packet: &[u8]) -> Result<u64> {
        if self.replies.len() >= MAX_REPLIES {
            return Err(11);
        }
        let answer = resolve(packet, |name| {
            let lookup = (name, 0).to_socket_addrs();
            if self.trace
                && let Err(error) = &lookup
            {
                println!("elf: DNS lookup failed ({:?})", error.kind());
            }
            lookup
                .ok()
                .map(|records| records.map(|a| a.ip()).take(32).collect())
        })?;
        if self.trace {
            println!(
                "elf: DNS response id={} code={} answers={}",
                u16::from_be_bytes([answer[0], answer[1]]),
                answer[3] & 15,
                u16::from_be_bytes([answer[6], answer[7]])
            );
        }
        self.replies.push_back(answer);
        Ok(packet.len() as u64)
    }
}

// Keep the validated question for the reply. Never pass through a
// caller-supplied OPT record, resolver address or transaction ID upstream.
fn question(q: &[u8]) -> Result<(String, u16, Vec<u8>)> {
    if !(17..=4096).contains(&q.len()) || q[2] & 0xf8 != 0 || q[4..10] != [0, 1, 0, 0, 0, 0] {
        return Err(22);
    }
    let mut name = String::new();
    let mut pos = 12;
    loop {
        let len = *q.get(pos).ok_or(22)? as usize;
        pos += 1;
        if len == 0 {
            break;
        }
        if len > 63 || pos + len > 12 + 254 {
            return Err(22);
        }
        let label = q.get(pos..pos + len).ok_or(22)?;
        if !label
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(22);
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(core::str::from_utf8(label).map_err(|_| 22)?);
        pos += len;
    }
    if name.is_empty() || pos + 4 > q.len() {
        return Err(22);
    }
    let kind = u16::from_be_bytes([q[pos], q[pos + 1]]);
    let class = u16::from_be_bytes([q[pos + 2], q[pos + 3]]);
    let mut answer = q[..pos + 4].to_vec();
    answer[2] = 0x80 | (q[2] & 1);
    answer[3] = 0x80;
    answer[6..12].fill(0);
    if class != 1 || !matches!(kind, 1 | 28) {
        answer[3] |= 4;
    }
    Ok((name, kind, answer))
}

#[cfg(any(feature = "tools", test))]
fn resolve(q: &[u8], lookup: impl FnOnce(&str) -> Option<Vec<IpAddr>>) -> Result<Vec<u8>> {
    let (name, kind, mut answer) = question(q)?;
    if answer[3] & 15 != 0 {
        return Ok(answer);
    }
    let Some(records) = lookup(&name) else {
        // The SDK lookup does not distinguish a missing name from a
        // transient network failure. Avoid poisoning any negative caches.
        answer[3] |= 2;
        return Ok(answer);
    };
    add_records(&mut answer, kind, records);
    Ok(answer)
}

fn add_records(answer: &mut Vec<u8>, kind: u16, records: impl IntoIterator<Item = IpAddr>) {
    let mut seen = Vec::new();
    for record in records {
        if record.is_ipv4() != (kind == 1) || seen.contains(&record) {
            continue;
        }
        let length = if kind == 1 { 4 } else { 16 };
        if answer.len() + 12 + length > MAX_WIRE_SIZE {
            break;
        }
        seen.push(record);
        // Refer to the one validated question. Report a zero TTL because the
        // kernel owns cache lifetime and does not export the remaining TTL.
        answer.extend_from_slice(&[0xc0, 12]);
        answer.extend_from_slice(&[0, kind as u8, 0, 1]);
        answer.extend_from_slice(&[0, 0, 0, 0, 0, length as u8]);
        match record {
            IpAddr::V4(v4) => answer.extend_from_slice(&v4.octets()),
            IpAddr::V6(v6) => answer.extend_from_slice(&v6.octets()),
        }
    }
    answer[7] = seen.len() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    const REQUEST: &[u8] = b"\x12\x34\x01\x00\0\x01\0\0\0\0\0\0\x07Example\x03org\0\0\x01\0\x01";
    #[test]
    fn udp_adapter_preserves_query_and_only_returns_the_requested_address_family() {
        let mut packet = REQUEST.to_vec();
        packet[11] = 1;
        packet.extend_from_slice(&[0, 0, 41, 4, 0, 0, 0, 0, 0, 0, 0]);
        let a = resolve(&packet, |name| {
            assert_eq!(name, "Example.org");
            Some(vec![
                "192.0.2.1".parse().unwrap(),
                "::1".parse().unwrap(),
                "192.0.2.1".parse().unwrap(),
            ])
        })
        .unwrap();
        assert_eq!(&a[..12], &[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(&a[12..REQUEST.len()], &REQUEST[12..]);
        assert_eq!(
            &a[REQUEST.len()..],
            &[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 192, 0, 2, 1]
        );
        let mut ipv6 = REQUEST.to_vec();
        ipv6[REQUEST.len() - 3] = 28;
        let response = resolve(&ipv6, |_| Some(vec!["2001:db8::1".parse().unwrap()])).unwrap();
        assert_eq!(response[7], 1);
        assert_eq!(response.len(), REQUEST.len() + 28);
    }

    #[test]
    fn malformed_queries_do_not_start_resolution_or_create_unbounded_replies() {
        for i in 0..REQUEST.len() {
            assert_eq!(resolve(&REQUEST[..i], |_| panic!()), Err(22));
        }
        let mut q = REQUEST.to_vec();
        q[12] = 0xc0;
        assert_eq!(resolve(&q, |_| panic!()), Err(22));
        let failed = resolve(REQUEST, |_| None).unwrap();
        assert_eq!(failed[3], 0x82);
        #[cfg(feature = "tools")]
        {
            let mut resolver = Resolver::default();
            resolver.replies.push_back(failed);
            let mut buf = [0; 4];
            assert_eq!(resolver.read(&mut buf, true), Ok(4));
            assert_eq!(resolver.read(&mut buf, false), Ok(4));
            assert_eq!(resolver.read(&mut buf, false), Err(11));
        }
    }
}
