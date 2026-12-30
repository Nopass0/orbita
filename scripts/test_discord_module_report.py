"""Static module records only, with a synthetic empty TLS template."""
from hashlib import sha256
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import discord_client as client
import discord_module_report as report
from test_discord_client import package


def sample(gap):
    source = bytearray(12288)
    records = [(1, 4, 0, 0, 512, 512, 4096), (1, 5, 4096, 4096, 16, 16, 4096),
               (1, 6, 8192, 8192, 128, 128, 4096), (2, 6, 8192, 8192, 64, 64, 8),
               (7, 4, 8192, 8192 - gap, 0, 16, 8)]
    struct.pack_into("<16sHHIQQQIHHH", source, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1,
                     0, 64, 0, 0, 64, 56, len(records))
    for i, (code, flags, off, addr, stored, total, align) in enumerate(records):
        struct.pack_into("<II6Q", source, 64 + 56*i, code, flags, off, addr, addr, stored, total, align)
    source[4096:4104] = b"contents"
    return bytes(source)


class Modules(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.file = self.root / "sample"

    def approval(self, source):
        self.file.write_bytes(source)
        pin = (len(source), sha256(source).hexdigest())
        self.enterContext(patch.object(report, "PIN", pin))
        return dict(role="library", executable_mode=False, bytes=pin[0], sha256=pin[1],
                    needed=sorted(report.NEEDED))

    def test_shape_excludes_contents_and_rejects_ambiguous_directories(self):
        for gap in (0, 16):
            shape = report.tls_shape(sample(gap))
            self.assertEqual(shape, dict(flags=4, stored=0, memory=16, alignment=8,
                                         file_gap=0, address_gap=gap, alignment_residue=0))
        source = sample(0)
        for offset, value in [(32, 0), (54, 0), (56, 99), (64, 7), (64+56*4, 4)]:
            with self.assertRaises(ValueError):
                report.tls_shape(source[:offset] + bytes([value]) + source[offset+1:])

    def test_wrong_hash_mode_or_imports_stop_before_reader(self):
        image = self.approval(sample(0))
        with patch.object(report.subprocess, "run") as tool:
            for field, value in [("role", "program"), ("executable_mode", True), ("bytes", 2),
                                 ("sha256", "0"*64), ("needed", ["libc.so.6"])]:
                with self.assertRaises(ValueError):
                    report.inspect(self.file, image | {field: value})
            self.file.write_bytes(sample(16))
            with self.assertRaises(ValueError):
                report.inspect(self.file, image)
            tool.assert_not_called()

    def test_exactly_one_selected_module(self):
        source = sample(0)
        entry = ("files/" + report.NAME, source)
        with patch.object(client, "inspect_image", return_value={}), \
                patch.object(report, "inspect", return_value={"result": "declined"}) as inspect:
            info = client.inventory(package(entry), self.root, module_report=True)
            self.assertEqual(info["images"][0]["module"]["result"], "declined")
            inspect.assert_called_once()
            for name in ["not-the-library.so", "another/" + report.NAME]:
                raw = package((name, source)) if name.startswith("not") else package(entry, (name, source))
                with self.assertRaises(ValueError):
                    client.inventory(raw, self.root, module_report=True)

    def test_checked_host_tool_never_executes_the_input(self):
        if not report.TOOL.is_file():
            self.skipTest("requires the source_module host reader")
        for gap, outcome in [(0, "mapped"), (16, "declined")]:
            image = self.approval(sample(gap))
            info = report.inspect(self.file, image)
            self.assertEqual(info["result"], outcome)
            self.assertEqual(info["tls"]["address_gap"], gap)
            self.assertNotIn("contents", repr(info))
            self.assertEqual(self.file.read_bytes(), sample(gap))
            if not gap:
                self.assertEqual(len(info["records"]), 5)
                self.assertEqual(info["source_sha256"], image["sha256"])
            else:
                self.assertNotIn("records", info)
