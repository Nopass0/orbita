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

    def test_placement_tracks_split_metadata_without_leaking_addresses(self):
        from source_layout import placements
        data = {5: 12288, 6: 160, 7: 1280, 8: 120, 10: 92, 0x6ffffff0: 256,
                0x6ffffffe: 384, 0x6ffffffb: 0x08000001, 4: 0x123400000000}
        r = dict(relative=0, stored=1600, flags=4)
        rw = dict(relative=12288, stored=92, flags=6)
        result = placements([r, rw], data, [21, 56])
        self.assertTrue(result["pie"])
        self.assertFalse(result["other_flags"])
        self.assertIsNone(result["owners"]["hash"])
        self.assertEqual(result["owners"]["strings"], 1)
        self.assertEqual(result["tables"]["0"]["gaps"], [96, 128, 896])
        self.assertEqual(result["tables"]["1"]["gaps"], [21, 71])
        self.assertNotIn(str(data[4]), repr(result))
        self.assertIsNone(placements([r], data, []))
        self.assertIsNone(placements([r], data, [21])["owners"]["strings"])
        data[30] = 4
        self.assertTrue(placements([r], data, [21])["other_flags"])

    def test_outside_profiles_do_not_spawn_a_program(self):
        with patch("subprocess.run", side_effect=AssertionError):
            for length in (0, 63, (320 << 20)+1):
                self.assertEqual(probe(None, dict(bytes=length, pie=True))["result"], "outside")


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld")), "requires GNU binutils")
class HostReader(unittest.TestCase):
    def test_refusal_markers_are_reviewed_and_never_accept_a_program(self):
        from source_reader_refusal import SOURCE, TEXT_HASH, refusal
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            test = root / "plain"
            test.write_bytes(bytes(64))
            with test.open("rb") as stream:
                for profile in ("compact", "desktop"):
                    line = refusal(root, profile, stream, 64)
                    self.assertIn(".Lbad", SOURCE.read_text().splitlines()[line - 1])
                    with self.assertRaisesRegex(ValueError, "not reproduced"):
                        refusal(root, profile, stream, 63)
                    with patch.dict(TEXT_HASH, {profile: "0" * 64}), self.assertRaisesRegex(ValueError, "diagnostic"):
                        refusal(root, profile, stream, 64)
            test.write_bytes(metadata())
            with test.open("rb") as stream, self.assertRaisesRegex(ValueError, "not reproduced"):
                refusal(root, "desktop", stream, 0)

    def test_original_bytes_are_only_stdin_to_a_pinned_reader(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "not an executable"
            path.write_bytes(metadata())
            path.chmod(0o600)
            first = probe(path, summarize(path))
            self.assertEqual((first["profile"], first["result"]), ("compact", "declined"))
            self.assertGreater(first["refusal_line"], 0)
            with path.open("ab") as f:
                f.truncate((1 << 20)+1)
            good = summarize(path)
            second = probe(path, good)
            self.assertEqual((second["profile"], second["records"]), ("desktop", 3))
            self.assertNotIn("refusal_line", second)
            self.assertNotEqual(first["reader_sha256"], second["reader_sha256"])
            self.assertEqual(path.read_bytes()[:0x6000], metadata())
            path.write_bytes(metadata())
            with self.assertRaisesRegex(ValueError, "file changed"):
                probe(path, good)
