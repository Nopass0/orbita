"""Focused parser tests for expected and incomplete two-guest PCAPs."""

from pathlib import Path
import struct
import tempfile
import unittest

from vm_icmp_evidence import fixture_exchange, wire_checksum_valid

SERVER, CLIENT = (bytes.fromhex(f"52 54 00 77 00 0{i}") for i in (1, 2))
SERVER_IP, CLIENT_IP = (bytes((10, 77, 0, i)) for i in (1, 2))
DATA = b"orbita-ping-0123456789abcdef"


def checksum(data, at):
    padded = bytes(data) + (b"\x00" if len(data) & 1 else b"")
    total = sum(int.from_bytes(padded[i:i+2], "big") for i in range(0, len(padded), 2))
    while total > 0xffff:
        total = (total & 0xffff) + (total >> 16)
    data[at:at+2] = (0xffff ^ total).to_bytes(2, "big")
    assert wire_checksum_valid(bytes(data))


def frame(reply=False, data=DATA, wrong_ip=False, sequence=1, ipv4_flags=0):
    source, target = (SERVER, CLIENT) if reply else (CLIENT, SERVER)
    sip, dip = (SERVER_IP, CLIENT_IP) if reply else (CLIENT_IP, SERVER_IP)
    if wrong_ip:
        dip = bytes((10, 77, 0, 3))
    icmp = bytearray(bytes((0 if reply else 8, 0, 0, 0, 0x0b, 0x17, 0, sequence)) + data)
    checksum(icmp, 2)
    header = bytearray(struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(icmp), 0, ipv4_flags, 64, 1, 0, sip, dip))
    checksum(header, 10)
    return target + source + b"\x08\x00" + header + icmp


def pcap(*frames, endian="<"):
    header = struct.pack(endian + "IHHIIII", 0xa1b2c3d4, 2, 4, 0, 0, 2048, 1)
    return header + b"".join(
        struct.pack(endian + "IIII", 0, 0, len(packet), len(packet)) + packet for packet in frames
    )


class Evidence(unittest.TestCase):
    def test_exact_two_directions_and_order(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "trace"
            req, resp = frame(), frame(reply=True)
            path.write_bytes(pcap(req, resp))
            self.assertTrue(fixture_exchange(path))
            for frames in [(resp, req), (req,), (req, resp, resp), (req, frame(reply=True, wrong_ip=True)),
                           (req, frame(reply=True, sequence=2)), (req, frame(reply=True, data=DATA + b"x"))]:
                path.write_bytes(pcap(*frames))
                self.assertFalse(fixture_exchange(path))
            corrupt = resp[:-1] + bytes([resp[-1] ^ 1])
            path.write_bytes(pcap(req, corrupt))
            self.assertFalse(fixture_exchange(path))
            path.write_bytes(pcap(req, resp)[:-1])
            with self.assertRaises(ValueError):
                fixture_exchange(path)


    def test_valid_capture_header_in_either_byte_order(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "trace"
            for endian in ("<", ">"):
                path.write_bytes(pcap(frame(), frame(reply=True), endian=endian))
                self.assertTrue(fixture_exchange(path))

    def test_only_unfragmented_ipv4_with_no_reserved_flag_counts(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "trace"
            req = frame(ipv4_flags=0x4000)  # valid Don't Fragment bit alone
            path.write_bytes(pcap(req, frame(reply=True)))
            self.assertTrue(fixture_exchange(path))
            for flags in (0x8000, 0xc000, 0x2000, 0x2001, 0x0001):
                with self.subTest(flags=hex(flags)):
                    # Recompute IPv4 checksum so only flags decide validity.
                    path.write_bytes(pcap(req, frame(reply=True, ipv4_flags=flags)))
                    self.assertFalse(fixture_exchange(path))

    def test_damaged_capture_metadata_invalidates_wire_evidence(self):
        req, resp = frame(), frame(reply=True)
        good = pcap(req, resp)
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "trace"
            for index, kind, value, reason in (
                (6, "H", 3, "version"),
                (16, "I", len(req) - 1, "packet length"),
                (28, "I", 1_000_000, "timestamp"),
                (36, "I", len(req) + 1, "incomplete"),
                (36, "I", len(req) - 1, "incomplete"),
            ):
                with self.subTest(reason=reason, value=value):
                    modified = bytearray(good)
                    struct.pack_into("<" + kind, modified, index, value)
                    path.write_bytes(modified)
                    with self.assertRaisesRegex(ValueError, reason):
                        fixture_exchange(path)
            path.write_bytes(pcap(req, resp, b"short"))
            with self.assertRaisesRegex(ValueError, "packet length"):
                fixture_exchange(path)


if __name__ == "__main__":
    unittest.main()
