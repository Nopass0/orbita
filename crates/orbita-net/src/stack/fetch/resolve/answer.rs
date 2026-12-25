//! DNS responses for a single HTTP authority. Match the name, class, type
//! and every alias edge, not just the first A record in the answer section.
use crate::dns::{MAX_HOST, QTYPE_A, QTYPE_AAAA, QTYPE_SOA, parse_soa_minimum};
use alloc::{string::String, vec::Vec};
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const CNAME: u16 = 5;
const MAX_RECORDS: usize = 128;
pub(super) const MAX_ALIASES: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Address(IpAddr, usize, u32),
    Alias(String, usize, u32),
    Empty(u32),
    Missing(u32),
    RetryPlain,
    Truncated,
    Failed,
}

fn short(data: &[u8], pos: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(pos..pos + 2)?.try_into().ok()?))
}

/// Decode a host name, allowing only backward compression references.
/// Labels are checked before joining so a literal '.' inside a single
/// label cannot match a different DNS name.
fn name(data: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut next = None;
    let mut host = String::new();
    let mut limit = data.len();
    for _ in 0..160 {
        let count = *data.get(at)? as usize;
        if count == 0 {
            return Some((host, next.unwrap_or(at + 1)));
        }
        if count & 0xc0 == 0xc0 {
            let target = (short(data, at)? & 0x3fff) as usize;
            if target < 12 || target >= at || at + 2 > limit {
                return None;
            }
            next.get_or_insert(at + 2);
            limit = at;
            at = target;
            continue;
        }
        let end = at + 1 + count;
        if count > 63 || end >= limit {
            return None;
        }
        let label = data.get(at + 1..end)?;
        if !host.is_empty() {
            host.push('.');
        }
        if host.len() + count > MAX_HOST
            || !label.iter().all(|b| b.is_ascii_graphic() && *b != b'.')
        {
            return None;
        }
        host.push_str(core::str::from_utf8(label).ok()?);
        at = end;
    }
    None
}

// RFC 2181 treats values with the high bit set as zero.
fn ttl(data: &[u8], head: usize) -> Option<u32> {
    let value = u32::from_be_bytes(data.get(head + 4..head + 8)?.try_into().ok()?);
    Some(if value <= i32::MAX as u32 { value } else { 0 })
}

/// An NXDOMAIN or NODATA without a usable SOA is still a valid answer
/// for this ticket. Only an authority covering the final name may give
/// it a lifetime, never an unrelated zone or additional-section record.
fn negative_ttl(data: &[u8], mut at: usize, host: &str) -> Option<u32> {
    let count = usize::from(short(data, 8)?);
    if count > MAX_RECORDS {
        return None;
    }
    let mut limit = None;
    for _ in 0..count {
        let (zone, head) = name(data, at)?;
        let begin = head + 10;
        let length = usize::from(short(data, head + 8)?);
        at = begin + length;
        data.get(begin..at)?;
        if short(data, head)? != QTYPE_SOA || short(data, head + 2)? != 1 {
            continue;
        }
        let covers = zone.is_empty()
            || host.eq_ignore_ascii_case(&zone)
            || host
                .get(host.len().saturating_sub(zone.len() + 1)..)
                .and_then(|s| s.strip_prefix('.'))
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(&zone));
        if covers {
            let minimum = parse_soa_minimum(data, begin, length)?;
            let seconds = ttl(data, head)?.min(minimum);
            limit = Some(seconds.min(limit.unwrap_or(u32::MAX)));
        }
    }
    limit
}

enum Data {
    Host(String),
    Address(IpAddr),
}

