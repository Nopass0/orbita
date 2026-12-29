from pathlib import Path
import platform
import shutil
import struct
import tempfile
import unittest
from unittest.mock import patch

from source_layout import summarize, table_order
from source_reader_probe import _reply, probe, REPLY
from test_source_desktop_reader import metadata


class RangeChecks(unittest.TestCase):
    def test_bad_status_bad_size_and_mismatch_never_count_as_a_plan(self):
        h = REPLY.pack(b"ORBRNG\x01\x01", 1, 6, 1, 0)
        r = struct.pack("<5I", 0, 0, 60, 64, 5)
        span = dict(relative=0, offset=0, stored=60, memory=64, flags=5)
        for status, used, data in [(1, 400, b""), (126, 400, b"!"), (0, 400, h),
                                   (0, 401, h+r), (0, 400, h+r+b"\0"),
                                   (0, 400, h+r[:-4]+b"\6\0\0\0")]:
            with self.subTest(status=status, used=used), self.assertRaises(ValueError):
                _reply(status, used, data, 6, [span])
        self.assertEqual(_reply(0, 400, h+r, 6, [span])["records"], 1)

    def test_order_is_relative_and_must_fit_one_read_only_range(self):
        data = {5: 1216, 6: 100, 7: 1600, 10: 384, 0x6ffffff0: 256,
                0x6ffffffe: 384, 0x6fffffff: 3}
        span = dict(relative=0, stored=1601, flags=4)
        result = table_order([span], data, [16, 24])
        self.assertEqual(result["groups"], 3)
        self.assertEqual(result["order"][:4], ["symbols", "versym", "versions", "strings"])
        self.assertEqual(result["gaps"][:4], [156, 128, 832, 16])
        self.assertIsNone(table_order([span], data, [384]))
        for change in (dict(flags=5), dict(stored=1600), dict(relative=101)):
            self.assertIsNone(table_order([{**span, **change}], data, [16]))

    def test_outside_profiles_do_not_spawn_a_program(self):
        with patch("subprocess.run", side_effect=AssertionError):
            for length in (0, 63, (320 << 20)+1):
                self.assertEqual(probe(None, dict(bytes=length, pie=True))["result"], "outside")


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld")), "requires GNU binutils")
class HostReader(unittest.TestCase):
    def test_original_bytes_are_only_stdin_to_a_pinned_reader(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "not an executable"
            path.write_bytes(metadata())
            path.chmod(0o600)
            first = probe(path, summarize(path))
            self.assertEqual((first["profile"], first["result"]), ("compact", "declined"))
            with path.open("ab") as f:
                f.truncate((1 << 20)+1)
            good = summarize(path)
            second = probe(path, good)
            self.assertEqual((second["profile"], second["records"]), ("desktop", 3))
            self.assertNotEqual(first["reader_sha256"], second["reader_sha256"])
            self.assertEqual(path.read_bytes()[:0x6000], metadata())
            path.write_bytes(metadata())
            with self.assertRaisesRegex(ValueError, "file changed"):
                probe(path, good)
