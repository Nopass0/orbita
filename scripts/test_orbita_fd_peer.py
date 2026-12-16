"""Local fixture tests; no sockets, QEMU, or external DNS needed."""
from pathlib import Path
import runpy
import struct
import unittest

SCRIPTS = Path(__file__).parent
PEER = runpy.run_path(str(SCRIPTS / "orbita-fd-peer.py"))
GUEST_MAC = bytes.fromhex("525400123456")
GUEST_IP = bytes((10, 0, 2, 15))
GATEWAY = PEER["GATEWAY"]
DNS = runpy.run_path(str(SCRIPTS / "orbita-test-dns.py"))


def dns_frame(name, destination=GATEWAY, port=5399):
    query = bytes.fromhex("1242") + name
    udp = struct.pack("!HHHH", 53000, port, len(query) + 8, 0) + query
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, len(udp) + 20, 0,
                     0, 64, 17, 0, GUEST_IP, destination)
    return PEER["MAC"] + GUEST_MAC + bytes.fromhex("0800") + ip + udp


class LocalPeer(unittest.TestCase):
    def test_fixed_dns_question_and_response(self):
        frame = PEER["answer"](dns_frame(DNS["QUERY"]))
        self.assertEqual(frame[:6], GUEST_MAC)
        self.assertEqual(frame[26:34], GATEWAY + GUEST_IP)
        self.assertEqual(PEER["checksum"](frame[14:34]), 0)
        self.assertEqual(struct.unpack("!HH", frame[34:38]), (5399, 53000))
        self.assertEqual(frame[42:], DNS["reply"](bytes.fromhex("1242") + DNS["QUERY"]))

    def test_diagnostic_names_only_the_built_in_fixture(self):
        fixed = PEER["answer"](dns_frame(DNS["QUERY"]))
        self.assertEqual(PEER["describe_reply"](fixed[42:]),
                         "FD_FIXTURE_DNS_DETAIL orbita.test 1 0 1")
        other = PEER["answer"](dns_frame(DNS["QUERY"].replace(b"orbita", b"otherx")))
        self.assertEqual(PEER["describe_reply"](other[42:]),
                         "FD_FIXTURE_DNS_DETAIL <other> 1 3 0")
        self.assertIsNone(PEER["describe_reply"](b""))

    def test_does_not_answer_other_gateway_port_or_name(self):
        for frame in (dns_frame(DNS["QUERY"], destination=bytes((10, 0, 2, 3))),
                      dns_frame(DNS["QUERY"], port=53)):
            self.assertIsNone(PEER["answer"](frame))
        # Unknown names still go through the loopback resolver fixture and get
        # an NXDOMAIN reply, but no other gateway/port is served.
        other = PEER["answer"](dns_frame(DNS["QUERY"].replace(b"orbita", b"otherx")))
        self.assertIsNotNone(other)
        self.assertEqual(other[44:46], b"\x81\x83")

    def test_arp_is_limited_to_the_fixture_address(self):
        header = bytes.fromhex("ffffffffffff") + GUEST_MAC + bytes.fromhex("0806")
        arp = bytes.fromhex("0001080006040001") + GUEST_MAC + GUEST_IP + bytes(6)
        frame = PEER["answer"](header + arp + GATEWAY)
        self.assertEqual(frame[20:22], bytes.fromhex("0002"))
        self.assertEqual(frame[22:], PEER["MAC"] + GATEWAY + GUEST_MAC + GUEST_IP)
        self.assertIsNone(PEER["answer"](header + arp + bytes((10, 0, 2, 3))))
