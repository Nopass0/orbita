"""Offline tests. Only the pinned reader runs, never the sampled desktop input."""
from hashlib import sha256
from pathlib import Path
import platform
import re
import runpy
import shutil
import struct
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
TOOLS = runpy.run_path(str(HERE / "build-source-plan.py"))
NAMES = ("libc.so.6", "libdl.so.2", "libm.so.6", "libpthread.so.0", "libpangocairo-1.0.so.0",
         "libcairo.so.2", "libgio-2.0.so.0", "libpangoft2-1.0.so.0", "libpango-1.0.so.0",
         "libgobject-2.0.so.0", "libglib-2.0.so.0", "libfreetype.so.6", "libfontconfig.so.1",
         "librt.so.1", "ld-linux-x86-64.so.2")
TABLE = 0x4300


def metadata(names=NAMES, extra=()):
    """Produce only inert test data, with generated offsets and version chains."""
    data = bytearray(0x6000)
    phdrs = [
        (6, 4, 64, 64, 8 * 56, 8 * 56, 8),
        (3, 4, 0x1000, 0x1000, 28, 28, 1),
        (1, 5, 0, 0, 0x1000, 0x1000, 4096),
        (1, 4, 0x1000, 0x1000, 0x3000, 0x3000, 4096),
        (1, 6, 0x4100, 0x5100, 0x1f00, 0x8000, 4096),
        (2, 6, TABLE, TABLE + 4096, 720, 720, 8),
        (7, 4, 0x4100, 0x5100, 120, 4344, 16),
        (0x6474e551, 6, 0, 0, 0, 0, 16),
    ]
    struct.pack_into("<16sHHIQQQIHHH", data, 0, b"\x7fELF\x02\x01\x01\x03", 3, 62, 1,
                     0x304, 64, 0, 0, 64, 56, len(phdrs))
    for i, (tag, flags, off, addr, size, mem, align) in enumerate(phdrs):
        struct.pack_into("<II6Q", data, 64 + 56 * i, tag, flags, off, addr, addr, size, mem, align)
    data[0x1000:0x101c] = b"/lib64/ld-linux-x86-64.so.2\0"
    text = bytearray(b"\0")
    needed = []
    for name in names:
        needed.append((1, len(text)))
        text.extend(name.encode("ascii") + b"\0")
    version = len(text)
    text.extend(b"TEST_1.0\0")
    data[0x1400:0x1400 + len(text)] = text
    groups = min(len(names), 6)
    for i in range(groups):
        struct.pack_into("<HHIII", data, 0x1a00 + 32 * i, 1, 1, needed[i][1], 16,
                         32 if i + 1 < groups else 0)
        struct.pack_into("<IHHII", data, 0x1a10 + 32 * i, 0, 0, i + 2, version, 0)
    entries = needed + [
        (5, 0x1400), (10, len(text)), (6, 0x1100), (11, 24), (7, 0x1a00 + 32 * groups),
        (8, 24), (9, 24), (0x6ffffff0, 0x1700), (0x6ffffffe, 0x1a00),
        (0x6fffffff, groups), (0x6ffffffb, 0x08000001), (30, 8),
    ] + list(extra)
    for i, row in enumerate(entries):
        struct.pack_into("<QQ", data, TABLE + 16 * i, *row)
    return data


class DesktopPin(unittest.TestCase):
    def test_distinct_image_and_consumer_agree(self):
        raw = TOOLS["SOURCE"].with_name("desktop-reader.orbimg.hex").read_bytes().replace(b"\r\n", b"\n")
        image = bytes.fromhex(raw.decode("ascii"))
        self.assertEqual(TOOLS["encode_hex"](image), raw)
        self.assertEqual(image[:8], b"ORBIMG\x02\x01")
        self.assertEqual(sha256(image).hexdigest(), TOOLS["DESKTOP_READER_SHA256"])
        self.assertNotEqual(TOOLS["DESKTOP_READER_SHA256"], TOOLS["READER_SHA256"])
        path = HERE.parent / "crates/orbita-compat/src/native/image/source/desktop_pin.rs"
        table = path.read_text().split("const DESKTOP_READER_DIGEST:", 1)[1].split("];", 1)[0]
        self.assertEqual(sha256(image).digest(), bytes(int(x, 16) for x in re.findall(r"0x([a-f0-9]{2})", table)))


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld", "readelf")),
                     "requires Linux x64 GNU binutils")
