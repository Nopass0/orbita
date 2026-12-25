//! TCP: segment parse/build with IPv4 pseudo-header checksums and flag
//! constants. Connection state management is intentionally out of scope
//! here (owned by the future socket layer).

use crate::ipv4::{protocol, Ipv4Address};

/// A parsed TCP segment (header + payload view).
#[derive(Debug, Clone)]
pub struct TcpSegment<'a> {
    pub source_port: u16,
    pub destination_port: u16,
    pub sequence: u32,
    pub acknowledgment: u32,
    pub data_offset: usize,
    pub flags: TcpFlags,
    pub window: u16,
    pub checksum: u16,
    /// Offset of the byte after urgent data, meaningful only with URG set.
    pub urgent_pointer: u16,
    pub payload: &'a [u8],
}

/// TCP header flags.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub struct TcpFlags(pub u8);

impl TcpFlags {
    pub const FIN: u8 = 0x01;
    pub const SYN: u8 = 0x02;
    pub const RST: u8 = 0x04;
    pub const PSH: u8 = 0x08;
    pub const ACK: u8 = 0x10;
    pub const URG: u8 = 0x20;

    pub fn set(mut self, flag: u8) -> Self {
        self.0 |= flag;
        self
    }

    pub fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    pub fn text(self) -> alloc::string::String {
        let mut out = alloc::string::String::new();
        for (bit, name) in [
            (Self::FIN, "FIN"),
            (Self::SYN, "SYN"),
            (Self::RST, "RST"),
            (Self::PSH, "PSH"),
            (Self::ACK, "ACK"),
            (Self::URG, "URG"),
        ] {
            if self.has(bit) {
                if !out.is_empty() {
                    out.push('+');
                }
                out.push_str(name);
            }
        }
        out
    }
}

/// Minimum TCP header length.
pub const HEADER_LEN: usize = 20;

impl<'a> TcpSegment<'a> {
    /// Parses a segment, verifying the checksum.
    pub fn parse(data: &'a [u8], source: Ipv4Address, destination: Ipv4Address) -> Option<Self> {
        if tcp_checksum(source, destination, data) != 0 { return None; }
        Self::parse_checked(data)
    }

    pub(crate) fn parse_checked(data: &'a [u8]) -> Option<Self> {
        if data.len() < HEADER_LEN {
            return None;
        }
        let data_offset = ((data[12] >> 4) as usize) * 4;
        if data_offset < HEADER_LEN || data.len() < data_offset {
            return None;
        }
        let segment = Self {
            source_port: u16::from_be_bytes([data[0], data[1]]),
            destination_port: u16::from_be_bytes([data[2], data[3]]),
            sequence: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
            acknowledgment: u32::from_be_bytes([data[8], data[9], data[10], data[11]]),
            data_offset,
            flags: TcpFlags(data[13]),
            window: u16::from_be_bytes([data[14], data[15]]),
            checksum: u16::from_be_bytes([data[16], data[17]]),
            urgent_pointer: u16::from_be_bytes([data[18], data[19]]),
            payload: &data[data_offset..],
        };
        Some(segment)
    }

