"""Verify the real GNU linker used by the C and C++ SDK drivers."""
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "sdk/c/app.ld"
SUPPORTED = sys.platform == "linux" and platform.machine() == "x86_64"


@unittest.skipUnless(SUPPORTED and shutil.which("cc") and shutil.which("ld"), "needs x86_64 cc and ld")
class ClassicImageTests(unittest.TestCase):
    def link(self, program, *, ok=True):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            obj, out = root / "app.o", root / "app.orbimg"
            subprocess.run(["cc", "-O2", "-ffreestanding", "-fno-stack-protector",
                            "-fno-asynchronous-unwind-tables", "-fno-pie", "-ffunction-sections",
                            "-fdata-sections", "-c", "-x", "c", "-", "-o", obj],
                           input=program, text=True, check=True)
            run = subprocess.run(["ld", "-static", "-s", "--gc-sections", "--build-id=none",
                                  "--oformat=binary", "-T", SCRIPT, "-o", out, obj],
                                 capture_output=True, text=True)
            if not ok:
                self.assertNotEqual(run.returncode, 0)
                return run.stderr
            self.assertEqual(run.returncode, 0, run.stderr)
            return out.read_bytes()

    def regions(self, program):
        data = self.link(program)
        magic, entry, count, base, rx, mem, first, offset, size, rw, second = struct.unpack_from(
            "<8s10I", data)
        self.assertEqual((magic, count, base, first, second), (b"ORBIMG\x01\x01", 2, 0, 5, 6))
        self.assertLess(entry, rx)
        self.assertEqual((mem, offset, rx % 4096), (rx, rx, 0))
        self.assertEqual(len(data), 48 + rx + size)
        self.assertLessEqual(size, rw)
        self.assertLessEqual(rx + rw, 0x80000)
        return data[48 + rx:], rw, rx

    def test_code_only_still_has_a_fully_initialized_data_descriptor(self):
        tail, size, _ = self.regions("int orb_main(void) { return 23; }")
        self.assertEqual((tail, size), (b"\0", 1))

    def test_constructor_pointer_and_bss_survive_section_gc(self):
        tail, size, rx = self.regions("""
            volatile long counter;
            __attribute__((constructor)) static void start(void) { counter++; }
            __attribute__((destructor)) static void stop(void) { counter--; }
            int orb_main(void) { return counter; }
        """)
        start, end = struct.unpack_from("<QQ", tail)
        self.assertNotEqual(start, end)
        for address in (start, end):
            self.assertTrue(0x10000000 <= address < 0x10000000 + rx)
        self.assertEqual(len(tail), 17)
        self.assertGreaterEqual(size, len(tail) + 8)

    def test_data_entry_and_oversized_bss_fail_at_link_time(self):
        for source, error in [
            ("int orb_main = 13;", "orb_main must point into initialized instructions"),
            ("volatile char tail[524288]; int orb_main(void) { return tail[8]; }",
             "classic image overlaps the heap"),
        ]:
            with self.subTest(error=error):
                self.assertIn(error, self.link(source, ok=False))


if __name__ == "__main__":
    unittest.main()
