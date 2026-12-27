"""Cross-check the application linker's module reader without executing an image."""
from hashlib import sha256
import io
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
builder = runpy.run_path(str(HERE / "build-orbita-rtld.py"))
port = runpy.run_path(str(HERE / "orbita_rtld.py"))


def example():
    body = bytearray(12288)
    rows = (
        (1, 1, 0, 0, 1024, 1024, 4096),
        (1, 5, 4096, 4096, 8, 8, 4096),
        (1, 3, 8192, 8192, 80, 128, 4096),
        (2, 3, 8192, 8192, 64, 64, 8),
        (6, 3, 0, 0, 0, 0, 16),
    )
    struct.pack_into("<8s4I", body, 0, b"ORBIMG\x04\x01", 0, len(body),
                     len(rows), 64 + 28 * len(rows))
    for i, row in enumerate(rows):
        struct.pack_into("<7I", body, 64 + 28 * i, *row)
    return body


class LinkEditor(unittest.TestCase):
    def test_strict_length_and_hash_for_cached_inputs(self):
        verify = builder["verify"]
        pin = sha256(b"abcdef").hexdigest()
        self.assertEqual(verify(io.BytesIO(b"abcdef"), 6, pin), b"abcdef")
        for raw in (b"abc", b"abcdeg", b"abcdefg"):
            with self.assertRaises(ValueError):
                verify(io.BytesIO(raw), 6, pin)

    def test_unknown_revision_is_rejected_without_edits(self):
        with tempfile.TemporaryDirectory() as folder:
            tree = Path(folder) / "elf"
            tree.mkdir()
            for filename in port["DIGESTS"]:
                (tree / filename).write_bytes(b"other")
            with self.assertRaises(ValueError):
                port["adapt"](folder)
            self.assertEqual(len(list(tree.iterdir())), 3)
            self.assertTrue(all(f.read_bytes() == b"other" for f in tree.iterdir()))

    def test_offline_build_does_not_fetch_missing_files(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(FileNotFoundError):
                builder["sources"](Path(folder), Path(folder), True)

    @unittest.skipUnless(shutil.which("cc"), "C compiler required to exercise the linker")
    def test_native_descriptor_reader_checks_the_exact_storage_contract(self):
        source = r"""
#include <stdio.h>
#include "orbita-module.h"
int main(void) {
    unsigned char input[16384];
    struct orbita_module m;
    size_t n = fread(input, 1, sizeof input, stdin);
    if (!orbita_decode(input, n, n, &m))
        return 2;
    if (m.entry || m.count != 5 || m.records[0].p_flags != PF_R ||
        m.records[1].p_flags != (PF_R | PF_X) ||
        m.records[2].p_flags != (PF_R | PF_W) ||
        m.records[3].p_type != PT_DYNAMIC || m.records[3].p_offset != 8192 ||
        m.records[4].p_type != PT_GNU_STACK)
        return 3;
    return 0;
}
"""
        with tempfile.TemporaryDirectory() as folder:
            exe = Path(folder) / "read"
            subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2",
                            "-I", str(HERE / "fixtures/rtld"), "-x", "c", "-", "-o", str(exe)],
                           input=source.encode(), check=True)

            def read(data):
                return subprocess.run([exe], input=data, check=False).returncode

            valid = example()
            self.assertEqual(read(valid), 0)
            for cut in (0, 8, 63, 64, 200, 203, len(valid) - 1):
                self.assertEqual(read(valid[:cut]), 2)
            for off, value in ((0, 0x464c457f), (8, 8192), (12, 100000), (16, 25), (20, 200),
                               (32, 1), (64, 0), (68, 3), (96, 7), (100, 4097), (104, 0),
                               (108, 0xffffffff), (116, 100), (148, 1), (156, 0),
                               (164, 17), (180, 5)):
                mutated = valid.copy()
                struct.pack_into("<I", mutated, off, value)
                with self.subTest(offset=off, value=value):
                    self.assertEqual(read(mutated), 2)
