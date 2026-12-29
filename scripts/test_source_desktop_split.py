"""Four-load desktop clients. No input in this file is executable."""
from pathlib import Path
import platform
import shutil
from struct import pack_into, unpack_from
import subprocess
from tempfile import TemporaryDirectory, TemporaryFile
import unittest

from source_layout import summarize
from source_reader_probe import probe
from test_source_desktop_reader import TOOLS, NAMES

LIBRARIES = NAMES + (
    "libX11.so.6", "libXcomposite.so.1", "libXdamage.so.1", "libXext.so.6",
    "libXfixes.so.3", "libXrandr.so.2", "libasound.so.2", "libatk-1.0.so.0",
    "libatk-bridge-2.0.so.0", "libatspi.so.0", "libcups.so.2", "libdbus-1.so.3",
    "libexpat.so.1", "libgbm.so.1", "libgcc_s.so.1", "libnspr4.so", "libnss3.so",
    "libnssutil3.so", "libsmime3.so", "libudev.so.1", "libxcb.so.1", "libxkbcommon.so.0",
)
DIRECT = tuple(n for i, n in enumerate(LIBRARIES) if i not in (4, 7, 11, 12, 13))
TABLE, SYMBOLS = 0x23000, 0x1000
VERSYM = SYMBOLS + 36600
VERSIONS = VERSYM + 3052
GNU = VERSIONS + 1092
STRINGS = GNU + 456
PREFIX = 26462
LENGTH = PREFIX + 937
RELA = STRINGS + LENGTH + 1
LOADS = [(0, 0, 0x14000, 0x14000, 4), (0x15000, 0x14000, 0xd340, 0xd340, 5),
         (0x23340, 0x21340, 0x2c40, 0x2cc0, 6), (0x27000, 0x24000, 0x1000, 0x2800, 6)]
TAGS = [
    (2, 24), (3, 0x25200), (5, STRINGS), (6, SYMBOLS), (7, RELA), (8, 384), (9, 24),
    (10, LENGTH), (11, 24), (12, 0x15100), (13, 0x15200), (20, 7), (21, 0),
    (23, RELA + 384), (25, 0x24800), (26, 0x24900), (27, 16), (28, 16), (30, 8),
    (0x6ffffef5, GNU), (0x6ffffff0, VERSYM), (0x6ffffff9, 12), (0x6ffffffb, 0x8000001),
    (0x6ffffffe, VERSIONS), (0x6fffffff, 13),
]


def split(names=DIRECT, *, tags=None):
    """Keep the metadata distances but shrink all four load spans."""
    phdrs = [
        (6, 4, 64, 64, 12 * 56, 12 * 56, 8),
        (3, 4, 0x300, 0x300, 28, 28, 1),
        *((1, f, o, a, s, m, 4096) for a, o, s, m, f in LOADS),
        (2, 6, TABLE, TABLE + 0x2000, 16 * (len(names) + 26), 16 * (len(names) + 26), 8),
        (7, 4, 0x21340, 0x23340, 264, 2016, 32),
        (0x6474e551, 6, 0, 0, 0, 0, 0),
        (0x6474e552, 4, 0x21340, 0x23340, 0x2c40, 0x2cc0, 1),
        (0x6474e550, 4, 0x13000, 0x13000, 24, 24, 4),
        (4, 4, 0x320, 0x320, 20, 20, 4),
    ]
    data = bytearray(0x25000)
    pack_into("<16sHHIQQQIHHH", data, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1,
              0x15020, 64, 0, 0, 64, 56, len(phdrs))
    for i, (tag, flags, off, addr, size, mem, align) in enumerate(phdrs):
        pack_into("<II6Q", data, 64 + 56 * i, tag, flags, off, addr, addr, size, mem, align)
    data[0x300:0x31c] = b"/lib64/ld-linux-x86-64.so.2\0"
    entries = []
    cursor = PREFIX
    for name in names:
        raw = name.encode("ascii") + b"\0"
        entries.append((1, cursor))
        data[STRINGS + cursor:STRINGS + cursor + len(raw)] = raw
        cursor += len(raw)
    data[STRINGS + cursor:STRINGS + cursor + 4] = b"V1x\0"
    assert cursor + 4 < LENGTH
    at = VERSIONS
    for i in range(13):
        count = 7 if not i else 4
        step = 16 * (count + 1)
        pack_into("<HHIII", data, at, 1, count, entries[i][1], 16, step if i < 12 else 0)
        for j in range(count):
            pack_into("<IHHII", data, at + 16 * (j + 1), 0, 0, i + 2, cursor, 16 if j < count-1 else 0)
        at += step
    assert at + 4 == GNU
    entries += [(tag, (tags or {}).get(tag, value)) for tag, value in TAGS]
    for i, row in enumerate(entries):
        pack_into("<QQ", data, TABLE + 16 * i, *row)
    return data


