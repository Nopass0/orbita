//! Minimal DNS client messages: A/AAAA/PTR questions and answer extraction.
//! No TCP fallback, EDNS, search domains or caching.

use crate::ipv4::Ipv4Address;

/// Longest host name accepted in a query (wire labels plus dots).
pub const MAX_HOST: usize = 253;

fn encode_name(host: &str, out: &mut [u8]) -> Option<usize> {
    if host.is_empty() || host.len() > MAX_HOST {
        return None;
    }
    let mut used = 0;
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        // Reject bytes that would be read as escapes or compression.
        if !label.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'.') {
            return None;
        }
        if used + 1 + label.len() + 1 > out.len() {
            return None;
        }
        out[used] = label.len() as u8;
        used += 1;
        out[used..used + label.len()].copy_from_slice(label.as_bytes());
        used += label.len();
    }
    out[used] = 0;
    Some(used + 1)
}

/// DNS query types supported by this client.
pub const QTYPE_A: u16 = 1;
pub const QTYPE_PTR: u16 = 12;
pub const QTYPE_AAAA: u16 = 28;

/// Builds an A query for `host`. Returns the packet length.
pub fn build_query(id: u16, host: &str, out: &mut [u8]) -> Option<usize> {
    build_query_type(id, host, QTYPE_A, out)
}

