"""Exercise the reviewed reader on inert, sparse five-load metadata."""
from pathlib import Path
import platform
import shutil
from struct import pack, pack_into
import subprocess
from tempfile import TemporaryDirectory
import unittest

from source_layout import summarize
from source_reader_probe import _reply, probe
from test_source_desktop_reader import TOOLS

FILE = 9_678_384
ENTRY = 0x268BA0
LOADS = [
    (0, 0, 0x267B60, 0x267B60, 4),
    (0x268B80, 0x267B80, 0x67A630, 0x67A630, 5),
    (0x8E41B0, 0x8E21B0, 0x51E80, 0x52E50, 6),
    (0x937030, 0x934030, 0x4F70, 0x7164, 6),
    (0x93F000, 0x939000, 5128, 5128, 6),
]
SYMBOLS, SYMBOL_FILE = LOADS[-1][:2]
DYNAMIC = 9_646_800
NAMES = (b"libdl.so.2", b"libpthread.so.0", b"libm.so.6", b"libgcc_s.so.1", b"libc.so.6")
MASK = (1 << 29) | 15
VERSYM = 4096
VERSIONS = VERSYM + 424
GNU = VERSIONS + 512
HASH = GNU + 28
STRINGS = HASH + 1696
FIRST = STRINGS + 2496
RELA = FIRST + 294 + 6
TAGS = [
    (2, 24), (3, 0x920000), (4, HASH), (5, STRINGS), (6, SYMBOLS),
    (7, RELA), (8, 447696), (9, 24), (10, 2790), (11, 24),
    (12, 0x268B90), (13, 0x268BB0), (20, 7), (21, 0), (23, RELA + 447696),
    (25, 0x921000), (26, 0x922000), (27, 16), (28, 16), (30, 8),
    (0x6ffffef5, GNU), (0x6ffffff0, VERSYM), (0x6ffffff9, 11),
    (0x6ffffffb, 0x8000001), (0x6ffffffe, VERSIONS), (0x6fffffff, 5),
]
COUNTS = (1, 3, 2, 3, 18)
PATH = b"/lib64/ld-linux-x86-64.so.2\0"
ROWS = [
    (6, 4, 64, 64, 13 * 56, 13 * 56, 8),
    (3, 4, SYMBOL_FILE+5064, SYMBOLS+5064, 28, 28, 1),
    *((1, f, o, a, s, m, 4096) for a, o, s, m, f in LOADS),
    (2, 6, DYNAMIC, DYNAMIC+8192, 512, 512, 8),
    (7, 4, 0x8E21B0, 0x8E41B0, 145, 512, 8),
    (0x6474e551, 6, 0, 0, 0, 0, 0),
    (0x6474e552, 4, 0x8E21B0, 0x8E41B0, 0x51E80, 0x52E50, 1),
    (0x6474e550, 4, 0x13000, 0x13000, 24, 24, 4),
    (4, 4, 0x320, 0x320, 20, 20, 4),
]
EXPECTED = (pack("<8s4I", b"ORBRNG\x01\x01", ENTRY, len(ROWS), 5, 6)
            + b"".join(pack("<5I", *row) for row in LOADS) + pack("<Q", MASK))


def inert(path, *, tags=None, names=NAMES, changes=()):
    """Reproduce the inspected distances with no code, symbols or relocations."""
    head = bytearray(0x2800)
    pack_into("<16sHHIQQQIHHH", head, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1,
              ENTRY, 64, 0, 0, 64, 56, len(ROWS))
    for i, (tag, flags, off, addr, size, mem, align) in enumerate(ROWS):
        pack_into("<II6Q", head, 64 + 56*i, tag, flags, off, addr, addr, size, mem, align)
    pack_into("<II", head, HASH, 211, 211)
    entries = []
    offset = VERSIONS + 16 * len(names)
    head[FIRST+200:FIRST+204] = b"V1x\0"
    for i, (name, count, delta) in enumerate(zip(names, COUNTS, (0, 27, 52, 84, 122), strict=True)):
        start = FIRST + delta
        head[start:start+len(name)+1] = name + b"\0"
        entries.append((1, start - STRINGS))
        row = VERSIONS + 16*i
        pack_into("<HHIII", head, row, 1, count, start-STRINGS, offset-row, 16 if i < 4 else 0)
        for j in range(count):
            pack_into("<IHHII", head, offset, 0, 0, 2+i, 2696, 16 if j+1 < count else 0)
            offset += 16
    assert offset == GNU
    entries.extend((tag, (tags or {}).get(tag, value)) for tag, value in TAGS)
    with path.open("wb") as f:
        f.write(head)
        f.seek(DYNAMIC)
        for pair in entries:
            f.write(pack("<QQ", *pair))
        f.seek(SYMBOL_FILE+5064)
        f.write(PATH)
        f.truncate(FILE)
        for offset, data in changes:
            f.seek(offset)
            f.write(data)


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld", "readelf")),
                     "requires Linux x64 GNU binutils")
