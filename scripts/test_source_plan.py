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


class Embedded(unittest.TestCase):
    def test_checked_in_image_and_source_pins_without_gnu_tools(self):
        # This check also runs on Windows. The native Linux test additionally
        # reassembles the image and compares every byte against the hex.
        normalize = lambda data: data.replace(b"\r\n", b"\n")
        source = TOOLS["SOURCE"]
        raw = normalize(source.with_name("reader.orbimg.hex").read_bytes())
        image = bytes.fromhex(raw.decode("ascii"))
        self.assertEqual(len(image), 563)
        self.assertEqual(image[:8], b"ORBIMG\x02\x01")
        self.assertEqual(TOOLS["encode_hex"](image), raw)
        self.assertEqual(sha256(image).hexdigest(), TOOLS["READER_SHA256"])
        stage = HERE.parent / "crates/orbita-kernel/build/source_reader.rs"
        expected = re.search(r'const SOURCE_SHA256: &str = "([a-f0-9]{64})";', stage.read_text()).group(1)
        self.assertEqual(sha256(normalize(source.read_bytes())).hexdigest(), expected)
        code = HERE.parent / "crates/orbita-compat/src/native/image/source/pin.rs"
        table = code.read_text().split("const READER_DIGEST:", 1)[1].split("];", 1)[0]
        pinned = bytes(int(word, 16) for word in re.findall(r"0x([a-f0-9]{2})", table))
        self.assertEqual(sha256(image).digest(), pinned)


class Counters(unittest.TestCase):
    def test_embedded_reader_needs_a_compact_stack_one_exact_result_and_the_correct_pid(self):
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        marker = "source-reader: pid=2 embedded_bytes=563\n"
        log = TRACE + stack + marker
        result = CAPTURE(log, source=True, embedded=True)
        self.assertEqual(result["embedded_reader_bytes"], 563)
        with self.assertRaises(ValueError):
            CAPTURE(log, source=True)
        for text in (TRACE, TRACE + marker, TRACE + stack, log + marker,
                     log.replace("pid=2 embedded", "pid=3 embedded"), log.replace("563", "562")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                CAPTURE(text, source=True, embedded=True)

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

    def test_compact_stack_and_copy_proof(self):
        stack = "source-stack: pid=2 committed_bytes=8192 initial_bytes=192 free_bytes=8000\n"
        result = CAPTURE(TRACE + stack, source=True, require_compact_stack=True)
        self.assertEqual(result["reader_stack_bytes"], 8192)
        self.assertEqual(result["reader_free_bytes"], 8000)
        for marker in ("", stack + stack, stack.replace("pid=2", "pid=3"),
                       stack.replace("8192", "2097152"), stack.replace("192 free", "208 free"),
                       stack.replace("192 free_bytes=8000", "193 free_bytes=7999"),
                       stack.replace("192 free_bytes=8000", "3088 free_bytes=5104")):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                CAPTURE(TRACE + marker, source=True, require_compact_stack=True)
        copy = (TRACE.replace("9040", "8664").replace("calls=4 exit=23", "calls=11 exit=0")
                .replace("stdout=23", "stdout=7")) + stack
        refused = copy.replace("calls=11 exit=0", "calls=4 exit=4").replace("stdout=7", "stdout=0")
        self.assertEqual(CAPTURE(copy, source=True, copy_bytes=8664)["exit_code"], 0)
        self.assertEqual(CAPTURE(refused, source=True, copy_bytes=8664, collision=True)["exit_code"], 4)
        for log in (refused, copy.replace("calls=11", "calls=9"), copy.replace("8664", "9040")):
            with self.assertRaises(ValueError):
                CAPTURE(log, source=True, copy_bytes=8664)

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
        raw = TOOLS["SOURCE"].with_name("reader.orbimg.hex").read_bytes().replace(b"\r\n", b"\n")
        self.assertEqual(TOOLS["encode_hex"](self.image), raw)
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

    def test_private_copy_has_shifted_code_and_data_and_runs_on_linux(self):
        with tempfile.TemporaryDirectory() as root:
            program, data = TOOLS["copy_fixture"](root)
            used, reply = self.consume(program, 0)
            self.assertEqual(used, 288)
            self.assertEqual(len(reply), 84)
            self.assertEqual(struct.unpack_from("<8s4I", reply), (b"ORBRNG\x01\x01", 0x401025, 4, 3, 0))
            code, rw = struct.unpack_from("<5I", reply, 44), struct.unpack_from("<5I", reply, 64)
            self.assertEqual(code[:2], (0x401025, 0x1025))
            self.assertTrue(0 < code[2] == code[3] < 4096)
            self.assertEqual(code[4], 5)
            self.assertEqual(rw, (0x40302b, 0x202b, 4, 4100, 6))

            # Only execute the locally assembled fixed fixture in this private directory.
            def run(status, *args):
                proc = subprocess.run(["./old", *args], cwd=root, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (status, b"Copied\n" if status == 0 else b"", b""))

            run(2)
            run(3, "missing", "clone")
            run(0, "sample", "clone")
            clone = Path(root, "clone")
            self.assertEqual(clone.read_bytes(), data)
            self.assertEqual(clone.stat().st_mode & 0o077, 0)
            run(4, "old", "clone")
            run(4, "sample", "sample")
            self.assertEqual(clone.read_bytes(), data)
            self.assertEqual(Path(root, "sample").read_bytes(), data)
            self.assertEqual(Path(root, "old").read_bytes(), program)
            Path(root, "empty").touch()
            run(0, "empty", "blank")
            self.assertEqual(Path(root, "blank").read_bytes(), b"")
            Path(root, "alias").symlink_to("sample")
            run(3, "alias", "aliascopy")
            run(4, "sample", "alias")
            self.assertEqual(Path(root, "sample").read_bytes(), data)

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