/// Builds a query of `qtype` for `host`. Returns the packet length.
pub fn build_query_type(id: u16, host: &str, qtype: u16, out: &mut [u8]) -> Option<usize> {
    if out.len() < 17 {
        return None;
    }
    out[0..2].copy_from_slice(&id.to_be_bytes());
    out[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // recursion desired
    out[4..6].copy_from_slice(&1u16.to_be_bytes()); // one question
    out[6..12].fill(0); // no answers, authority or additional records
    let name = encode_name(host, &mut out[12..])?;
    let tail = 12 + name;
    if tail + 4 > out.len() {
        return None;
    }
    out[tail..tail + 2].copy_from_slice(&qtype.to_be_bytes()); // QTYPE
    out[tail + 2..tail + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS IN
    Some(tail + 4)
}

/// Reads a possibly compressed name and returns (end offset after the name,
/// IPv4 address if it was the last four A bytes read). Only used to skip
/// names; compression pointers terminate the walk.
fn skip_name(packet: &[u8], mut at: usize) -> Option<usize> {
    let mut hops = 0;
    loop {
        let length = *packet.get(at)?;
        if length == 0 {
            return Some(at + 1);
        }
        if length & 0xC0 == 0xC0 {
            // Compression pointer: two bytes, the name continues elsewhere.
            packet.get(at + 1)?;
            return Some(at + 2);
        }
        at += 1 + length as usize;
        if at > packet.len() {
            return None;
        }
        hops += 1;
        if hops > 128 {
            return None;
        }
    }
}

/// Extracts the first A/IN answer from a response with matching `id`.
pub fn parse_response(id: u16, packet: &[u8]) -> Option<Ipv4Address> {
    if packet.len() < 12 {
        return None;
    }
    if u16::from_be_bytes([packet[0], packet[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 == 0 || flags & 0x000F != 0 {
        return None; // not a response, or an error rcode
    }
    let questions = u16::from_be_bytes([packet[4], packet[5]]);
    let answers = u16::from_be_bytes([packet[6], packet[7]]);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(packet, at)?;
        at += 4; // type and class
        if at > packet.len() {
            return None;
        }
    }
    for _ in 0..answers {
        at = skip_name(packet, at)?;
        let record = packet.get(at..at + 10)?;
        let kind = u16::from_be_bytes([record[0], record[1]]);
        let class = u16::from_be_bytes([record[2], record[3]]);
        let length = u16::from_be_bytes([record[8], record[9]]) as usize;
        at += 10;
        let data = packet.get(at..at + length)?;
        if kind == 1 && class == 1 && length == 4 {
            return Some(Ipv4Address::new([data[0], data[1], data[2], data[3]]));
        }
        at += length;
    }
    None
}

/// Decodes a possibly compressed name into `out` (labels joined by dots).
/// Returns (offset after the name in the packet, decoded length).
fn decode_name(packet: &[u8], start: usize, out: &mut [u8]) -> Option<(usize, usize)> {
    let mut at = start;
    let mut next = None;
    let mut written = 0;
    let mut hops = 0;
    loop {
        let length = *packet.get(at)? as usize;
        if length == 0 {
            if next.is_none() {
                next = Some(at + 1);
            }
            break;
        }
        if length & 0xC0 == 0xC0 {
            let low = *packet.get(at + 1)? as usize;
            let pointer = ((length & 0x3F) << 8) | low;
            if next.is_none() {
                next = Some(at + 2);
            }
            at = pointer;
            hops += 1;
            if hops > 64 {
                return None;
            }
            continue;
        }
        if length > 63 {
            return None;
        }
        let label = packet.get(at + 1..at + 1 + length)?;
        if written != 0 {
            if written >= out.len() {
                return None;
            }
            out[written] = b'.';
            written += 1;
        }
        if written + length > out.len() {
            return None;
        }
        out[written..written + length].copy_from_slice(label);
        written += length;
        at += 1 + length;
        hops += 1;
        if hops > 128 {
            return None;
        }
    }
    Some((next?, written))
}

/// Parses a response and appends matching answers to `out`:
///   A/AAAA: [family, length, address bytes]
///   PTR:    [0, length, name]
/// Returns the encoded byte count (possibly zero for an empty answer), or
/// None for a malformed or unrelated packet.
pub fn parse_records(id: u16, packet: &[u8], qtype: u16, out: &mut [u8]) -> Option<usize> {
    if packet.len() < 12 {
        return None;
    }
    if u16::from_be_bytes([packet[0], packet[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 == 0 || flags & 0x000F != 0 {
        return None;
    }
    let questions = u16::from_be_bytes([packet[4], packet[5]]);
    let answers = u16::from_be_bytes([packet[6], packet[7]]);
    let mut at = 12;
    let mut scratch = [0u8; MAX_HOST];
    for _ in 0..questions {
        let (next, _) = decode_name(packet, at, &mut scratch)?;
        at = next + 4;
        if at > packet.len() {
            return None;
        }
    }
    let mut used = 0;
    for _ in 0..answers {
        let (mut next, _) = decode_name(packet, at, &mut scratch)?;
        let record = packet.get(next..next + 10)?;
        let kind = u16::from_be_bytes([record[0], record[1]]);
        let class = u16::from_be_bytes([record[2], record[3]]);
        let length = u16::from_be_bytes([record[8], record[9]]) as usize;
        next += 10;
        let data = packet.get(next..next + length)?;
        next += length;
        at = next;
        if class != 1 || kind != qtype {
            continue;
        }
        match qtype {
            QTYPE_A if length == 4 => {
                if used + 6 <= out.len() {
                    out[used] = 4;
                    out[used + 1] = 4;
                    out[used + 2..used + 6].copy_from_slice(data);
                    used += 6;
                }
            }
            QTYPE_AAAA if length == 16 => {
                if used + 18 <= out.len() {
                    out[used] = 6;
                    out[used + 1] = 16;
                    out[used + 2..used + 18].copy_from_slice(data);
                    used += 18;
                }
            }
            QTYPE_PTR => {
                if let Some((_, name_length)) = decode_name(packet, next - length, &mut scratch) {
                    if name_length < 256 && used + 2 + name_length <= out.len() {
                        out[used] = 0;
                        out[used + 1] = name_length as u8;
                        out[used + 2..used + 2 + name_length]
                            .copy_from_slice(&scratch[..name_length]);
                        used += 2 + name_length;
                    }
                }
            }
            _ => {}
        }
    }
    Some(used)
}

/// Builds a reverse-lookup name for an IPv4 address: a.b.c.d.in-addr.arpa.
pub fn reverse_name(address: Ipv4Address, out: &mut [u8]) -> Option<usize> {
    let bytes = address.0;
    let mut text = [0u8; 31];
    let mut used = 0;
    for (index, byte) in bytes.iter().rev().enumerate() {
        let value = *byte;
        let mut digits = [0u8; 3];
        let mut count = 0;
        if value >= 100 {
            digits[count] = b'0' + value / 100;
            count += 1;
        }
        if value >= 10 {
            digits[count] = b'0' + (value / 10) % 10;
            count += 1;
        }
        digits[count] = b'0' + value % 10;
        count += 1;
        for digit in &digits[..count] {
            text[used] = *digit;
            used += 1;
        }
        if index != 3 {
            text[used] = b'.';
            used += 1;
        }
    }
    for suffix in b".in-addr.arpa" {
        text[used] = *suffix;
        used += 1;
    }
    if used > out.len() {
        return None;
    }
    out[..used].copy_from_slice(&text[..used]);
    Some(used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn query_encodes_labels_and_question() {
        let mut buffer = [0u8; 64];
        let length = build_query(0x1234, "orbita.test", &mut buffer).unwrap();
        assert_eq!(&buffer[..2], &[0x12, 0x34]);
        assert_eq!(&buffer[2..4], &[0x01, 0x00]);
        assert_eq!(&buffer[4..6], &[0x00, 0x01]);
        assert_eq!(&buffer[12..19], b"\x06orbita");
        assert_eq!(&buffer[19..24], b"\x04test");
        assert_eq!(buffer[24], 0);
        assert_eq!(&buffer[25..27], &[0x00, 0x01]);
        assert_eq!(&buffer[27..29], &[0x00, 0x01]);
        assert_eq!(length, 29);
    }

    #[test]
    fn query_rejects_unusable_names() {
        let mut buffer = [0u8; 64];
        assert!(build_query(1, "", &mut buffer).is_none());
        assert!(build_query(1, "a..b", &mut buffer).is_none());
        assert!(build_query(1, &"x".repeat(64), &mut buffer).is_none());
        assert!(build_query(1, "space name", &mut buffer).is_none());
    }

    #[test]
    fn response_finds_a_record_with_compression() {
        // Header, echoed question, then one compressed A answer.
        let response = vec![
            0x12, 0x34, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            0x06, b'o', b'r', b'b', b'i', b't', b'a', 0x04, b't', b'e', b's', b't', 0x00,
            0x00, 0x01, 0x00, 0x01,
            0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C, 0x00, 0x04,
            10, 0, 2, 2,
        ];
        assert_eq!(parse_response(0x1234, &response), Some(Ipv4Address::new([10, 0, 2, 2])));
        assert_eq!(parse_response(0x1235, &response), None);
    }

    #[test]
    fn response_rejects_errors_and_truncation() {
        let mut response = vec![
            0x12, 0x34, 0x81, 0x83, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse_response(0x1234, &response), None); // NXDOMAIN
        response[3] = 0x80;
        assert_eq!(parse_response(0x1234, &response), None); // no answer
        assert_eq!(parse_response(0x1234, &response[..8]), None); // truncated
    }

    #[test]
    fn aaaa_and_ptr_parsing_and_reverse_names() {
        let aaaa = vec![
            0x12, 0x34, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            0x06, b'o', b'r', b'b', b'i', b't', b'a', 0x04, b't', b'e', b's', b't', 0x00,
            0x00, 0x1c, 0x00, 0x01,
            0xC0, 0x0C, 0x00, 0x1c, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C, 0x00, 0x10,
            0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
        ];
        let mut records = [0u8; 128];
        let used = parse_records(0x1234, &aaaa, QTYPE_AAAA, &mut records).unwrap();
        assert_eq!(used, 18);
        assert_eq!(records[0], 6);
        assert_eq!(records[1], 16);
        assert_eq!(&records[2..6], &[0x20, 0x01, 0x0d, 0xb8]);
        assert_eq!(records[17], 2);

        let ptr = vec![
            0x12, 0x34, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            0x01, b'2', 0x01, b'2', 0x01, b'0', 0x01, b'1', 0x07, b'i', b'n', b'-', b'a',
            b'd', b'd', b'r', 0x04, b'a', b'r', b'p', b'a', 0x00,
            0x00, 0x0c, 0x00, 0x01,
            0xC0, 0x0C, 0x00, 0x0c, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C,
            0x00, 0x0D, 0x06, b'o', b'r', b'b', b'i', b't', b'a',
            0x04, b't', b'e', b's', b't', 0x00,
        ];
        let used = parse_records(0x1234, &ptr, QTYPE_PTR, &mut records).unwrap();
        assert_eq!(used, 2 + 11);
        assert_eq!(&records[2..13], b"orbita.test");

        let mut name = [0u8; 64];
        let length = reverse_name(Ipv4Address::new([10, 0, 2, 2]), &mut name).unwrap();
        assert_eq!(&name[..length], b"2.2.0.10.in-addr.arpa");
    }
}

