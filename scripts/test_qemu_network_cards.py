"""Small deterministic tests for the private guest trace counter."""
import io
from pathlib import Path
import runpy
import struct
import unittest
from unittest.mock import patch


CARDS = runpy.run_path(str(Path(__file__).with_name("qemu-network-cards.py")))
PORT = 43210
GUEST = bytes.fromhex(CARDS["MAC"].replace(":", ""))
HOST = bytes.fromhex("52550a470002")


def ethernet(to_guest, *, peer=GUEST, port=PORT, flags=0x4000, words=5, protocol=6):
    endpoints = peer + HOST if to_guest else HOST + peer
    ports = (port, 30000) if to_guest else (30000, port)
    packet = struct.pack("!BBHHHBBH8s", 0x40 | words, 0, words * 4 + 20, 1,
                         flags, 64, protocol, 0, b"")
    return (endpoints + b"\x08\x00" + packet + bytes(max(0, words - 5) * 4)
            + struct.pack("!HH", *ports) + bytes(16))


def count(packets, *, order="<", link=1, trailer=b""):
    content = bytearray(struct.pack(order + "IHHIIII", 0xa1b2c3d4, 2, 4, 0, 0, 2048, link))
    for packet in packets:
        content.extend(struct.pack(order + "IIII", 1, 0, len(packet), len(packet)))
        content.extend(packet)
    content.extend(trailer)
    return CARDS["http_frames"](io.BytesIO(content), PORT)


class HttpFrames(unittest.TestCase):
    def test_exact_nic_and_service_in_both_directions(self):
        for order in ("<", ">"):
            self.assertEqual(count([
                ethernet(True), ethernet(True, words=6), ethernet(False),
                ethernet(True, peer=b"\x01" * 6), ethernet(False, peer=b"\x02" * 6),
                ethernet(True, port=9000), ethernet(False, port=9999),
                ethernet(True, protocol=17), ethernet(False, flags=0x2000),
                ethernet(True, flags=1), ethernet(False, words=4),
            ], order=order), (2, 1))

    def test_refuses_truncated_and_oversized_records(self):
        for trailer in (b"\x00", struct.pack("<IIII", 0, 0, 2049, 2049),
                        struct.pack("<IIII", 0, 0, 100, 100) + bytes(90)):
            with self.assertRaises(ValueError):
                count([], trailer=trailer)
        with self.assertRaises(ValueError):
            count([], link=101)
        with self.assertRaises(ValueError):
            CARDS["http_frames"](io.BytesIO(b"not a capture"), PORT)


class Carrier(unittest.TestCase):
    def test_desktop_cable_insertion_waits_for_offline_interface_and_new_lease(self):
        log = [
            "mac=" + CARDS["MAC"] + " link=false",
            "ethernet selected=e1000e link=false speed_mbps=0",
            "eth-e1000e 0.0.0.0/32 down",
            "network inventory pci_nics=1 interfaces=2",
            "gui timings backend=gop",
        ]
        commands = []

        class Qmp:
            def call(self, command, **args):
                request = args.get("command-line", command)
                commands.append(request)
                if request == "set_link primary on":
                    log.extend(["ethernet carrier=e1000e link=true", "eth-e1000e " + CARDS["LEASE"]])
                return ""

        def wait(serial, timeout, condition, marker):
            data = "\n".join(log)
            if not condition(data):
                raise TimeoutError(marker)
            return data

        with patch.dict(CARDS["UI"], {"wait_for": wait}), patch("builtins.print"):
            CARDS["exercise"](Qmp(), None, None, "e1000e", 1, False, True, False, True)
            self.assertEqual(commands, ["set_link primary off", "cont", "set_link primary on"])
            del log[-2:]
            log.append("dhcp bound ok")
            commands.clear()
            with self.assertRaisesRegex(RuntimeError, "offline state"):
                CARDS["exercise"](Qmp(), None, None, "e1000e", 1, False, True, False, True)
            self.assertNotIn("set_link primary on", commands)

    def test_unclaimed_driver_fails_without_waiting_for_an_impossible_lease(self):
        class Qmp:
            def call(self, command, **kwargs):
                return ""

        boot = "ethernet PCI Intel 82576 · 8086:10c9 rev 01 · unbound\nnetwork inventory pci_nics=1"
        with patch.dict(CARDS["UI"], {"wait_for": lambda *args: boot}):
            with self.assertRaisesRegex(RuntimeError, "igb was not selected"):
                CARDS["exercise"](Qmp(), None, None, "igb", 1, True, True, False)

    def test_phy_startup_does_not_count_as_reconnection(self):
        log = [
            "ethernet PCI Intel 82576 · 8086:10c9 rev 01 · active",
            "mac=" + CARDS["MAC"] + " link=false",
            "ethernet selected=igb link=false speed_mbps=0",
            "network inventory pci_nics=1 interfaces=2",
            "ethernet carrier=igb link=true",
            "gui timings backend=gop",
            "eth-igb " + CARDS["LEASE"],
        ]

        class Qmp:
            def call(self, command, **args):
                if command == "human-monitor-command" and args["command-line"].endswith("off"):
                    log.append("ethernet carrier=igb link=false")
                return ""

        def wait(serial, timeout, condition, marker):
            boot = "\n".join(log)
            if not condition(boot):
                raise TimeoutError(marker)
            return boot

        with patch.dict(CARDS["UI"], {"wait_for": wait}):
            with self.assertRaisesRegex(TimeoutError, "carrier=igb link=true"):
                CARDS["exercise"](Qmp(), None, None, "igb", 1, True, True, False)


if __name__ == "__main__":
    unittest.main()