    /// Builds a segment into `out`, checksum included.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        source: Ipv4Address,
        source_port: u16,
        destination: Ipv4Address,
        destination_port: u16,
        sequence: u32,
        acknowledgment: u32,
        flags: TcpFlags,
        window: u16,
        payload: &[u8],
        out: &mut [u8],
    ) -> Option<usize> {
        let total = Self::encode(source_port, destination_port, sequence, acknowledgment, flags, window, None, payload, out)?;
        Self::checksum_v4(source, destination, &mut out[..total]);
        Some(total)
    }

    /// Set the IPv4 pseudo-header checksum after encoding the complete header.
    pub(crate) fn checksum_v4(source: Ipv4Address, destination: Ipv4Address, out: &mut [u8]) {
        let checksum = tcp_checksum(source, destination, out);
        out[16..18].copy_from_slice(&checksum.to_be_bytes());
    }

    /// Include the interface's receive MSS only in SYN and SYN+ACK.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        source_port: u16, destination_port: u16, sequence: u32, acknowledgment: u32,
        flags: TcpFlags, window: u16, mss: Option<u16>, payload: &[u8], out: &mut [u8],
    ) -> Option<usize> {
        let mss = mss.filter(|&size| size != 0 && flags.has(TcpFlags::SYN));
        let header = HEADER_LEN + if mss.is_some() { 4 } else { 0 };
        let total = header.checked_add(payload.len())?;
        if out.len() < total {
            return None;
        }
        out[0..2].copy_from_slice(&source_port.to_be_bytes());
        out[2..4].copy_from_slice(&destination_port.to_be_bytes());
        out[4..8].copy_from_slice(&sequence.to_be_bytes());
        out[8..12].copy_from_slice(&acknowledgment.to_be_bytes());
        out[12] = ((header / 4) as u8) << 4;
        out[13] = flags.0;
        out[14..16].copy_from_slice(&window.to_be_bytes());
        out[16..18].copy_from_slice(&0u16.to_be_bytes()); // checksum
        // send(MSG_OOB) marks the final byte of this payload.
        let urgent = if flags.has(TcpFlags::URG) { u16::try_from(payload.len()).ok()? } else { 0 };
        out[18..20].copy_from_slice(&urgent.to_be_bytes());
        if let Some(size) = mss {
            out[20..22].copy_from_slice(&[2, 4]);
            out[22..24].copy_from_slice(&size.to_be_bytes());
        }
        out[header..total].copy_from_slice(payload);
        Some(total)
    }
}

