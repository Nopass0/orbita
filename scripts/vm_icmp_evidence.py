"""Read the fixed two-guest ICMP fixture; not a general network monitor."""

import struct


def ethernet_packets(trace):
    """Yield complete Ethernet records from a bounded QEMU fixture PCAP."""
    with trace.open("rb") as stream:
        data = stream.read(1048576)
    if not 24 <= len(data) < 1048576:
        raise ValueError("invalid or oversized Ethernet capture")
    magic = data[:4]
    if magic not in (b"\xd4\xc3\xb2\xa1", b"\xa1\xb2\xc3\xd4"):
        raise ValueError("unsupported Ethernet capture format")
    endian = "<" if magic[0] == 212 else ">"
    major, minor, _zone, _accuracy, snapshot, link = struct.unpack_from(endian + "HHIIII", data, 4)
    if (major, minor) != (2, 4):
        raise ValueError("unsupported PCAP version")
    if snapshot < 14 or link != 1:
        raise ValueError("capture does not describe bounded Ethernet records")
    pos = 24
    while pos < len(data):
        if pos + 16 > len(data):
            raise ValueError("truncated Ethernet capture record")
        _, fraction, length, original = struct.unpack_from(endian + "IIII", data, pos)
        pos += 16
        if fraction >= 1_000_000:
            raise ValueError("invalid PCAP microsecond timestamp")
        if length != original:
            raise ValueError("capture contains an incomplete Ethernet frame")
        if not 14 <= length <= min(snapshot, 2048) or pos + length > len(data):
            raise ValueError("invalid Ethernet capture packet length")
        yield data[pos:pos+length]
        pos += length


def wire_checksum_valid(data):
    """The IPv4/ICMP one's-complement checksum sums all words to 0xffff."""
    padded = data + b"\x00" if len(data) & 1 else data
    total = sum(int.from_bytes(padded[i:i+2], "big") for i in range(0, len(padded), 2))
    while total > 0xffff:
        total = (total & 0xffff) + (total >> 16)
    return total == 0xffff


def fixture_exchange(trace):
    """Require this fixture's one exact request followed by its echoed reply."""
    events = []
    server = bytes.fromhex("52 54 00 77 00 01")
    client = bytes.fromhex("52 54 00 77 00 02")
    server_ip, client_ip = (bytes((10, 77, 0, i)) for i in (1, 2))
    for p in ethernet_packets(trace):
        if len(p) < 42 or p[12:14] != b"\x08\x00" or p[23] != 1 or p[14] >> 4 != 4:
            continue
        header_len = (p[14] & 15) * 4
        end = 14 + int.from_bytes(p[16:18], "big")
        if header_len < 20 or end < 14 + header_len + 8 or end > len(p):
            continue
        # Reject the reserved flag, More Fragments and a nonzero offset.
        # Don't Fragment alone is valid on this fixed unfragmented fixture.
        if int.from_bytes(p[20:22], "big") & 0xbfff:
            continue
        icmp = p[14 + header_len:end]
        if icmp[1] != 0 or icmp[4:8] != b"\x0b\x17\x00\x01":
            continue
        if icmp[8:] != b"orbita-ping-0123456789abcdef":
            continue
        if not wire_checksum_valid(p[14:14 + header_len]) or not wire_checksum_valid(icmp):
            continue
        direction = (p[:6], p[6:12], p[26:30], p[30:34], icmp[0])
        if direction == (server, client, client_ip, server_ip, 8):
            events.append("request")
        elif direction == (client, server, server_ip, client_ip, 0):
            events.append("reply")
    return events == ["request", "reply"]
