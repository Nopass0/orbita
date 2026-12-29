import io
import json
from pathlib import Path
import tempfile
import unittest

from source_layout import HEADER, LIMIT, PROGRAM, TAG, inspect, summarize


def sample():
    data = bytearray(8192)
    HEADER.pack_into(data, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1, 31, 64, 0, 0, 64, 56, 4, 0, 0, 0)
    records = [
        (1, 5, 0, 0, 0, 4096, 4096, 4096),
        (1, 6, 4096, 8192, 8192, 4096, 4608, 4096),
        (2, 6, 4500, 8596, 8596, 64, 64, 8),
        (0x6474e551, 6, 0, 0, 0, 0, 0, 16),
    ]
    for n, fields in enumerate(records):
        PROGRAM.pack_into(data, 64 + n * 56, *fields)
    for n, pair in enumerate(((1, 44), (1, 8), (5, 0x7fff11223344), (0, 0))):
        TAG.pack_into(data, 4500 + 16 * n, *pair)
    data[-7:] = b"private"
    return data


class Layout(unittest.TestCase):
    def test_only_bounded_structure_is_read_and_no_application_text_or_pointer_is_reported(self):
        class Meter(io.BytesIO):
            def read(self, size):
                reads.append((self.tell(), size))
                return super().read(size)
        reads = []
        data = sample()
        d = inspect(Meter(data), len(data))
        self.assertEqual(reads, [(0, 64), (64, 4 * 56), (4500, 64)])
        self.assertEqual(d["mapped_span"], 16384)
        self.assertEqual(d["stack"]["flags"], 6)
        self.assertEqual(d["dynamic"], dict(offset=4500, bytes=64, needed=2, tags=[5], names_span=36))
        self.assertEqual([r["flags"] for r in d["spans"]], [5, 6])
        self.assertNotIn("private", json.dumps(d))
        self.assertNotIn(str(0x7fff11223344), json.dumps(d))

    def test_invalid_sizes_and_truncated_reads(self):
        for length in (0, 63, LIMIT + 1, 8191):
            with self.assertRaises(ValueError):
                inspect(io.BytesIO(sample()), length)
        with self.assertRaises(ValueError):
            inspect(io.BytesIO(sample()[:4559]), 8192)
        with tempfile.TemporaryDirectory() as root:
            file = Path(root) / "truncated"
            self.assertIsNone(summarize(file))
            file.write_bytes(sample()[:140])
            self.assertIsNone(summarize(file))

    def test_bad_ranges_duplicate_metadata_and_missing_dynamic_terminator(self):
        for offset, width, value in [
            (18, 2, 183), (32, 8, 2**64-1), (54, 2, 55), (56, 2, 65),
            (64+4, 4, 8), (64+48, 8, 6), (64+56+16, 8, 0),
            (64+56+40, 8, 120), (64+56+16, 8, 2**64-4096),
            (64+112+32, 8, 0), (64+112+32, 8, 63),
            (64+112+8, 8, 8160), (64+168, 4, 2), (4500+48, 8, 1),
        ]:
            with self.subTest(offset=offset, value=value):
                data = sample()
                data[offset:offset+width] = value.to_bytes(width, "little")
                with self.assertRaises(ValueError):
                    inspect(io.BytesIO(data), len(data))

    def test_four_spans_are_not_confused_with_eligibility(self):
        data = sample()
        PROGRAM.pack_into(data, 64+112, 1, 4, 4096, 16384, 0, 16, 16, 4096)
        PROGRAM.pack_into(data, 64+168, 1, 6, 4096, 24576, 0, 16, 16, 4096)
        d = inspect(io.BytesIO(data), len(data))
        self.assertEqual(len(d["spans"]), 4)
        self.assertNotIn("dynamic", d)
        self.assertNotIn("admitted", d)
