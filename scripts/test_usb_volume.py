from pathlib import Path
import runpy
import unittest
from unittest.mock import patch
import zlib

import usb_hid_receiver as wire

fixture = runpy.run_path(str(Path(__file__).with_name("qemu-usb-volume.py")))


class VolumeFixture(unittest.TestCase):
    def test_control_reports_have_independent_wire_layouts(self):
        for combo in [False, True]:
            keyboard = fixture["Controls"](combo)
            self.addCleanup(keyboard.close)
            sent = []
            keyboard.send = lambda kind, data, tag=0: sent.append((kind, data))
            keyboard.interrupt.set()
            for action in ["mute", "up", "down", None]:
                keyboard.press(action)
            self.assertTrue(all(kind == wire.INTERRUPT for kind, _ in sent))
            packets = [data for _, data in sent]
            self.assertTrue(all(data[:4] == b"\x82\0\x02\0" for data in packets))
            expected = ("0f08", "0f01", "0f04", "0f00") if combo else ("e200", "e900", "ea00", "0000")
            self.assertEqual(tuple(data[4:].hex() for data in packets), expected)

    def test_read_only_profile_validates_version_and_checksum(self):
        profile = fixture["profile"]
        valid = bytearray(72)
        valid[:5] = b"OBDP\6"
        valid[11] = 62
        valid[23] = 3
        valid[17:23] = bytes(range(6))
        valid[68:] = zlib.crc32(valid[:68]).to_bytes(4, "little")
        with patch("subprocess.check_output", return_value=bytes(valid)) as run:
            self.assertEqual(profile("verifier", Path("guest")), (62, True, bytes(range(6))))
            run.assert_called_once_with(["verifier", "read", Path("guest/disk.img"),
                                         "/etc/orbita-desktop.dat"], timeout=5)
        for wrong in [valid[:-1], valid[1:], valid[:11] + b"\0" + valid[12:]]:
            with patch("subprocess.check_output", return_value=bytes(wrong)), self.assertRaises(AssertionError):
                profile("verifier", Path("guest"))