class DesktopTool(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.source = cls.root / "inert"
        image = TOOLS["reader"](cls.root, desktop=True)
        cls.executables = []
        for base in (0x400000, 80 << 39):
            command = cls.root / f"reader-{base}"
            subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                            "-Ttext", hex(base), "-o", command, cls.root / "reader.o"], check=True)
            if command.read_bytes()[4096:4096 + len(image)-48] != image[48:]:
                raise AssertionError("unreviewed reader text")
            cls.executables.append(command)

    def check(self, expected=b"", **kwargs):
        inert(self.source, **kwargs)
        for command in self.executables:
            with self.source.open("rb") as f:
                result = subprocess.run([command], stdin=f, capture_output=True, timeout=5, env={})
                self.assertEqual(result.stderr, b"")
                self.assertEqual(result.returncode, 0 if expected else 126)
                self.assertEqual(result.stdout, expected)
                self.assertEqual(f.tell(), 792)

    def test_five_ranges_exact_pinned_mask_both_positions_and_qa(self):
        self.check(EXPECTED)
        layout = summarize(self.source)
        self.assertEqual(layout["dynamic"]["version_groups"]["counts"], list(COUNTS))
        self.assertEqual(layout["dynamic"]["placement"]["tables"]["0"]["gaps"],
                         [424, 512, 28, 1696, 2496, 294, 6, 447696])
        result = probe(self.source, layout)
        self.assertEqual((result["result"], result["records"], result["direct_imports"]),
                         ("ranges", 5, 5))
        for bad in (EXPECTED[:-8], EXPECTED+b"!", EXPECTED[:-8]+pack("<Q", MASK | 16),
                    EXPECTED[:20]+pack("<I", 5)+EXPECTED[24:]):
            with self.assertRaises(ValueError):
                _reply(0, 792, bad, 13, layout["spans"])

    def test_interpreter_symbols_and_hash_must_agree(self):
        for index, field, value in [
            (1, 8, SYMBOL_FILE+5063), (1, 16, SYMBOLS+5063), (1, 16, SYMBOLS+5064+(1 << 32)),
            (1, 32, 27), (1, 40, 29), (1, 48, 2), (6, 8, SYMBOL_FILE-4096),
            (6, 16, SYMBOLS+4096), (6, 32, 5127), (6, 40, 5129),
            (8, 8, SYMBOL_FILE), (8, 16, SYMBOLS), (7, 16, SYMBOLS),
        ]:
            with self.subTest(index=index, field=field, value=value):
                self.check(changes=[(64+index*56+field, pack("<Q", value))])
        for n in (0, 210, 212, 1 << 30, 0xffffffff):
            self.check(changes=[(HASH+4, pack("<I", n))])
        for n in (0, 212, 0xffffffff):
            self.check(changes=[(HASH, pack("<I", n))])
        for off in (0, 27):
            self.check(changes=[(SYMBOL_FILE+5064+off, b"!")])

    def test_dedicated_data_never_supplies_other_pointers_or_licenses_an_import(self):
        for tag, value in [
            (3, SYMBOLS), (25, SYMBOLS+64), (26, SYMBOLS), (6, 0x1000),
            (6, SYMBOLS+8), (4, HASH-4), (4, GNU+8), (4, STRINGS),
            (0x6ffffff0, VERSYM+2), (0x6ffffffe, VERSIONS+4), (0x6ffffef5, VERSIONS),
            (7, FIRST+293), (11, 16), (0x6fffffff, 6), (0x6ffffffb, 0),
        ]:
            with self.subTest(tag=tag, value=value):
                self.check(tags={tag:value})
        for i in range(2, 10):
            self.check(changes=[(64+i*56+4, pack("<I", 7))])
        for name in (b"libX11.so.6", b"../libgcc_s.so.1", b"libm.so.6", b"libmadeup.so.0"):
            self.check(names=(*NAMES[:3], name, NAMES[4]))


if __name__ == "__main__":
    unittest.main()
