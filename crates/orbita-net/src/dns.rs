//! DNS client messages: A/AAAA/PTR questions with EDNS0, response outcome
//! parsing (including truncation for TCP fallback), IPv4/IPv6 reverse names
//! and RFC 6724-style address ordering.

use alloc::vec::Vec;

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
pub const QTYPE_SOA: u16 = 6;
pub const QTYPE_PTR: u16 = 12;
pub const QTYPE_AAAA: u16 = 28;
/// DNSSEC record types (parsed structurally, not cryptographically validated).
pub const QTYPE_DS: u16 = 43;
pub const QTYPE_RRSIG: u16 = 46;
pub const QTYPE_NSEC: u16 = 47;
pub const QTYPE_DNSKEY: u16 = 48;
pub const QTYPE_NSEC3: u16 = 50;
/// EDNS0 OPT pseudo-record type.
pub const QTYPE_OPT: u16 = 41;
/// UDP payload size advertised in the OPT record.
pub const EDNS_UDP_SIZE: u16 = 1232;
/// DNSSEC OK bit in the OPT TTL flags field.
pub const EDNS_DO: u16 = 0x8000;
/// EDNS option codes.
pub const EDNS_OPTION_NSID: u16 = 3;
pub const EDNS_OPTION_CLIENT_SUBNET: u16 = 8;
pub const EDNS_OPTION_COOKIE: u16 = 10;
pub const EDNS_OPTION_PADDING: u16 = 12;

/// One decoded EDNS option (code + opaque payload).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdnsOption {
    pub code: u16,
    pub data: Vec<u8>,
}

/// Parsed EDNS0 OPT record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdnsInfo {
    pub udp_size: u16,
    pub extended_rcode: u8,
    pub version: u8,
    pub dnssec_ok: bool,
    pub options: Vec<EdnsOption>,
}

impl EdnsInfo {
    /// Returns the payload of the first option with `code`, if present.
    pub fn option(&self, code: u16) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|option| option.code == code)
            .map(|option| option.data.as_slice())
    }
}

/// Detailed response parsing result used for caching and diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseDetails {
    pub outcome: QueryOutcome,
    /// Negative cache TTL derived from an authority SOA (min of RR TTL and
    /// SOA MINIMUM). Present only when such an SOA was parsed.
    pub negative_ttl: Option<u32>,
    /// Parsed EDNS0 OPT record, when the response carried one.
    pub edns: Option<EdnsInfo>,
    /// Number of structurally valid DNSSEC records (RRSIG/DNSKEY/DS/NSEC/
    /// NSEC3) encountered. Cryptographic validation is not performed.
    pub dnssec_records: usize,
}

/// Outcome of one matching DNS response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryOutcome {
    /// Matching answer records were encoded into the caller buffer.
    Records { used: usize, ttl: u32 },
    /// NOERROR reply with no matching records for this type.
    NoData,
    /// Authoritative NXDOMAIN reply.
    NxDomain,
    /// Truncated answer: retry over TCP.
    Truncated,
    /// Other non-zero RCODE (SERVFAIL/REFUSED/...): try another server.
    Failed,
}

/// Builds an A query for `host`. Returns the packet length.
pub fn build_query(id: u16, host: &str, out: &mut [u8]) -> Option<usize> {
    build_query_type(id, host, QTYPE_A, out)
}

/// Builds a query of `qtype` for `host` with an EDNS0 OPT record (UDP payload
/// size 1232, version 0, no DNSSEC OK bit). Returns the packet length.
pub fn build_query_type(id: u16, host: &str, qtype: u16, out: &mut [u8]) -> Option<usize> {
    build_query_type_edns(id, host, qtype, false, &[], out)
}