/// None means an unmatched or malformed datagram. Keep listening on the
/// connected socket until a valid answer arrives or its deadline expires.
pub(super) fn parse(packet: &[u8], id: u16, host: &str, qtype: u16) -> Option<Answer> {
    if packet.len() < 12 || short(packet, 0)? != id {
        return None;
    }
    let flags = short(packet, 2)?;
    if flags & 0xf800 != 0x8000 {
        return None;
    } // response to a standard query
    let rcode = flags & 15;
    let truncated = flags & 0x0200 != 0;
    let retry_plain = matches!(rcode, 1 | 4); // FORMERR, NOTIMP
    if short(packet, 4)? == 0 {
        // Some EDNS-intolerant forwarders only echo the transaction ID.
        // Never accept records on this path.
        return if truncated {
            Some(Answer::Truncated)
        } else if retry_plain {
            Some(Answer::RetryPlain)
        } else {
            None
        };
    }
    if short(packet, 4)? != 1 {
        return None;
    }
    let (question, at) = name(packet, 12)?;
    if !question.eq_ignore_ascii_case(host)
        || short(packet, at)? != qtype
        || short(packet, at + 2)? != 1
    {
        return None;
    }
    if truncated {
        return Some(Answer::Truncated);
    }
    if retry_plain {
        return Some(Answer::RetryPlain);
    }
    if !matches!(rcode, 0 | 3) {
        return Some(Answer::Failed);
    }
    let count = usize::from(short(packet, 6)?);
    if count > MAX_RECORDS {
        return None;
    }
    let mut at = at + 4;
    let mut records = Vec::new();
    for _ in 0..count {
        let (owner, head) = name(packet, at)?;
        let kind = short(packet, head)?;
        let class = short(packet, head + 2)?;
        let begin = head + 10;
        at = begin + usize::from(short(packet, head + 8)?);
        let data = packet.get(begin..at)?;
        if class != 1 {
            continue;
        }
        let value = match kind {
            CNAME => {
                let (alias, end) = name(packet, begin)?;
                if end != at || alias.is_empty() {
                    return None;
                }
                Data::Host(alias)
            }
            QTYPE_A if qtype == QTYPE_A => {
                let bytes: [u8; 4] = data.try_into().ok()?;
                Data::Address(IpAddr::V4(Ipv4Addr::from(bytes)))
            }
            QTYPE_AAAA if qtype == QTYPE_AAAA => {
                let bytes: [u8; 16] = data.try_into().ok()?;
                Data::Address(IpAddr::V6(Ipv6Addr::from(bytes)).to_canonical())
            }
            _ => continue,
        };
        records.push((owner, value, ttl(packet, head)?));
    }
    // Records need not be sorted. Only the answer section can complete
    // resolution. Additional-section glue has no authority over HTTP.
    let mut lifetime = u32::MAX;
    let mut current = host;
    for depth in 0..=MAX_ALIASES {
        let mut next = None;
        let mut resolved = None;
        for (owner, value, seconds) in &records {
            if !owner.eq_ignore_ascii_case(current) {
                continue;
            }
            lifetime = lifetime.min(*seconds);
            match value {
                Data::Host(alias) => {
                    if next.is_some_and(|other: &str| !alias.eq_ignore_ascii_case(other)) {
                        return None;
                    }
                    next = Some(alias.as_str());
                }
                Data::Address(addr) => {
                    resolved.get_or_insert(*addr);
                }
            }
        }
        match (next, resolved) {
            (Some(_), Some(_)) => return None,
            (None, Some(_)) if rcode == 3 => return None,
            (None, Some(addr)) => return Some(Answer::Address(addr, depth, lifetime)),
            (Some(alias), None) => current = alias,
            (None, None) if rcode == 3 => {
                let seconds = negative_ttl(packet, at, current).unwrap_or(0);
                return Some(Answer::Missing(seconds.min(lifetime)));
            }
            (None, None) if depth > 0 => {
                return Some(Answer::Alias(String::from(current), depth, lifetime));
            }
            (None, None) => {
                return Some(Answer::Empty(
                    negative_ttl(packet, at, current).unwrap_or(0),
                ));
            }
        }
    }
    Some(Answer::Failed)
}