PACKED_COUNTS = (1, 5, 14, 1, 4, 1, 1, 2, 1, 1, 4, 18, 2)


def pack_versions(data, start, counts):
    """Regroup inert rows using the observed sizes and all headers first."""
    headers = []
    at = start
    for _ in counts:
        n = unpack_from("<H", data, at + 2)[0]
        headers.append((data[at:at+16], data[at+16:at+32]))
        at += 16 * (1 + n)
    cursor = start + 16 * len(counts)
    assert at == cursor + 16 * sum(counts)
    for i, ((header, record), count) in enumerate(zip(headers, counts, strict=True)):
        at = start + i * 16
        data[at:at+16] = header
        pack_into("<H", data, at + 2, count)
        pack_into("<II", data, at + 8, cursor - at, 16 if i+1 < len(counts) else 0)
        for j in range(count):
            data[cursor:cursor+16] = record
            pack_into("<I", data, cursor + 12, 16 if j+1 < count else 0)
            cursor += 16
    return data


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld", "readelf")),
                     "requires Linux x64 GNU binutils")
class DesktopSplit(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.image = TOOLS["reader"](cls.root, desktop=True)
        cls.executables = []
        for base in (0x400000, 80 << 39):
            command = cls.root / f"reader-{base}"
            subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                            "-Ttext", hex(base), "-o", command, cls.root / "reader.o"], check=True)
            cls.executables.append(command)

    def check(self, data, expected=None):
        for command in self.executables:
            with TemporaryFile() as f:
                f.write(data)
                f.truncate((1 << 20) + 1)
                f.seek(0)
                result = subprocess.run([command], stdin=f, capture_output=True, timeout=5)
                self.assertEqual(result.stderr, b"")
                self.assertEqual(result.returncode, 126 if expected is None else 0)
                self.assertEqual(result.stdout, b"" if expected is None else expected)
                self.assertEqual(f.tell(), 736)

    def test_split_suffix_and_large_symbol_gap(self):
        from struct import pack
        prefix = pack("<8s4I", b"ORBRNG\x01\x01", 0x15020, 12, 4, 5)
        records = b"".join(pack("<5I", *row) for row in LOADS)
        for names in (DIRECT, DIRECT[::-1], NAMES, LIBRARIES):
            mask = sum(1 << LIBRARIES.index(name) for name in names)
            with self.subTest(mask=mask):
                expected = prefix + records + pack("<Q", mask)
                self.check(split(names), expected)
                self.check(pack_versions(split(names), VERSIONS, PACKED_COUNTS), expected)

    def test_packed_rows_must_match_both_independently_derived_cursors(self):
        aux = VERSIONS + 13*16
        for at, value in [
            (VERSIONS + 8, 0), (VERSIONS + 8, 0xffffffff), (VERSIONS + 8, 192),
            (VERSIONS + 12, 32), (VERSIONS + 12, 0), (VERSIONS + 16 + 8, 16),
            (VERSIONS + 16 + 8, 288), (VERSIONS + 12*16 + 12, 16),
            (VERSIONS + 16 + 4, PREFIX), (VERSIONS + 4, LENGTH),
            (aux + 8, LENGTH), (aux + 12, 16), (aux + 16 + 12, 0), (aux + 5*16 + 12, 16),
            (GNU - 8, 16), (GNU - 4, 1),
        ]:
            with self.subTest(at=at, value=value):
                data = pack_versions(split(), VERSIONS, PACKED_COUNTS)
                pack_into("<I", data, at, value)
                self.check(data)
        for count in (0, 6, 8, 65, 65535):
            with self.subTest(count=count):
                data = pack_versions(split(), VERSIONS, PACKED_COUNTS)
                pack_into("<H", data, VERSIONS + 2, count)
                self.check(data)

    def test_negative_layout_and_dependency_cases(self):
        for names in (DIRECT[1:], DIRECT + ("libmadeup.so.3",), DIRECT + ("libc.so.6",),
                      DIRECT + ("../libm.so.6",), LIBRARIES + ("libc.so.6",)):
            with self.subTest(imports=names[-1]):
                self.check(split(names))
        for tag, value in [(6, SYMBOLS + 8), (6, VERSYM), (0x6ffffff0, VERSYM + 2),
                           (0x6ffffffe, VERSIONS + 4), (0x6ffffffe, VERSIONS - 2),
                           (0x6ffffef5, VERSIONS - 4), (0x6ffffef5, GNU + 8),
                           (0x6ffffef5, STRINGS - 8), (7, RELA - 8), (10, LENGTH + 4),
                           (0x6fffffff, 14), (23, 0x14000), (12, 0x1000), (25, 0x500)]:
            with self.subTest(tag=tag, value=value):
                self.check(split(tags={tag: value}))
        for pos, value in [(0x300, 0), (GNU - 4, 1), (VERSIONS + 12, 16),
                           (VERSIONS + 16 + 8, LENGTH), (VERSIONS + 16 + 12, 0),
                           (TABLE + 8, 1), (TABLE + 8, 0xffffffff), (TABLE + 8, LENGTH),
                           (TABLE + 16 * 3 + 8, 256), (STRINGS + LENGTH - 1, 1),
                           *[(64 + i*56 + 4, 7) for i in (2, 3, 4, 5, 6, 7, 8)]]:
            with self.subTest(pos=pos, value=value):
                sample = split()
                pack_into("<I", sample, pos, value)
                self.check(sample)

    def test_each_new_catalog_bit_is_exact_and_three_loads_cannot_use_it(self):
        from struct import pack
        from test_source_desktop_reader import metadata
        header = pack("<8s4I", b"ORBRNG\x01\x01", 0x15020, 12, 4, 5)
        records = b"".join(pack("<5I", *row) for row in LOADS)
        for i, name in enumerate(LIBRARIES[15:], 15):
            with self.subTest(name=name):
                self.check(split(NAMES + (name,)), header + records + pack("<Q", 0x7fff | 1 << i))
        with TemporaryFile() as f:
            f.write(metadata(names=("libc.so.6", LIBRARIES[-1])))
            f.truncate(1 << 20)
            f.seek(0)
            result = subprocess.run([self.executables[0]], stdin=f, capture_output=True, timeout=5)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (126, b"", b""))

    def test_qa_summary_uses_the_real_reader_and_checks_extended_framing(self):
        from source_reader_probe import _reply
        path = self.root / "inert"
        path.write_bytes(split())
        with path.open("ab") as f:
            f.truncate((1 << 20) + 1)
        layout = summarize(path)
        summary = probe(path, layout)
        self.assertEqual(summary["profile"], "desktop")
        self.assertEqual(summary["result"], "ranges")
        self.assertEqual(summary["direct_imports"], 32)
        self.assertEqual(summary["records"], 4)
        self.assertEqual(summary["sequential_bytes"], 736)
        with path.open("rb") as f:
            rows = subprocess.check_output([self.executables[0]], stdin=f, timeout=5)
        self.assertEqual(unpack_from("<I", rows, 20), (5,))
        for bad in (rows[:-1], rows + b"!", rows[:-8] + bytes(8),
                    rows[:-8] + ((1 << 37) + 1).to_bytes(8, "little")):
            with self.assertRaises(ValueError):
                _reply(0, 736, bad, 12, layout["spans"])


if __name__ == "__main__":
    unittest.main()