class DesktopReader(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.image = TOOLS["reader"](cls.root, desktop=True)
        cls.executables = []
        for base in (0x400000, 80 << 39):
            command = cls.root / f"reader-{base}"
            subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                            "-Ttext", hex(base), "-o", command, cls.root / "reader.o"], check=True)
            cls.executables.append(command)

    def consume(self, data, status=126):
        results = []
        for helper in self.executables:
            with tempfile.TemporaryFile() as file:
                file.write(data)
                file.truncate(1 << 20)
                file.seek(0)
                result = subprocess.run([helper], stdin=file, capture_output=True, timeout=5)
                self.assertEqual(result.returncode, status)
                self.assertEqual(result.stderr, b"")
                if status:
                    self.assertEqual(result.stdout, b"")
                results.append((file.tell(), result.stdout))
        self.assertEqual(*results)
        return results[0]

    def test_position_independent_single_page_and_exact_plan(self):
        relocations = subprocess.check_output(["readelf", "-rW", self.root / "reader.o"])
        self.assertNotIn(b"R_X86_64_", relocations)
        for helper in self.executables:
            self.assertEqual(helper.read_bytes()[4096:4096 + len(self.image) - 48], self.image[48:])
        used, reply = self.consume(metadata(), 0)
        self.assertEqual(used, 64 + 8 * 56)
        expected = struct.pack("<8s4I", b"ORBRNG\x01\x01", 0x304, 8, 3, 0x7fff04)
        for row in ((0, 0, 0x1000, 0x1000, 5), (0x1000, 0x1000, 0x3000, 0x3000, 4),
                    (0x5100, 0x4100, 0x1f00, 0x8000, 6)):
            expected += struct.pack("<5I", *row)
        self.assertEqual(reply, expected)

    def test_individual_bits_and_order_are_stable(self):
        for i, name in enumerate(NAMES):
            requested = [NAMES[0]] if i == 0 else [name, NAMES[0]]
            _, plan = self.consume(metadata(requested), 0)
            self.assertEqual(struct.unpack_from("<I", plan, 20)[0], ((1 | (1 << i)) << 8) | 4)

    def test_interpreter_versions_tables_and_tls_without_a_valid_owner_fail(self):
        changes = [
            (16, 2), (64 + 2 * 56 + 4, 4), (64 + 3 * 56 + 4, 5), (64 + 4 * 56 + 4, 7),
            (64 + 5 * 56 + 4, 4), (64 + 5 * 56 + 8, 0x1000), (64 + 6 * 56 + 4, 6),
            (64 + 6 * 56 + 8, 0x5100), (64 + 6 * 56 + 32, 9000), (64 + 6 * 56 + 40, 0x100000),
            (64 + 6 * 56 + 48, 24), (64 + 7 * 56 + 4, 7), (0x1000, 0), (0x1a00 + 4, 0),
            (0x1a00 + 12, 16), (0x1a10 + 8, 0), (0x1a10 + 12, 16),
            (TABLE + 8, 0xffff), (TABLE + 16 * 15 + 8, 0x304),
        ]
        for at, value in changes:
            with self.subTest(at=at, value=value):
                sample = metadata()
                struct.pack_into("<I", sample, at, value)
                self.consume(sample)

    def test_unknown_duplicate_or_path_imports_and_forbidden_dynamic_tags_fail(self):
        for names in [NAMES[1:], (NAMES[0], NAMES[0]), (NAMES[0], "unknown.so.1"),
                      (NAMES[0], "/lib/libm.so.6"), NAMES + (NAMES[-1],)]:
            with self.subTest(names=names):
                self.consume(metadata(names))
        for tag in (5, 15, 22, 29, 0x6ffffefc, 0x7ffffffd, 0x7fffffff):
            with self.subTest(tag=tag):
                self.consume(metadata(extra=[(tag, 1)]))


if __name__ == "__main__":
    unittest.main()
