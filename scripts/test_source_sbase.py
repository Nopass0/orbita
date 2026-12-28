"""Verify the static C command fixtures without booting a VM.

Optionally provide --archives with the local pinned sbase tarball and
Debian klibc package to reproduce and execute the Linux observations.
"""
import argparse
from pathlib import Path
import platform
import runpy
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
TOOLS = runpy.run_path(str(HERE / "qemu-source-sbase.py"))
DRIVER = TOOLS["DRIVER"]
TRACE = """native: Linux ring3 pid=2 calls=4 exit=0 load_ms=8 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=2 reader=true prepare_us=8000 entering_us=10100
native: source console bytes=23176 regions=4
native: Linux ring3 pid=3 calls=11 exit=0 load_ms=5 run_ms=1 peak_threads=1 unknown=0
native: console entry pid=3 reader=false prepare_us=5000 entering_us=18000
native: source streams stdout=23 stderr=0
native: source reader_pid=2 bytes=23176 header_bytes=344 regions=4 begin_us=1000 access_us=200 reader_open_us=700 reader_run_us=10000 check_us=300 ready_us=12200
source-stack: pid=2 committed_bytes=8192 initial_bytes=240 free_bytes=7952
"""
ARCHIVES = None


class Sbase(unittest.TestCase):
    def test_exact_header_geometry_and_syscall_counts(self):
        output, calls = TOOLS["EXPECTED"]["cksum"]
        case = DRIVER["FileCommand"]("sbase-cksum", bytes(23176), TOOLS["DATA"], output, calls, 5, 4)

        def parse(log):
            return DRIVER["metrics"](log, source=True, file_command=case, require_compact_stack=True)

        self.assertEqual(parse(TRACE)["input_bytes"], 5132)
        self.assertEqual(parse(TRACE)["command_calls"], 11)
        for old, new in (("calls=11", "calls=10"), ("stdout=23", "stdout=24"),
                         ("bytes=23176", "bytes=9000"), ("regions=4", "regions=3"),
                         ("header_bytes=344", "header_bytes=288"), ("unknown=0", "unknown=1")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                parse(TRACE.replace(old, new))

    def test_wrong_input_digest_stops_before_extraction(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive = root / ("sbase-" + TOOLS["TOOLS"]["REV"] + ".tar.gz")
            archive.write_bytes(b"not upstream")
            with patch("subprocess.run") as run, self.assertRaises(ValueError):
                TOOLS["fixture"](root, "cksum", root)
            run.assert_not_called()
            self.assertFalse((root / "old").exists())

    def test_reject_interpreters_unexpected_arch_and_executable_stack(self):
        program = bytearray(344)
        program[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<HH", program, 16, 2, 62)
        struct.pack_into("<Q", program, 32, 64)
        struct.pack_into("<HHH", program, 52, 64, 56, 5)
        for i, row in enumerate(((1, 4), (1, 5), (1, 4), (1, 6), (0x6474e551, 6))):
            struct.pack_into("<II", program, 64 + 56 * i, *row)
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            path = root / "source"
            for offset, bad in ((16, 3), (18, 3), (56, 6), (64, 3), (292, 7)):
                corrupted = program.copy()
                corrupted[offset] = bad
                path.write_bytes(corrupted)
                with self.subTest(offset=offset), \
                        patch.dict(TOOLS["TOOLS"], build_linux=lambda *args: path), \
                        self.assertRaises(ValueError):
                    TOOLS["fixture"](root, "cat", root)
                self.assertFalse((root / "old").exists())

    def test_native_programs_and_pinned_reader(self):
        if ARCHIVES is None or platform.system() != "Linux" or platform.machine() != "x86_64":
            self.skipTest("provide --archives on Linux x86-64")
        tools = runpy.run_path(str(HERE / "build-source-plan.py"))
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            tools["reader"](work)
            reader = work / "reader"
            subprocess.run(["ld", "-m", "elf_x86_64", "-static", "-nostdlib", "-z", "noexecstack",
                            "-Ttext", "0x400000", "-o", reader, work / "reader.o"], check=True)
            for tool in TOOLS["EXPECTED"]:
                with self.subTest(tool=tool), tempfile.TemporaryDirectory() as case_dir:
                    root = Path(case_dir)
                    spec = TOOLS["fixture"](ARCHIVES, tool, root)
                    program = root / "old"
                    with program.open("rb") as input_file:
                        reply = subprocess.run([reader], stdin=input_file, check=True,
                                               capture_output=True, timeout=5)
                        self.assertEqual(input_file.tell(), 344)
                        self.assertEqual(len(reply.stdout), 104)
                        self.assertEqual(struct.unpack_from("<II", reply.stdout, 12), (5, 4))
                    program.chmod(0o700)
                    run = subprocess.run(["./old", "sample"], cwd=root, capture_output=True, timeout=5)
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0, spec.output, b""))
                    self.assertEqual((root / "sample").read_bytes(), spec.data)
                    self.assertEqual(program.read_bytes(), spec.program)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--archives", type=Path)
    args, rest = parser.parse_known_args()
    ARCHIVES = args.archives
    unittest.main(argv=[__file__, *rest])
