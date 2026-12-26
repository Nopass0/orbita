"""Checks the upstream fixture contracts without running a third-party program."""
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    upstream = runpy.run_path(str(HERE / "qemu-compat-upstream.py"))


class UpstreamFixture(unittest.TestCase):
    def test_unknown_windows_images_are_rejected_before_writing_the_disk(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "untrusted"
            for xxd, size in ((True, 44688), (False, 44184)):
                for length in (size - 1, size, size + 1):
                    source.write_bytes(b"MZ" + bytes(length - 2))
                    with self.assertRaises(ValueError):
                        upstream["prepare_windows"](source, root, xxd=xxd)
                    self.assertEqual(list(root.iterdir()), [source])

    def test_hex_columns_decode_and_denial_each_require_exact_output(self):
        expected = {
            "columns": b"0007FF804F726269\n746120C2B7205769\n6E646F777320F09F\nAA900A\n",
            "decoded": "Orbita · Windows\n".encode("utf-8"),
            "denied": b"xxd: error opening input file: sample.bin\n",
        }
        self.assertEqual([label for label, _ in upstream["XXD_CASES"]], list(expected))
        for label, data in expected.items():
            for changed in [b"", data[:-1], data + data, data.lower(), b"not available\n"]:
                if changed != data:
                    self.assertFalse(upstream["verify"](changed, label, False, False, xxd=True))
            self.assertTrue(upstream["verify"](data, label, False, False, xxd=True))
            self.assertFalse(upstream["verify"](data, label, True, False))
        self.assertFalse(upstream["verify"](expected["denied"], "bad", False, False, xxd=True))

    def test_previous_linux_and_windows_markers_are_disjoint(self):
        verify = upstream["verify"]
        for windows, line in ((True, b"Version: 2026-09-15"), (False, b"1.2.4 DECOMPRESS_ONLY")):
            self.assertTrue(verify(line, "version", windows, False))
            self.assertFalse(verify(line, "version", not windows, False))
            self.assertFalse(verify(line, "version", windows, False, xxd=True))
