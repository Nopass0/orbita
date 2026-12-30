"""The package report can contain numbers and hashes, never page contents."""
import struct
from pathlib import Path
import unittest
from unittest.mock import patch

import desktop_library_report as report


def pair():
    source = bytearray(256)
    source[:7] = b"\x7fELF\x02\x01\x01"
    source[56] = 1
    source[120:128] = b"contents"
    source[-1] = 33
    module = bytearray(256)
    module[:8] = b"ORBIMG\x04\x01"
    struct.pack_into("<4I", module, 8, 0, 256, 1, 92)
    struct.pack_into("<7I", module, 64, 1, 1, 0, 0, 128, 128, 4096)
    module[120:128] = source[120:128]
    return source, module


class Report(unittest.TestCase):
    def test_only_mapping_records(self):
        result = report.mappings(*pair())
        self.assertEqual((result["phnum"], result["last"]), (1, 128))
        self.assertEqual(result["records"], [(1, 1, 0, 0, 128, 128, 4096)])
        self.assertNotIn("contents", str(result))
        self.assertNotEqual(result["source_sha256"], result["module_sha256"])

    def test_reject_bad_headers_and_modified_body(self):
        for i in (0, 8, 12, 16, 20, 24, 63, 92, 119, 120, 128, 255):
            source, module = pair()
            module[i] ^= 1
            with self.subTest(i=i), self.assertRaises(ValueError):
                report.mappings(source, module)

    def test_verify_the_package_before_reading(self):
        with patch.object(report.deb, "digest", return_value="other"), \
                patch.object(report.deb, "archive_members") as visit:
            with self.assertRaises(ValueError):
                report.inspect(Path("package"), "pin", Path("tool"))
            visit.assert_not_called()
