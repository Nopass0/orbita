"""Exercise the pinned user reader and source-plan evidence without a VM."""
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
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
SOURCE = DRIVER["FIXTURE"]
CAPTURE = DRIVER["metrics"]
TRACE = """native: Linux ring3 pid=2 calls=4 exit=0 load_ms=8 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=2 reader=true prepare_us=8000 entering_us=10100
native: source console bytes=9040 regions=3
native: Linux ring3 pid=3 calls=4 exit=23 load_ms=5 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=3 reader=false prepare_us=5000 entering_us=18000
native: source streams stdout=23 stderr=0
native: source reader_pid=2 bytes=9040 header_bytes=288 regions=3 begin_us=1000 access_us=200 reader_open_us=700 reader_run_us=10000 check_us=300 ready_us=12200
"""


class Counters(unittest.TestCase):
    def test_disjoint_launch_timings_and_native_control(self):
        result = CAPTURE(TRACE, source=True)
        self.assertEqual(result["source_to_enter_us"], 17000)
        self.assertEqual(result["command_prepare_us"], 5000)
        control = "\n".join(TRACE.splitlines()[2:6]).replace("source", "ORBIMG").replace("9040", "473")
        self.assertEqual(CAPTURE(control, source=False)["command_prepare_us"], 5000)
        with self.assertRaises(ValueError):
            CAPTURE(control, source=True)
        with self.assertRaises(ValueError):
            CAPTURE(TRACE, source=False)

    def test_bad_identity_geometry_timings_and_exit_never_count_as_success(self):
        for a, b in (("reader=true", "reader=false"), ("reader_pid=2", "reader_pid=3"),
                     ("calls=4", "calls=5"), ("header_bytes=288", "header_bytes=9040"),
                     ("exit=23", "exit=0"), ("unknown=0", "unknown=1"), ("stdout=23", "stdout=22"),
                     ("ready_us=12200", "ready_us=12201"), ("prepare_us=8000", "prepare_us=10100"),
                     ("entering_us=18000", "entering_us=12000"), ("bytes=9040", "bytes=473")):
            with self.subTest(a=a), self.assertRaises(ValueError):
                CAPTURE(TRACE.replace(a, b), source=True)
        for log in (TRACE + TRACE, TRACE + "PANIC:", TRACE.split("\n", 1)[-1]):
            with self.assertRaises(ValueError):
                CAPTURE(log, source=True)


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and shutil.which("as") and shutil.which("ld"), "requires Linux x64 GNU binutils")
class Reader(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.image = TOOLS["reader"](cls.root)
        # Link the same freestanding .text for the host kernel. The only
        # program run here is the reader, never a supplied executable.
        cls.helper = cls.root / "reader"
        subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "-static", "-z", "noexecstack",
                        "-Ttext", "0x400000", "-o", cls.helper, cls.root / "reader.o"], check=True)

    def consume(self, data, expected_status):
        with tempfile.TemporaryFile() as f:
            f.write(data)
            f.seek(0)
            run = subprocess.run([self.helper], stdin=f, capture_output=True, timeout=5)
            self.assertEqual(run.returncode, expected_status)
            self.assertEqual(run.stderr, b"")
            if expected_status:
                self.assertEqual(run.stdout, b"")
            return f.tell(), run.stdout

    def test_pin_and_private_abi(self):
        code = HERE.parent / "crates/orbita-compat/src/native/image/source.rs"
        table = code.read_text().split("const READER_DIGEST:", 1)[1].split("];", 1)[0]
        pinned = bytes(int(word, 16) for word in re.findall(r"0x([a-f0-9]{2})", table))
        self.assertEqual(sha256(self.image).digest(), pinned)
        self.assertEqual(self.image[:8], b"ORBIMG\x02\x01")
        self.assertEqual(self.image[48:], self.helper.read_bytes()[4096:4096 + len(self.image) - 48])

    def test_static_header_only_exact_reply_used_by_the_native_tests(self):
        sample = SOURCE.read_bytes()
        expected = struct.pack("<8s4I", b"ORBRNG\x01\x01", 0x401000, 4, 3, 0)
        expected += b"".join(struct.pack("<5I", *row) for row in (
            (0x400000, 0, 0x120, 0x120, 4), (0x401000, 4096, 0x58, 0x58, 5),
            (0x402000, 8192, 0x11, 0x11, 4)))
        self.assertEqual(self.consume(sample, 0), (288, expected))
        # Changing byte 288 and all later bytes cannot affect header parsing.
        self.assertEqual(self.consume(sample[:288] + bytes(len(sample) - 288), 0), (288, expected))

    def test_dynamic_real_system_file_is_not_a_standalone_program(self):
        path = Path("/usr/bin/env")
        if not path.is_file():
            self.skipTest("no system env")
        header = path.read_bytes()[:4096]
        if not header.startswith(b"\x7fELF\x02\x01\x01") or header[16:18] != b"\x03\x00":
            self.skipTest("system env is not a PIE")
        self.assertEqual(self.consume(header, 126), (64, b""))

    def test_short_inputs_untrusted_tags_and_wide_addresses_are_rejected(self):
        sample = SOURCE.read_bytes()
        for length in (0, 1, 63, 64, 65, 287):
            self.assertEqual(self.consume(sample[:length], 126)[0], length)
        for at, byte in ((0, 0), (4, 1), (5, 2), (6, 2), (7, 1), (8, 1), (16, 3),
                         (18, 3), (20, 0), (28, 1), (32, 65), (48, 1), (52, 63), (54, 48),
                         (56, 0), (56, 65), (64, 2), (64, 3), (64, 7), (64, 255),
                         (64 + 12, 1), (64 + 20, 1), (64 + 36, 1), (64 + 44, 1),
                         (64 + 48, 3), (64 + 56 + 9, 17), (64 + 56 + 50, 64), (64 + 3 * 56 + 4, 7)):
            data = bytearray(sample)
            data[at] = byte
            with self.subTest(at=at, byte=byte):
                self.assertLessEqual(self.consume(data, 126)[0], 288)


if __name__ == "__main__":
    unittest.main()
