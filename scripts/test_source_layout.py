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

    def test_tls_and_dynamic_memory_ranges_do_not_assume_a_stored_template(self):
        data = sample() + bytes(16)

        def placement(offset, start, stored=0, memory=24):
            PROGRAM.pack_into(data, 64 + 3*56, 7, 4, offset, start, 0, stored, memory, 8)
            d = inspect(io.BytesIO(data), len(data))
            self.assertEqual(d["dynamic_header"], dict(
                owner=1, before=404, after=4140, writable=True,
                template_fits=True, same_delta=True, zero_fill=False))
            return d["tls"]["placement"]

        self.assertEqual(placement(8192, 12288), dict(
            owner=1, before=4096, after=488, writable=True,
            template_fits=True, same_delta=True, zero_fill=True))
        self.assertFalse(placement(8192, 12304)["same_delta"])
        self.assertFalse(placement(8208, 12304)["template_fits"])
        self.assertFalse(placement(8184, 12280, 16)["template_fits"])
        self.assertFalse(placement(8, 8)["writable"])
        self.assertIsNone(placement(8192, 12784))
        self.assertIsNone(placement(4096, 4096))
        self.assertIsNone(placement(4096, 8192, 8, 4))
        orphan = placement(0x7fff44556678, 12288)
        self.assertFalse(orphan["same_delta"])
        self.assertNotIn(str(0x7fff44556678), json.dumps(orphan))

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

    def test_position_is_measured_from_both_origins_in_a_shifted_load(self):
        from test_source_desktop_split import split, SYMBOLS, VERSIONS, GNU
        data = split()
        report = inspect(io.BytesIO(data), len(data))
        self.assertTrue(report["phdr"]["matches"])
        self.assertTrue(report["phdr"]["aligned_8"])
        self.assertTrue(report["interpreter"]["placement"]["canonical"])
        self.assertTrue(report["interpreter"]["placement"]["equal"])
        symbols = report["dynamic"]["symbols"]
        self.assertEqual(symbols["row"], dict(owner=0, before=SYMBOLS, after=0x14000-SYMBOLS-24))
        self.assertTrue(symbols["aligned_8"] and symbols["entry_24"])
        versions = report["dynamic"]["version_groups"]
        self.assertEqual(versions["shape"], "adjacent")
        self.assertEqual(versions["aux_delta"], [16]*13)
        self.assertEqual(versions["padding"], 4)
        for bias in (0, 1):
            PROGRAM.pack_into(data, 64+56, 3, 4, 0x24000, 0x27000+bias, 0, 28, 28, 1)
            data[0x24000:0x2401c] = data[0x300:0x31c]
            pos = inspect(io.BytesIO(data), len(data))["interpreter"]["placement"]
            self.assertFalse(pos["equal"])
            self.assertEqual(pos["same_delta"], bias == 0)
            self.assertEqual(pos["file"], dict(owner=3, before=0, after=0x1000-28))
            self.assertEqual(pos["address"]["before"], bias)
        data[64+48] = 4
        self.assertFalse(inspect(io.BytesIO(data), len(data))["phdr"]["matches"])
        self.assertLess(GNU - VERSIONS, 3584)

    def test_all_headers_then_all_auxiliaries_and_corrupt_chains(self):
        from test_source_desktop_split import split, VERSIONS, GNU
        from struct import pack_into
        data = split()
        packed = bytearray(GNU - VERSIONS)
        blocks = []
        offset = VERSIONS
        for i in range(13):
            n = int.from_bytes(data[offset+2:offset+4], "little")
            end = offset+16*(1+n)
            blocks.append((data[offset:offset+16], data[offset+16:end]))
            offset = end
        cursor = 13*16
        for i, (header, aux) in enumerate(blocks):
            packed[i*16:i*16+16] = header
            pack_into("<II", packed, i*16+8, cursor-i*16, 16 if i < 12 else 0)
            packed[cursor:cursor+len(aux)] = aux
            cursor += len(aux)
        data[VERSIONS:GNU] = packed

        def shape(d):
            return inspect(io.BytesIO(d), len(d))["dynamic"]["version_groups"]

        result = shape(data)
        self.assertEqual(result["shape"], "packed")
        self.assertEqual(result["header_next"], [16]*12 + [0])
        self.assertEqual(result["counts"], [7] + [4]*12)
        self.assertEqual(result["aux_delta"][0], 208)
        self.assertEqual(result["padding"], 4)
        for at, v in [(VERSIONS+8, 16), (VERSIONS+8, 0xffffffff), (VERSIONS+12, 0),
                      (VERSIONS+208+12, 1), (GNU - 4, 1)]:
            broken = data.copy()
            pack_into("<I", broken, at, v)
            self.assertEqual(shape(broken)["shape"], "other")
        self.assertNotIn("ld-linux", json.dumps(inspect(io.BytesIO(data), len(data))))

    def test_version_probe_does_not_read_other_permissions_or_gaps(self):
        from source_layout import version_groups, owner
        from unittest.mock import Mock
        read = Mock(side_effect=AssertionError)
        for flags, end in [(6, 0x1400), (4, 0x2000), (4, 0x1008), (4, 0x1000)]:
            spans = [dict(flags=flags, relative=0x1000, stored=0x2000)]
            fields = {10: 4096, 0x6ffffffe: 0x1000, 0x6fffffff: 1, 0x6ffffef5: end}
            self.assertIsNone(version_groups(read, spans, fields, [1]))
        read.assert_not_called()
        self.assertIsNone(owner(spans*2, 0x1000, 24))