/// Valid segment sums to 0.
fn tcp_checksum(source: Ipv4Address, destination: Ipv4Address, segment: &[u8]) -> u16 {
    let mut sum: u32 = 0;

    let mut add_u16 = |word: u16| sum = sum.wrapping_add(word as u32);
    // Pseudo header: both addresses are two 16-bit words, high word first.
    for word in [
        u16::from_be_bytes([source.0[0], source.0[1]]),
        u16::from_be_bytes([source.0[2], source.0[3]]),
        u16::from_be_bytes([destination.0[0], destination.0[1]]),
        u16::from_be_bytes([destination.0[2], destination.0[3]]),
    ] {
        add_u16(word);
    }
    add_u16(protocol::TCP as u16);
    add_u16(segment.len() as u16);

    let mut chunks = segment.chunks_exact(2);
    for chunk in &mut chunks {
        add_u16(u16::from_be_bytes([chunk[0], chunk[1]]));
    }
    if let &[byte] = chunks.remainder() {
        sum = sum.wrapping_add((byte as u32) << 8);
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_text() {
        let flags = TcpFlags::default().set(TcpFlags::SYN);
        assert_eq!(flags.text(), "SYN");
        let flags = TcpFlags::default().set(TcpFlags::SYN).set(TcpFlags::ACK);
        assert_eq!(flags.text(), "SYN+ACK");
    }

    #[test]
    fn mss_extends_only_syn_headers_and_is_covered_by_the_checksum() {
        let local = Ipv4Address::new([10, 0, 0, 1]);
        let peer = Ipv4Address::new([10, 0, 0, 2]);
        for bits in [TcpFlags::SYN, TcpFlags::SYN | TcpFlags::ACK, TcpFlags::ACK, TcpFlags::RST] {
            let flags = TcpFlags(bits);
            let header = if flags.has(TcpFlags::SYN) { 24 } else { 20 };
            let mut raw = [0xa5; 27];
            let encode = |buf: &mut [u8]| TcpSegment::encode(
                443, 8080, 1, 2, flags, 8000, Some(1460), b"odd", buf);
            assert_eq!(encode(&mut raw[..header + 2]), None);
            assert_eq!(raw, [0xa5; 27]);
            let n = encode(&mut raw).unwrap();
            assert_eq!(n, header + 3);
            TcpSegment::checksum_v4(local, peer, &mut raw[..n]);
            let segment = TcpSegment::parse(&raw[..n], local, peer).unwrap();
            assert_eq!((segment.data_offset, segment.payload), (header, &b"odd"[..]));
            if header == 24 {
                assert_eq!(&raw[20..24], &[2, 4, 5, 180]);
                raw[23] ^= 1;
                assert!(TcpSegment::parse(&raw[..n], local, peer).is_none());
            }
        }
    }

    #[test]
    fn syn_segment_roundtrip() {
        let mut buf = [0u8; HEADER_LEN + 8];
        let n = TcpSegment::build(
            Ipv4Address::new([10, 0, 2, 15]),
            49152,
            Ipv4Address::new([93, 184, 216, 34]),
            443,
            1000,
            0,
            TcpFlags::default().set(TcpFlags::SYN),
            65535,
            b"",
            &mut buf,
        )
        .unwrap();
        assert_eq!(n, HEADER_LEN);
        let seg = TcpSegment::parse(
            &buf[..n],
            Ipv4Address::new([10, 0, 2, 15]),
            Ipv4Address::new([93, 184, 216, 34]),
        )
        .expect("checksum valid");
        assert_eq!(seg.source_port, 49152);
        assert_eq!(seg.destination_port, 443);
        assert_eq!(seg.sequence, 1000);
        assert!(seg.flags.has(TcpFlags::SYN));
        assert!(seg.payload.is_empty());
    }

    #[test]
    fn checksum_covers_both_addresses_as_words() {
        let source = Ipv4Address::new([10, 0, 2, 15]);
        let destination = Ipv4Address::new([10, 0, 2, 2]);
        let mut buf = [0u8; HEADER_LEN];
        let n = TcpSegment::build(
            source,
            49154,
            destination,
            47321,
            0x1d03_e800,
            0,
            TcpFlags::default().set(TcpFlags::SYN),
            8192,
            b"",
            &mut buf,
        )
        .unwrap();
        // Independent pseudo-header sum: two words per address.
        let mut sum: u32 = 0x0a00 + 0x020f + 0x0a00 + 0x0202 + 6 + n as u32;
        for chunk in buf[..n].chunks_exact(2) {
            sum += u16::from_be_bytes([chunk[0], chunk[1]]) as u32;
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        assert_eq!(sum as u16, 0xffff, "valid TCP segment sums to all ones");
    }

    #[test]
    fn captured_syn_ack_parses() {
        // Byte-for-byte SYN+ACK from QEMU's user-mode network.
        let segment = [
            0xb8, 0xd9, 0xc0, 0x02, 0x00, 0x00, 0xfa, 0x01, 0x1d, 0x03, 0xe8, 0x01,
            0x60, 0x12, 0xff, 0xff, 0x08, 0x23, 0x00, 0x00, 0x02, 0x04, 0x05, 0xb4,
        ];
        let parsed = TcpSegment::parse(
            &segment,
            Ipv4Address::new([10, 0, 2, 2]),
            Ipv4Address::new([10, 0, 2, 15]),
        )
        .expect("slirp SYN+ACK checksum");
        assert!(parsed.flags.has(TcpFlags::SYN) && parsed.flags.has(TcpFlags::ACK));
        assert_eq!(parsed.acknowledgment, 0x1d03_e801);
    }

    #[test]
    fn data_segment_roundtrip() {
        let payload = b"GET / HTTP/1.1";
        let mut buf = [0u8; HEADER_LEN + 32];
        let n = TcpSegment::build(
            Ipv4Address::LOCALHOST,
            1,
            Ipv4Address::LOCALHOST,
            80,
            5,
            2000,
            TcpFlags::default().set(TcpFlags::ACK).set(TcpFlags::PSH),
            8192,
            payload,
            &mut buf,
        )
        .unwrap();
        let seg = TcpSegment::parse(&buf[..n], Ipv4Address::LOCALHOST, Ipv4Address::LOCALHOST)
            .unwrap();
        assert_eq!(seg.payload, &payload[..]);
        assert_eq!(seg.window, 8192);
    }
}
