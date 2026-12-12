//! Minimal DNS client messages: one A question and answer extraction.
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

/// Builds an A query for `host`. Returns the packet length.
pub fn build_query(id: u16, host: &str, out: &mut [u8]) -> Option<usize> {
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
    out[tail..tail + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE A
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
}
