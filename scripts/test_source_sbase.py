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


class SbaseFirst(unittest.TestCase):
    @staticmethod
    def case():
        data = bytearray(23176)
        for i, rights in enumerate((4, 5, 4, 6)):
            struct.pack_into("<II6Q", data, 64 + 56 * i, 1, rights, 0, 0x400000 + i * 4096,
                             0, 1, 4096 if i != 3 else 8193, 4096)
        return DRIVER["FileCommand"]("sbase-cksum", bytes(data), TOOLS["FIRST_DATA"],
                                     TOOLS["FIRST_OUTPUT"]["cksum"][0], 11, 5, 4)

    @staticmethod
    def log(image=False):
        start = ("UEFI entry reached\n"
                 "v2-stack: pid=2 initial_bytes=32768 committed_bytes=65536 faults=1 install_us=4900 setup_us=5000\n"
                 "v2-root: pid=2 tables=3 supervisor_2m=8 fixed=1\n"
                 "v2-fixed: pid=2 tables=1 shadows=3\n")
        if image:
            start += "v2-image: pid=2 regions=4 pages=6 image_flushes=1\n"
        run = TRACE.replace("pid=2", "pid=1").replace("pid=3", "pid=2").replace("stdout=23", "stdout=21")
        return start + run + (
            "source-reader: pid=1 embedded_bytes=4133\n"
            "source-root: pid=1 tables=3 supervisor_2m=8\n"
            "source-code: pid=1 sparse_rx_bytes=4096\n"
            "shell-clock: direct begin_us=800 returned_us=18200\n"
            "terminal-result: begin_us=800 ready_us=18400 status=0 commands=1 returned_us=18200\n"
            "terminal-input: poll_us=300 enter_us=500 frame_us=600 begin_us=800 ready_us=18400 submitted_us=18500 sample=2\n")

    def test_first_sbase_counts_buffers_before_user_stack_growth(self):
        baseline = TOOLS["first_metrics"](self.log(True), self.case(), True)
        for profile in ("heap", "inline"):
            inline = int(profile == "inline")
            reader = f"v2-buffers: pid=1 frames=7 tables=4 spans=0 inline={2*inline} heap={2-2*inline}\n"
            command = f"v2-buffers: pid=2 frames=15 tables=4 spans=4 inline={3*inline} heap={3-3*inline}\n"
            log = self.log(True).replace("native: source console", reader + "native: source console")
            log = log.replace("native: source streams", command + "native: source streams")
            got = TOOLS["first_metrics"](log, self.case(), True, command_buffers=profile)
            self.assertEqual(got["install_buffers"]["command"]["frames"], 15)
            for key, value in baseline.items():
                self.assertEqual(got[key], value)
            for bad in (log.replace("frames=15", "frames=23"), log.replace("frames=7", "frames=6"),
                        log.replace("tables=4", "tables=7"), log.replace("spans=4", "spans=3"),
                        log.replace(reader, ""), log.replace(command, command * 2)):
                with self.assertRaises(ValueError):
                    TOOLS["first_metrics"](bad, self.case(), True, command_buffers=profile)

    def test_home_read_keeps_the_selected_private_mount_profile(self):
        for image in (True, False):
            for profile, bit in (("eager", 0), ("demand", 1)):
                with self.subTest(image=image, profile=profile):
                    marker = (f"v2-files: pid=2 leader_us=11 mount_us=4 "
                              f"deferred={bit} pending={bit}\n")
                    begin = f"v2-brk: pid=2 pages=0 bytes=16 capacity=16 split={bit}\n"
                    end = f"v2-commit: pid=2 batches=1 pages=16 combined={bit}\n"
                    log = self.log(image).replace("v2-stack:", begin + "v2-stack:")
                    log = log.replace("native: Linux ring3 pid=1", marker + end + "native: Linux ring3 pid=1")
                    result = TOOLS["first_metrics"](log, self.case(), image, profile)
                    self.assertEqual(result["private_mount_us"], 4)
                    self.assertEqual(result["combined_commits"], bit)
                    self.assertEqual(result["ledger_bytes"], 16)
                    self.assertEqual(result["split_brk"], bool(bit))
                    self.assertEqual(result["private_pending"], bool(bit))
                    with self.assertRaises(ValueError):
                        TOOLS["first_metrics"](log, self.case(), image)
                    for wrong in (log.replace(marker, ""), log.replace(marker, marker * 2),
                                  log.replace(begin, ""), log.replace(end, ""), log.replace(end, end * 2),
                                  log.replace("capacity=16", "capacity=8"), log.replace(begin, begin * 2),
                                  log.replace("batches=1", "batches=2"), log.replace("pages=16", "pages=1"),
                                  log.replace(f"split={bit}", f"split={1 - bit}"),
                                  log.replace(f"combined={bit}", f"combined={1 - bit}"),
                                  log.replace(f"pending={bit}", f"pending={1 - bit}"),
                                  log.replace("mount_us=4", "mount_us=200")):
                        with self.assertRaises(ValueError):
                            TOOLS["first_metrics"](wrong, self.case(), image, profile)

    def test_verified_frame_belongs_to_first_dispatch(self):
        for image in (False, True):
            got = TOOLS["first_metrics"](self.log(image), self.case(), image)
            self.assertEqual(got["enter_to_entry_us"], 17500)
            self.assertEqual(got["dispatch_to_entry_us"], 17200)
            self.assertEqual(got["dispatch_to_terminal_us"], 17600)
            self.assertEqual(got["enter_to_terminal_us"], 17900)
            self.assertEqual(got["enter_to_present_us"], 18000)
            self.assertEqual(got["poll_to_present_us"], 18200)
            self.assertTrue(got["verified_stdout"])
            self.assertEqual("image_pages" in got, image)
            with self.assertRaises(ValueError):
                TOOLS["first_metrics"](self.log(image), self.case(), not image)

    def test_reject_other_processes_invented_sample_and_misordered_stamps(self):
        for before, after in [
            ("UEFI entry reached", "UEFI entry reached\nUEFI entry reached"),
            ("pid=1", "pid=3"), ("pid=2", "pid=3"), ("reader=true", "reader=false"),
            ("sample=2", "sample=1"), ("calls=11", "calls=10"), ("status=0", "status=1"),
            ("faults=1", "faults=2"), ("faults=1", "faults=0"),
            ("committed_bytes=65536", "committed_bytes=32768"),
            ("commands=1", "commands=2"), ("shadows=3", "shadows=513"),
            ("poll_us=300", "poll_us=501"), ("frame_us=600", "frame_us=801"),
            ("submitted_us=18500", "submitted_us=18399"), ("returned_us=18200", "returned_us=17700"),
            ("frame_us=600 begin_us=800", "frame_us=600 begin_us=900"),
            ("ready_us=18400 status=0", "ready_us=18401 status=0"),
            ("source-code:", "wrong:"), ("terminal-input:", "missing:"),
            ("v2-image: pid=2", "v2-image: pid=1"), ("pages=6", "pages=7"),
            ("image_flushes=1", "image_flushes=2"), ("stderr=0", "stderr=1"),
        ]:
            log = self.log(True)
            self.assertIn(before, log)
            with self.subTest(before=before), self.assertRaises(ValueError):
                TOOLS["first_metrics"](log.replace(before, after), self.case(), True)
        for line in self.log(True).splitlines():
            with self.subTest(marker=line.split()[0]), self.assertRaises(ValueError):
                TOOLS["first_metrics"](self.log(True) + line + "\n", self.case(), True)

    def test_non_fixture_stdout_and_geometry_rejected(self):
        case = self.case()
        for bad in [case._replace(output=b"not from the utility\n"), case._replace(data=TOOLS["DATA"]),
                    case._replace(program=bytes(len(case.program)))]:
            with self.assertRaises(ValueError):
                TOOLS["first_metrics"](self.log(), bad, False)

    def test_first_utility_output_against_upstream_klibc_programs(self):
        if ARCHIVES is None or platform.system() != "Linux" or platform.machine() != "x86_64":
            self.skipTest("provide --archives on Linux x86-64")
        for tool in TOOLS["FIRST_OUTPUT"]:
            with self.subTest(tool=tool), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                spec = TOOLS["fixture"](ARCHIVES, tool, root, first_command=True)
                self.assertGreaterEqual(TOOLS["image_pages"](spec.program), 4)
                (root / "old").chmod(0o700)
                run = subprocess.run(["./old", "sample"], cwd=root, capture_output=True, timeout=5)
                self.assertEqual((run.returncode, run.stdout, run.stderr), (0, spec.output, b""))
                self.assertEqual((root / "sample").read_bytes(), TOOLS["FIRST_DATA"])
                self.assertEqual((root / "old").read_bytes(), spec.program)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--archives", type=Path)
    args, rest = parser.parse_known_args()
    ARCHIVES = args.archives
    unittest.main(argv=[__file__, *rest])
