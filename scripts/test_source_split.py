"""The test payload contains inert bytes only. Execute only the pinned reader."""
from pathlib import Path
import platform
import shutil
import struct
import tempfile
import unittest

from source_layout import HEADER, PROGRAM, TAG, summarize
from source_reader_probe import probe

TABLE = 0x6300
VERSYM = 0x1000
VERSIONS = VERSYM + 220
GNU = VERSIONS + 308
HASH = GNU + 28
STRINGS = HASH + 888
SYMBOLS = 0xb040
SIZE = 1533
LIBS = ("libc.so.6", "libgcc_s.so.1", "libpthread.so.0")


def sample(names=LIBS):
    """Five private loads, split dynamic symbols and a 4-aligned version list."""
    file = bytearray(0x9000)
    headers = [
        (6, 4, 64, 64, 728, 728, 8),
        (3, 4, 0x320, 0x320, 28, 28, 1),
        (1, 4, 0, 0, 0x5000, 0x5000, 4096),
        (1, 5, 0x5000, 0x6000, 0x1000, 0x1000, 4096),
        (1, 6, 0x6000, 0x8000, 0x1000, 0x1000, 4096),
        (1, 6, 0x7000, 0xa000, 0x1000, 0x1000, 4096),
        (1, 6, 0x8000, 0xb000, 2704, 2704, 4096),
        (7, 4, 0x6000, 0x8000, 0, 24, 8),
        (2, 6, TABLE, TABLE+0x2000, 480, 480, 8),
        (0x6474e552, 4, 0x6000, 0x8000, 4096, 4096, 1),
        (0x6474e550, 4, 0x4000, 0x4000, 64, 64, 4),
        (0x6474e551, 6, 0, 0, 0, 0, 0),
        (4, 4, 0x360, 0x360, 24, 24, 4),
    ]
    HEADER.pack_into(file, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1, 0x6040, 64, 0, 0, 64, 56, len(headers), 0, 0, 0)
    for i, (tag, flags, off, addr, size, mem, align) in enumerate(headers):
        PROGRAM.pack_into(file, 64+56*i, tag, flags, off, addr, addr, size, mem, align)
    file[0x320:0x33c] = b"/lib64/ld-linux-x86-64.so.2\0"
    struct.pack_into("<II", file, HASH, 110, 110)
    fields = [(5, STRINGS), (10, SIZE), (6, SYMBOLS), (11, 24), (7, 0x2400), (8, 24), (9, 24),
              (4, HASH), (0x6ffffef5, GNU), (0x6ffffff0, VERSYM), (0x6ffffffe, VERSIONS),
              (0x6fffffff, 3), (0x6ffffffb, 0x08000001), (30, 8)]
    row = VERSIONS
    for i, name in enumerate(names):
        offset = 1336 + i*34
        text = name.encode("ascii")+b"\0"
        file[STRINGS+offset:STRINGS+offset+len(text)] = text
        fields.append((1, offset))
        if i >= 3:
            continue
        count = 14 if i == 0 else 1
        struct.pack_into("<HHIII", file, row, 1, count, offset, 16, 0 if i == 2 else (count+1)*16)
        row += 16
        for j in range(count):
            struct.pack_into("<IHHII", file, row, 1, 0, j+2, 32, 16 if j+1 < count else 0)
            row += 16
    for i, (key, value) in enumerate(fields):
        TAG.pack_into(file, TABLE + 16*i, key, value)
    return file


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld")), "requires GNU binutils")
class SplitSymbols(unittest.TestCase):
    def read(self, data):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"input"
            path.write_bytes(data)
            return probe(path, summarize(path))

    def test_positions_checked_against_every_load(self):
        reply = self.read(sample())
        self.assertEqual((reply["sequential_bytes"], reply["records"]), (792, 5))
        self.assertEqual(reply["result"], "ranges")
        self.assertEqual(self.read(sample(LIBS[::-1]))["result"], "ranges")

    def test_packed_lists_reject_overlapping_or_unclaimed_records(self):
        from test_source_desktop_split import pack_versions
        data = pack_versions(sample(), VERSIONS, (3, 1, 12))
        self.assertEqual(self.read(data)["result"], "ranges")
        for at, value in [(8, 32), (12, 240), (16+8, 48), (32+12, 16),
                          (48+12, 0), (48+2*16+12, 16), (48+15*16+8, SIZE)]:
            with self.subTest(at=at, value=value):
                bad = data.copy()
                struct.pack_into("<I", bad, VERSIONS + at, value)
                self.assertEqual(self.read(bad)["result"], "declined")

    def test_interpreter_after_all_symbols_uses_the_same_initialized_tail(self):
        from test_source_desktop_split import pack_versions
        original = pack_versions(sample(), VERSIONS, (3, 1, 12))
        row = 64 + 56
        struct.pack_into("<Q", original, TABLE + 16*2 + 8, 0xb000)

        def moved(offset=2640, address=None):
            data = original.copy()
            at = 0x8000 + offset
            va = 0xb000 + offset if address is None else address
            struct.pack_into("<QQQ", data, row + 8, at, va, va)
            data[at:at+28] = data[0x320:0x33c]
            data[0x320:0x33c] = bytes(28)
            return data

        for offset in (2640, 2676):
            self.assertEqual(self.read(moved(offset))["result"], "ranges")
        for data in (moved(2639), moved(2677), moved(2640, 0xb000),
                     moved(2640, 0x8000+2640), moved(2640, 0xb000+2640+(1 << 32))):
            self.assertEqual(self.read(data)["result"], "declined")
        for at, value in [(0x8000+2640, 0), (0x8000+2667, 1), (64+6*56+4, 4)]:
            data = moved()
            data[at] = value
            self.assertEqual(self.read(data)["result"], "declined")
        data = moved()
        struct.pack_into("<Q", data, TABLE+16*2+8, 0x1300)
        self.assertEqual(self.read(data)["result"], "declined")

    def test_pure_tbss_in_a_gap_is_not_an_initialized_mapping(self):
        def check(offset=0x6000, start=0x7000, width=0, length=24, alignment=8, flags=4):
            data = sample()
            PROGRAM.pack_into(data, 64+7*56, 7, flags, offset, start, start, width, length, alignment)
            return self.read(data)["result"]
        self.assertEqual(check(), "ranges")
        self.assertEqual(check(offset=0x8000, start=0x9000, length=0x1000), "ranges")
        for case in (dict(width=1), dict(flags=6), dict(length=0), dict(alignment=3),
                     dict(offset=0x8008), dict(start=0xaff0), dict(start=0x7001),
                     dict(start=0xffffffF8), dict(length=1 << 32)):
            with self.subTest(**case):
                self.assertEqual(check(**case), "declined")
        data = sample()
        struct.pack_into("<Q", data, 64 + 8*56 + 16, 0x9300)
        self.assertEqual(self.read(data)["result"], "declined")

    def test_names_versions_and_backing_cannot_be_forged(self):
        for at, fmt, value in [
            (TABLE+16*14+8, "Q", SIZE), (TABLE+16*15+8, "Q", SIZE+1),
            (TABLE+16*16+8, "Q", 0xffffffff), (64+5*56+4, "I", 4),
            (HASH, "I", 0), (HASH, "I", 0xffffffff), (HASH+4, "I", 111),
            (HASH+4, "I", 0), (TABLE+16*2+8, "Q", SYMBOLS+8),
            (TABLE+16*2+8, "Q", 0x8000), (TABLE+16*7+8, "Q", GNU-4),
            (TABLE+16*8+8, "Q", GNU+8), (TABLE+16*10+8, "Q", VERSIONS+2),
            (TABLE+16*10+8, "Q", STRINGS), (TABLE+16*11+8, "Q", 2),
            (STRINGS+1336, "B", ord("/")), (STRINGS+SIZE-1, "B", 1),
            (VERSIONS+4, "I", 1337), (GNU-1, "B", 1), (64+6*56+4, "I", 7),
            (64+6*56+40, "Q", 2705), (TABLE+16*13+8, "Q", 4),
        ]:
            data = sample()
            struct.pack_into("<"+fmt, data, at, value)
            with self.subTest(at=at, value=value):
                self.assertEqual(self.read(data)["result"], "declined")
        # Moved symbols cannot share the last span with other control tables.
        for header in (7, 8):
            data = sample()
            struct.pack_into("<QQQ", data, 64+56*header+8, 0x8000, 0xb000, 0xb000)
            if header == 8:
                data[0x8000:0x8000+480] = data[TABLE:TABLE+480]
            with self.subTest(header=header):
                self.assertEqual(self.read(data)["result"], "declined")
        data = sample()
        TAG.pack_into(data, TABLE+16*17, 3, 0xb000)
        self.assertEqual(self.read(data)["result"], "declined")
        for bad in ("libunknown.so", "libc.so.6", "libgcc_s.so.1.bak"):
            with self.subTest(name=bad):
                self.assertEqual(self.read(sample((LIBS[0], bad, LIBS[2])))["result"], "declined")