/// Builds a query with an EDNS0 OPT record carrying the DNSSEC OK bit and
/// the supplied raw options (`code`, payload). Returns the packet length.
pub fn build_query_type_edns(
    id: u16,
    host: &str,
    qtype: u16,
    dnssec_ok: bool,
    options: &[(u16, &[u8])],
    out: &mut [u8],
) -> Option<usize> {
    if out.len() < 17 {
        return None;
    }
    out[0..2].copy_from_slice(&id.to_be_bytes());
    out[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // recursion desired
    out[4..6].copy_from_slice(&1u16.to_be_bytes()); // one question
    out[6..10].fill(0); // answers and authority count
    out[10..12].copy_from_slice(&1u16.to_be_bytes()); // one additional: OPT
    let name = encode_name(host, &mut out[12..])?;
    let tail = 12 + name;
    if tail + 4 > out.len() {
        return None;
    }
    out[tail..tail + 2].copy_from_slice(&qtype.to_be_bytes()); // QTYPE
    out[tail + 2..tail + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS IN
    let opt = tail + 4;
    let mut rdata_len = 0usize;
    for (_, data) in options {
        if data.len() > u16::MAX as usize {
            return None;
        }
        rdata_len = rdata_len.checked_add(4 + data.len())?;
    }
    let packet_len = opt.checked_add(11)?.checked_add(rdata_len)?;
    if rdata_len > u16::MAX as usize || packet_len > u16::MAX as usize || packet_len > out.len() {
        return None;
    }
    out[opt] = 0; // root name
    out[opt + 1..opt + 3].copy_from_slice(&QTYPE_OPT.to_be_bytes());
    out[opt + 3..opt + 5].copy_from_slice(&EDNS_UDP_SIZE.to_be_bytes());
    // Extended RCODE 0, version 0, flags (DO bit).
    out[opt + 5] = 0;
    out[opt + 6] = 0;
    let flags = if dnssec_ok { EDNS_DO } else { 0 };
    out[opt + 7..opt + 9].copy_from_slice(&flags.to_be_bytes());
    out[opt + 9..opt + 11].copy_from_slice(&(rdata_len as u16).to_be_bytes());
    let mut at = opt + 11;
    for (code, data) in options {
        out[at..at + 2].copy_from_slice(&code.to_be_bytes());
        out[at + 2..at + 4].copy_from_slice(&(data.len() as u16).to_be_bytes());
        out[at + 4..at + 4 + data.len()].copy_from_slice(data);
        at += 4 + data.len();
    }
    Some(at)
}

/// Reads a possibly compressed name and returns the end offset after the name.
fn skip_name(packet: &[u8], mut at: usize) -> Option<usize> {
    let mut hops = 0;
    loop {
        let length = *packet.get(at)?;
        if length == 0 {
            return Some(at + 1);
        }
        if length & 0xC0 == 0xC0 {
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

fn parse_edns_options(data: &[u8]) -> Option<Vec<EdnsOption>> {
    let mut options = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        if at + 4 > data.len() {
            return None;
        }
        let code = u16::from_be_bytes([data[at], data[at + 1]]);
        let length = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        at += 4;
        if at + length > data.len() {
            return None;
        }
        options.push(EdnsOption { code, data: data[at..at + length].to_vec() });
        at += length;
    }
    Some(options)
}

pub(crate) fn parse_soa_minimum(packet: &[u8], start: usize, length: usize) -> Option<u32> {
    let end = start.checked_add(length)?;
    if end > packet.len() {
        return None;
    }
    let mut scratch = [0u8; MAX_HOST];
    let (after_mname, _) = decode_name(packet, start, &mut scratch)?;
    if after_mname > end {
        return None;
    }
    let (after_rname, _) = decode_name(packet, after_mname, &mut scratch)?;
    if after_rname + 20 != end {
        return None;
    }
    Some(u32::from_be_bytes([
        packet[after_rname + 16],
        packet[after_rname + 17],
        packet[after_rname + 18],
        packet[after_rname + 19],
    ]))
}

fn valid_rrsig_rdata(packet: &[u8], start: usize, length: usize) -> bool {
    let Some(end) = start.checked_add(length) else { return false };
    if end > packet.len() || length < 20 {
        return false;
    }
    // RFC 4034: the signer name is not compressed and must lie inside RDATA.
    let mut at = start + 18;
    loop {
        if at >= end {
            return false;
        }
        let label_len = packet[at];
        if label_len == 0 {
            at += 1;
            break;
        }
        if label_len > 63 || label_len & 0xC0 != 0 {
            return false;
        }
        at += 1 + usize::from(label_len);
        if at > end {
            return false;
        }
    }
    end - at > 0
}

/// Parses a response into records and detailed metadata.
///
/// Record encoding in `out` is unchanged (`A`/`AAAA`: `[family, length,
/// address]`; `PTR`: `[0, length, name]`). In addition, EDNS0 OPT records
/// (extended RCODE, version, DO bit, options), the authority SOA negative
/// TTL and structurally valid DNSSEC records are inspected. Malformed OPT,
/// SOA or RRSIG data makes the packet invalid (`None`).
pub fn parse_outcome_details(
    id: u16,
    packet: &[u8],
    qtype: u16,
    out: &mut [u8],
) -> Option<ResponseDetails> {
    if packet.len() < 12 {
        return None;
    }
    if u16::from_be_bytes([packet[0], packet[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 == 0 {
        return None;
    }
    if flags & 0x0200 != 0 {
        return Some(ResponseDetails {
            outcome: QueryOutcome::Truncated,
            negative_ttl: None,
            edns: None,
            dnssec_records: 0,
        });
    }
    let header_rcode = (flags & 0x000F) as u8;
    let questions = u16::from_be_bytes([packet[4], packet[5]]);
    let answers = u16::from_be_bytes([packet[6], packet[7]]);
    let authorities = u16::from_be_bytes([packet[8], packet[9]]);
    let additionals = u16::from_be_bytes([packet[10], packet[11]]);
    let mut at = 12usize;
    let mut scratch = [0u8; MAX_HOST];
    for _ in 0..questions {
        let (next, _) = decode_name(packet, at, &mut scratch)?;
        at = next + 4;
        if at > packet.len() {
            return None;
        }
    }
    let section_count = usize::from(answers) + usize::from(authorities) + usize::from(additionals);
    let mut used = 0usize;
    let mut min_ttl = u32::MAX;
    let mut matched_records = false;
    let mut negative_ttl: Option<u32> = None;
    let mut edns: Option<EdnsInfo> = None;
    let mut dnssec_records = 0usize;
    for index in 0..section_count {
        let section = if index < usize::from(answers) {
            0u8 // answer
        } else if index < usize::from(answers) + usize::from(authorities) {
            1u8 // authority
        } else {
            2u8 // additional
        };
        let name_start = at;
        let (mut next, _) = decode_name(packet, at, &mut scratch)?;
        let record = packet.get(next..next + 10)?;
        let kind = u16::from_be_bytes([record[0], record[1]]);
        let class = u16::from_be_bytes([record[2], record[3]]);
        let ttl = u32::from_be_bytes([record[4], record[5], record[6], record[7]]);
        let length = usize::from(u16::from_be_bytes([record[8], record[9]]));
        next += 10;
        let rdata_start = next;
        let data = packet.get(next..next + length)?;
        next += length;
        at = next;
        match kind {
            QTYPE_RRSIG => {
                if !valid_rrsig_rdata(packet, rdata_start, length) {
                    return None;
                }
                dnssec_records += 1;
                continue;
            }
            QTYPE_DNSKEY | QTYPE_DS | QTYPE_NSEC | QTYPE_NSEC3 => {
                dnssec_records += 1;
                continue;
            }
            QTYPE_OPT => {
                if section != 2 || class == 0 {
                    return None;
                }
                if packet.get(name_start) != Some(&0) {
                    return None;
                }
                if edns.is_some() {
                    return None;
                }
                let extended_rcode = (ttl >> 24) as u8;
                let version = ((ttl >> 16) & 0xFF) as u8;
                let option_flags = (ttl & 0xFFFF) as u16;
                let options = parse_edns_options(data)?;
                edns = Some(EdnsInfo {
                    udp_size: class,
                    extended_rcode,
                    version,
                    dnssec_ok: option_flags & EDNS_DO != 0,
                    options,
                });
                continue;
            }
            QTYPE_SOA if section == 1 && class == 1 => {
                let minimum = parse_soa_minimum(packet, rdata_start, length)?;
                let candidate = ttl.min(minimum);
                negative_ttl = Some(match negative_ttl {
                    Some(previous) => previous.min(candidate),
                    None => candidate,
                });
                continue;
            }
            _ => {}
        }
        if section != 0 || class != 1 || kind != qtype {
            continue;
        }
        match qtype {
            QTYPE_A if length == 4 => {
                matched_records = true;
                min_ttl = min_ttl.min(ttl);
                if used + 6 <= out.len() {
                    out[used] = 4;
                    out[used + 1] = 4;
                    out[used + 2..used + 6].copy_from_slice(data);
                    used += 6;
                }
            }
            QTYPE_AAAA if length == 16 => {
                matched_records = true;
                min_ttl = min_ttl.min(ttl);
                if used + 18 <= out.len() {
                    out[used] = 6;
                    out[used + 1] = 16;
                    out[used + 2..used + 18].copy_from_slice(data);
                    used += 18;
                }
            }
            QTYPE_PTR => {
                if let Some((_, name_length)) = decode_name(packet, rdata_start, &mut scratch) {
                    if name_length < 256 {
                        matched_records = true;
                        min_ttl = min_ttl.min(ttl);
                        if used + 2 + name_length <= out.len() {
                            out[used] = 0;
                            out[used + 1] = name_length as u8;
                            out[used + 2..used + 2 + name_length]
                                .copy_from_slice(&scratch[..name_length]);
                            used += 2 + name_length;
                        }
                    }
                }
            }
            QTYPE_SOA => {
                parse_soa_minimum(packet, rdata_start, length)?;
            }
            _ => {}
        }
    }
    let extended_rcode = edns.as_ref().map_or(0u8, |info| info.extended_rcode);
    let version = edns.as_ref().map_or(0u8, |info| info.version);
    let full_rcode = (u16::from(extended_rcode) << 4) | u16::from(header_rcode);
    let outcome = if version != 0 {
        QueryOutcome::Failed
    } else if full_rcode == 3 {
        QueryOutcome::NxDomain
    } else if full_rcode != 0 {
        QueryOutcome::Failed
    } else if used == 0 && !matched_records {
        QueryOutcome::NoData
    } else {
        QueryOutcome::Records { used, ttl: min_ttl.min(300) }
    };
    Some(ResponseDetails { outcome, negative_ttl, edns, dnssec_records })
}

/// Parses a response into records and status:
///   A/AAAA: [family, length, address bytes]
///   PTR:    [0, length, name]
/// Returns `None` for malformed packets or a mismatched ID/non-response.
pub fn parse_outcome(id: u16, packet: &[u8], qtype: u16, out: &mut [u8]) -> Option<QueryOutcome> {
    parse_outcome_details(id, packet, qtype, out).map(|details| details.outcome)
}

/// Compatibility wrapper that returns the encoded answer length for a
/// successful response and `None` for errors/truncation.
pub fn parse_records(id: u16, packet: &[u8], qtype: u16, out: &mut [u8]) -> Option<usize> {
    match parse_outcome(id, packet, qtype, out)? {
        QueryOutcome::Records { used, .. } => Some(used),
        QueryOutcome::NoData => Some(0),
        QueryOutcome::NxDomain | QueryOutcome::Truncated | QueryOutcome::Failed => None,
    }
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

/// Builds a reverse-lookup name for an IPv6 address:
/// `nibble.nibble...ip6.arpa` with the address nibbles reversed.
pub fn reverse_name_v6(address: &[u8; 16], out: &mut [u8]) -> Option<usize> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut used = 0;
    let mut first = true;
    for byte in address.iter().rev() {
        for nibble in [byte & 0x0f, byte >> 4] {
            if !first {
                *out.get_mut(used)? = b'.';
                used += 1;
            }
            first = false;
            *out.get_mut(used)? = DIGITS[nibble as usize];
            used += 1;
        }
    }
    for suffix in b".ip6.arpa" {
        *out.get_mut(used)? = *suffix;
        used += 1;
    }
    Some(used)
}

/// One decoded unicast address produced by the resolver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressRecord {
    /// 4 for IPv4, 6 for IPv6.
    pub family: u8,
    /// IPv4 uses the first four bytes; IPv6 uses all sixteen.
    pub bytes: [u8; 16],
}

fn decode_address(family: u8, data: &[u8]) -> Option<AddressRecord> {
    let mut bytes = [0u8; 16];
    match (family, data.len()) {
        (4, 4) => bytes[..4].copy_from_slice(data),
        (6, 16) => bytes.copy_from_slice(data),
        _ => return None,
    }
    Some(AddressRecord { family, bytes })
}

/// Address scope used for RFC 6724 rule 8 (larger wins).
fn scope_of(record: &AddressRecord) -> u8 {
    match record.family {
        6 => {
            if record.bytes[0] == 0xfe && record.bytes[1] & 0xc0 == 0x80 {
                2 // link-local
            } else {
                14
            }
        }
        4 => {
            if record.bytes[0] == 169 && record.bytes[1] == 254 {
                2
            } else {
                14
            }
        }
        _ => 0,
    }
}

fn common_prefix_bits(source: &[u8], destination: &[u8]) -> u8 {
    let mut bits = 0u8;
    for (left, right) in source.iter().zip(destination.iter()) {
        let difference = left ^ right;
        if difference == 0 {
            bits = bits.saturating_add(8);
        } else {
            bits = bits.saturating_add(difference.leading_zeros() as u8);
            break;
        }
    }
    bits.min(128)
}

fn destination_rank(
    record: &AddressRecord,
    source_v4: Option<[u8; 4]>,
    source_v6: Option<[u8; 16]>,
) -> (u8, u8) {
    let prefix = match record.family {
        4 => source_v4.map_or(0, |source| common_prefix_bits(&source, &record.bytes[..4])),
        6 => source_v6.map_or(0, |source| common_prefix_bits(&source, &record.bytes)),
        _ => 0,
    };
    (scope_of(record), prefix)
}

/// Sorts encoded A/AAAA records in place according to a pragmatic subset of
/// RFC 6724 destination selection: prefer the larger scope (global over
/// link-local), then the longest common prefix with an available source
/// address of the same family. Ties preserve the resolver's record order.
/// PTR and unknown records are ignored. Returns the encoded byte length.
pub fn sort_encoded_addresses(
    source_v4: Option<[u8; 4]>,
    source_v6: Option<[u8; 16]>,
    records: &mut [u8],
) -> usize {
    let mut parsed: Vec<AddressRecord> = Vec::new();
    let mut offset = 0usize;
    while offset + 2 <= records.len() {
        let family = records[offset];
        let length = records[offset + 1] as usize;
        let Some(end) = offset.checked_add(2 + length).filter(|end| *end <= records.len()) else {
            break;
        };
        if let Some(record) = decode_address(family, &records[offset + 2..end]) {
            parsed.push(record);
        }
        offset = end;
    }
    parsed.sort_by(|left, right| {
        destination_rank(right, source_v4, source_v6)
            .cmp(&destination_rank(left, source_v4, source_v6))
    });
    let mut used = 0;
    for record in &parsed {
        let length = if record.family == 6 { 16 } else { 4 };
        if used + 2 + length > records.len() {
            break;
        }
        records[used] = record.family;
        records[used + 1] = length as u8;
        records[used + 2..used + 2 + length].copy_from_slice(&record.bytes[..length]);
        used += 2 + length;
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn header(id: u16, flags: u16, questions: u16, answers: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 12];
        packet[0..2].copy_from_slice(&id.to_be_bytes());
        packet[2..4].copy_from_slice(&flags.to_be_bytes());
        packet[4..6].copy_from_slice(&questions.to_be_bytes());
        packet[6..8].copy_from_slice(&answers.to_be_bytes());
        packet
    }

    #[test]
    fn query_encodes_labels_question_and_edns() {
        let mut buffer = [0u8; 64];
        let length = build_query(0x1234, "orbita.test", &mut buffer).unwrap();
        assert_eq!(&buffer[..2], &[0x12, 0x34]);
        assert_eq!(&buffer[2..4], &[0x01, 0x00]);
        assert_eq!(&buffer[4..6], &[0x00, 0x01]);
        assert_eq!(&buffer[6..10], &[0, 0, 0, 0]);
        assert_eq!(&buffer[10..12], &[0x00, 0x01]); // one OPT record
        assert_eq!(&buffer[12..19], b"\x06orbita");
        assert_eq!(&buffer[19..24], b"\x04test");
        assert_eq!(buffer[24], 0);
        assert_eq!(&buffer[25..27], &[0x00, 0x01]);
        assert_eq!(&buffer[27..29], &[0x00, 0x01]);
        // OPT pseudo-RR: root, type 41, class 1232, ttl 0, rdlength 0.
        assert_eq!(buffer[29], 0);
        assert_eq!(&buffer[30..32], &[0x00, 41]);
        assert_eq!(&buffer[32..34], &1232u16.to_be_bytes());
        assert_eq!(&buffer[34..38], &[0, 0, 0, 0]);
        assert_eq!(&buffer[38..40], &[0, 0]);
        assert_eq!(length, 40);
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
        assert_eq!(
            parse_outcome(0x1234, &aaaa, QTYPE_AAAA, &mut records),
            Some(QueryOutcome::Records { used: 18, ttl: 60 })
        );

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

        let address6 = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x02];
        let mut reverse6 = [0u8; 96];
        let length = reverse_name_v6(&address6, &mut reverse6).unwrap();
        assert_eq!(
            &reverse6[..length],
            b"2.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
        );
        assert!(reverse_name_v6(&address6, &mut [0u8; 16]).is_none());
    }

    #[test]
    fn outcome_reports_truncation_errors_and_empty_answers() {
        let mut records = [0u8; 32];
        let query = [
            0x12, 0x34, 0x81, 0x80, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x06, b'o', b'r', b'b', b'i', b't', b'a', 0x04, b't', b'e', b's', b't', 0x00,
            0x00, 0x01, 0x00, 0x01,
        ];
        assert_eq!(parse_outcome(0x1234, &query, QTYPE_A, &mut records), Some(QueryOutcome::NoData));
        let mut nxdomain = query.clone();
        nxdomain[3] = 0x83;
        assert_eq!(parse_outcome(0x1234, &nxdomain, QTYPE_A, &mut records), Some(QueryOutcome::NxDomain));
        let mut refused = query.clone();
        refused[3] = 0x85;
        assert_eq!(parse_outcome(0x1234, &refused, QTYPE_A, &mut records), Some(QueryOutcome::Failed));
        let mut truncated = query.clone();
        truncated[2] = 0x83;
        truncated[3] = 0x80;
        assert_eq!(parse_outcome(0x1234, &truncated, QTYPE_A, &mut records), Some(QueryOutcome::Truncated));
        let mut wrong = query.clone();
        wrong[1] = 0x99;
        assert_eq!(parse_outcome(0x1234, &wrong, QTYPE_A, &mut records), None);
        let mut not_response = header(0x1234, 0x8100, 0, 0);
        not_response[2] = 0x01;
        assert_eq!(parse_outcome(0x1234, &not_response, QTYPE_A, &mut records), None);
    }

    fn question_bytes(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out
    }

    fn rr(name_ptr: &[u8], kind: u16, ttl: u32, rdata: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(name_ptr);
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
        out
    }

    fn opt_record(udp_size: u16, extended_rcode: u8, version: u8, flags: u16, rdata: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(0);
        out.extend_from_slice(&QTYPE_OPT.to_be_bytes());
        out.extend_from_slice(&udp_size.to_be_bytes());
        out.push(extended_rcode);
        out.push(version);
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
        out
    }

    #[test]
    fn query_with_dnssec_do_and_edns_options() {
        let cookie = [1, 2, 3, 4, 5, 6, 7, 8];
        let options = [(EDNS_OPTION_COOKIE, &cookie[..]), (EDNS_OPTION_NSID, &[][..])];
        let mut buffer = [0u8; 128];
        let length = build_query_type_edns(0x1234, "orbita.test", QTYPE_AAAA, true, &options, &mut buffer)
            .unwrap();
        let opt = 29usize;
        assert_eq!(buffer[opt], 0);
        assert_eq!(&buffer[opt + 1..opt + 3], &QTYPE_OPT.to_be_bytes());
        assert_eq!(&buffer[opt + 3..opt + 5], &EDNS_UDP_SIZE.to_be_bytes());
        assert_eq!(&buffer[opt + 5..opt + 9], &[0, 0, 0x80, 0]);
        let rdata_len = u16::from_be_bytes([buffer[opt + 9], buffer[opt + 10]]) as usize;
        assert_eq!(rdata_len, 4 + 8 + 4);
        assert_eq!(&buffer[opt + 11..opt + 15], &[0, 10, 0, 8]);
        assert_eq!(&buffer[opt + 15..opt + 23], &cookie);
        assert_eq!(&buffer[opt + 23..opt + 27], &[0, 3, 0, 0]);
        assert_eq!(length, opt + 11 + rdata_len);
        assert!(build_query_type_edns(1, "x.test", QTYPE_A, true, &options, &mut [0u8; 20]).is_none());
    }

    #[test]
    fn response_parses_edns_options_dnssec_and_negative_ttl() {
        let mut response = Vec::new();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 2, 0, 1, 0, 1]);
        response.extend_from_slice(&question_bytes("orbita.test"));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_A, 60, &[10, 0, 2, 2]));
        let mut rrsig = Vec::new();
        rrsig.extend_from_slice(&QTYPE_A.to_be_bytes());
        rrsig.push(8);
        rrsig.push(2);
        rrsig.extend_from_slice(&60u32.to_be_bytes());
        rrsig.extend_from_slice(&100u32.to_be_bytes());
        rrsig.extend_from_slice(&50u32.to_be_bytes());
        rrsig.extend_from_slice(&0x1234u16.to_be_bytes());
        rrsig.extend_from_slice(b"\x06orbita\x04test\x00");
        rrsig.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_RRSIG, 60, &rrsig));
        let mut soa = Vec::new();
        soa.extend_from_slice(b"\x01a\x00\x01b\x00");
        for value in [1u32, 2, 3, 4, 30] {
            soa.extend_from_slice(&value.to_be_bytes());
        }
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 120, &soa));
        response.extend_from_slice(&opt_record(
            1232,
            0,
            0,
            EDNS_DO,
            &[0, 3, 0, 3, b'a', b'b', b'c'],
        ));
        let mut records = [0u8; 64];
        let details = parse_outcome_details(0x1234, &response, QTYPE_A, &mut records).unwrap();
        assert_eq!(details.outcome, QueryOutcome::Records { used: 6, ttl: 60 });
        assert_eq!(&records[..6], &[4, 4, 10, 0, 2, 2]);
        assert_eq!(details.negative_ttl, Some(30));
        assert_eq!(details.dnssec_records, 1);
        let edns = details.edns.unwrap();
        assert_eq!(edns.udp_size, 1232);
        assert_eq!(edns.version, 0);
        assert!(edns.dnssec_ok);
        assert_eq!(edns.option(EDNS_OPTION_NSID), Some(b"abc".as_slice()));
        assert_eq!(edns.option(EDNS_OPTION_COOKIE), None);
        assert_eq!(parse_outcome(0x1234, &response, QTYPE_A, &mut records).unwrap(),
            QueryOutcome::Records { used: 6, ttl: 60 });

        let mut nx = Vec::new();
        nx.extend_from_slice(&[0x12, 0x34, 0x81, 0x83, 0, 1, 0, 0, 0, 1, 0, 1]);
        nx.extend_from_slice(&question_bytes("missing.test"));
        nx.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 120, &soa));
        nx.extend_from_slice(&opt_record(1232, 0, 0, 0, &[]));
        let details = parse_outcome_details(0x1234, &nx, QTYPE_A, &mut records).unwrap();
        assert_eq!(details.outcome, QueryOutcome::NxDomain);
        assert_eq!(details.negative_ttl, Some(30));
        assert!(details.edns.unwrap().options.is_empty());

        let mut nodata = nx.clone();
        nodata[3] = 0x80;
        let details = parse_outcome_details(0x1234, &nodata, QTYPE_A, &mut records).unwrap();
        assert_eq!(details.outcome, QueryOutcome::NoData);
        assert_eq!(details.negative_ttl, Some(30));
    }

    #[test]
    fn extended_rcode_edns_version_and_malformed_options_are_handled() {
        let mut response = Vec::new();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 0, 0, 0, 0, 1]);
        response.extend_from_slice(&question_bytes("orbita.test"));
        response.extend_from_slice(&opt_record(1232, 1, 0, 0, &[]));
        let mut records = [0u8; 16];
        assert_eq!(parse_outcome(0x1234, &response, QTYPE_A, &mut records), Some(QueryOutcome::Failed));
        response.truncate(12 + question_bytes("orbita.test").len());
        response.extend_from_slice(&opt_record(1232, 0, 1, 0, &[]));
        assert_eq!(parse_outcome(0x1234, &response, QTYPE_A, &mut records), Some(QueryOutcome::Failed));
        response.truncate(12 + question_bytes("orbita.test").len());
        response.extend_from_slice(&opt_record(1232, 0, 0, 0, &[0, 3, 0, 4, 1, 2]));
        assert_eq!(parse_outcome(0x1234, &response, QTYPE_A, &mut records), None);
        let mut bad_sig = Vec::new();
        bad_sig.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
        bad_sig.extend_from_slice(&question_bytes("orbita.test"));
        bad_sig.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_RRSIG, 60, &[0; 19]));
        assert_eq!(parse_outcome_details(0x1234, &bad_sig, QTYPE_A, &mut records), None);
        response.truncate(12 + question_bytes("orbita.test").len());
        response.extend_from_slice(&opt_record(1232, 0, 0, 0, &[]));
        response.extend_from_slice(&opt_record(1232, 0, 0, 0, &[]));
        response[10] = 0;
        response[11] = 2;
        assert_eq!(parse_outcome(0x1234, &response, QTYPE_A, &mut records), None);
    }

    #[test]
    fn negative_ttl_edge_cases_and_small_buffer_are_not_nodata() {
        let mut soa_small = Vec::new();
        soa_small.extend_from_slice(b"\x01a\x00\x01b\x00");
        for value in [1u32, 2, 3, 4, 30] {
            soa_small.extend_from_slice(&value.to_be_bytes());
        }
        let mut soa_large = Vec::new();
        soa_large.extend_from_slice(b"\x01a\x00\x01b\x00");
        for value in [1u32, 2, 3, 4, 50] {
            soa_large.extend_from_slice(&value.to_be_bytes());
        }
        // NXDOMAIN with two authority SOAs: negative TTL is the minimum of
        // each SOA's min(RR TTL, MINIMUM field).
        let mut response = Vec::new();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x83, 0, 1, 0, 0, 0, 2, 0, 0]);
        response.extend_from_slice(&question_bytes("missing.test"));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 100, &soa_small));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 10, &soa_large));
        let mut records = [0u8; 64];
        let details = parse_outcome_details(0x1234, &response, QTYPE_A, &mut records).unwrap();
        assert_eq!(details.negative_ttl, Some(10)); // min(100,30) and min(10,50)
        assert_eq!(details.outcome, QueryOutcome::NxDomain);

        // SOA in the answer section is not a negative-cache hint.
        response.clear();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
        response.extend_from_slice(&question_bytes("orbita.test"));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 60, &soa_small));
        let details = parse_outcome_details(0x1234, &response, QTYPE_A, &mut records).unwrap();
        assert_eq!(details.outcome, QueryOutcome::NoData);
        assert_eq!(details.negative_ttl, None);

        // Trailing bytes in SOA RDATA make the record malformed.
        response.clear();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 0, 0, 1, 0, 0]);
        response.extend_from_slice(&question_bytes("orbita.test"));
        let mut trailing = soa_small.clone();
        trailing.push(0);
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 60, &trailing));
        assert_eq!(parse_outcome_details(0x1234, &response, QTYPE_A, &mut records), None);

        // A matching record that does not fit a tiny output buffer is not NoData.
        response.clear();
        response.extend_from_slice(&[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 1, 0, 0]);
        response.extend_from_slice(&question_bytes("orbita.test"));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_A, 60, &[10, 0, 2, 2]));
        response.extend_from_slice(&rr(&[0xC0, 0x0C], QTYPE_SOA, 120, &soa_small));
        let mut tiny = [0u8; 2];
        let details = parse_outcome_details(0x1234, &response, QTYPE_A, &mut tiny).unwrap();
        assert_eq!(details.outcome, QueryOutcome::Records { used: 0, ttl: 60 });
    }

    #[test]
    fn address_sorting_prefers_scope_and_source_prefix() {
        let encode = |v4: &[[u8; 4]], v6: &[[u8; 16]]| {
            let mut out = Vec::new();
            for bytes in v6 {
                out.push(6);
                out.push(16);
                out.extend_from_slice(bytes);
            }
            for bytes in v4 {
                out.push(4);
                out.push(4);
                out.extend_from_slice(bytes);
            }
            out
        };
        let v6_global = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
        let v6_ll = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

        // Only IPv4 source: IPv4 wins by longer prefix; link-local loses scope.
        let mut records = encode(&[[10, 0, 2, 2], [10, 0, 2, 3]], &[v6_global, v6_ll]);
        let used = sort_encoded_addresses(Some([10, 0, 2, 15]), None, &mut records);
        assert_eq!(used, 2 * 6 + 2 * 18);
        assert_eq!(&records[..6], &[4, 4, 10, 0, 2, 2]);
        assert_eq!(&records[6..12], &[4, 4, 10, 0, 2, 3]);
        assert_eq!(records[12], 6);
        assert_eq!(records[13], 16);
        assert_eq!(records[14], 0x20);
        assert_eq!(records[30], 6);

        // Global IPv6 source shares a long prefix with the global IPv6 answer.
        let source_v6 = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        let mut records = encode(&[[10, 0, 2, 2]], &[v6_global]);
        let used = sort_encoded_addresses(Some([10, 0, 2, 15]), Some(source_v6), &mut records);
        assert_eq!(used, 6 + 18);
        assert_eq!(records[0], 6);
        assert_eq!(&records[2..6], &[0x20, 0x01, 0x0d, 0xb8]);
        assert_eq!(records[18], 4);
        assert_eq!(records[19], 4);
    }
}
