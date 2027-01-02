"""Host contracts for the native Windows system report in Orbita."""
from pathlib import Path
import runpy
import unittest

SYSTEM = runpy.run_path(str(Path(__file__).with_name("qemu-win-system.py")))
check_output = SYSTEM["check_output"]
check_process = SYSTEM["check_process"]

WIN64 = b"""Windows x64  arch 9  native 9
CPU 4  mask 0xF  type 8664 / 8664
Page 4096  granularity 65536
First 0x280000000000  last 0x28000BFFFFFF
VirtualAlloc 0x280004000000
CPUID 0x906EA  family 6  revision 0x9E0A"""
WIN32 = b"""Windows x86  arch 0  native 9
CPU 1  mask 0x1  type 586 / 8664
Page 4096  granularity 65536
First 0x200000  last 0x9FFFFFF
VirtualAlloc 0x4000000
CPUID 0xA60F12  family 25  revision 0x6102"""
SINGLE = """Orbita OS: orbitafs medium=0
[app] Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=1 | heap_pages=65536
"""
PARALLEL = SINGLE + """Orbita OS: smp AP bring-up started_cpus=4 firmware_aps=3
Orbita OS: smp parallel self-test workers=3 completed=2 foreign_cpus=2 checksum_ok=true
[app] Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=4 | heap_pages=65536
"""
SHORT = "native: PE32 ring3 pid=5 imports=9 calls=9\n"
EXIT = "native: Windows ring3 pid=5 calls=9 exit=0 load_ms=12 run_ms=8 peak_threads=1 unknown=0\n"


class WindowsSystemTests(unittest.TestCase):
    def test_both_abis_and_extended_signature_fields(self):
        check_output(WIN64, cpus=4, short=False)
        check_output(WIN32, cpus=1, short=True)
        check_output(WIN64.replace(b"CPU 4  mask 0xF", b"CPU 1  mask 0x1"), cpus=1, short=False)
        check_output(WIN32.replace(b"CPU 1  mask 0x1", b"CPU 4  mask 0xF"), cpus=4, short=True)

    def test_report_requires_exact_limits_mask_alignment_and_signature(self):
        for key in (b"native 9", b"arch 9", b"CPU 4", b"mask 0xF", b"8664", b"4096",
                    b"65536", b"0x280000000000", b"0x28000BFFFFFF", b"0x280004000000",
                    b"0x906EA", b"family 6", b"revision 0x9E0A"):
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                check_output(WIN64.replace(key, key[:-1] + b"3"), cpus=4, short=False)
        for data in (b"", WIN32 + b" ", WIN32[:-1], WIN64):
            with self.subTest(data=data), self.assertRaises(RuntimeError):
                check_output(data, cpus=1, short=True)

    def test_matching_kernel_summary_and_native_process(self):
        for log, cpus in ((SINGLE, 1), (PARALLEL, 4)):
            for short in (False, True):
                self.assertIsNone(check_process(log, cpus=cpus, short=short, complete=False))
                done = log + (SHORT if short else "") + EXIT
                self.assertEqual(check_process(done, cpus=cpus, short=short, complete=True), 5)

    def test_wrong_processor_count_and_incomplete_ap_startup_are_rejected(self):
        for bad in (SINGLE, PARALLEL.replace("started_cpus=4", "started_cpus=3"),
                    PARALLEL.replace("firmware_aps=3", "firmware_aps=4"),
                    PARALLEL.replace("workers=3", "workers=1"),
                    PARALLEL.replace("checksum_ok=true", "checksum_ok=false"),
                    PARALLEL.replace("cpus=4 |", "cpus=1 |")):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(bad, cpus=4, short=False, complete=False)

    def test_wrong_caller_or_process_and_other_execution_paths_are_rejected(self):
        for bad in (SHORT + EXIT, EXIT + EXIT, EXIT.replace("calls=9", "calls=8"),
                    EXIT.replace("exit=0", "exit=15"), EXIT.replace("unknown=0", "unknown=1"),
                    "desktop: builtin terminal opened\n" + EXIT, "compat offloaded\n" + EXIT):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(SINGLE + bad, cpus=1, short=False, complete=True)
        for bad in (EXIT, SHORT.replace("pid=5", "pid=6") + EXIT):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(SINGLE + bad, cpus=1, short=True, complete=True)
        with self.assertRaises(RuntimeError):
            check_process(SINGLE + EXIT, cpus=1, short=False, complete=False)


class MessageChoiceTests(unittest.TestCase):
    def test_all_button_combinations_for_both_abis(self):
        for template, cpus, short in [(WIN64, 4, False), (WIN32, 1, True)]:
            for label, answers, show in [
                ("yes-retry", b"Answers 6 / 4  checks 2", True),
                ("yes-cancel", b"Answers 6 / 2  checks 1", True),
                ("no-retry", b"Answers 7 / 4  checks 2", False),
                ("no-cancel", b"Answers 7 / 2  checks 1", False),
            ]:
                with self.subTest(label=label, short=short):
                    lines = template.splitlines()
                    lines[3:5] = [answers] + (lines[3:5] if show else [])
                    data = b"\n".join(lines)
                    check_output(data, cpus=cpus, short=short, questions=label)
                    for wrong in [template, data.replace(answers, b"Answers 1 / 2  checks 1")]:
                        with self.assertRaises(RuntimeError):
                            check_output(wrong, cpus=cpus, short=short, questions=label)
                    for other in SYSTEM["BUTTONS"]:
                        if other != label:
                            with self.assertRaises(RuntimeError):
                                check_output(data, cpus=cpus, short=short, questions=other)

    def dialogs(self, short):
        segments = []
        for calls in [6, 7, 11]:
            prefix = SHORT.replace("imports=9 calls=9", f"imports=11 calls={calls}") if short else ""
            if calls < 11:
                line = f"native: Windows dialog parked pid=5 calls={calls} saved_bytes=12288\n"
            else:
                line = EXIT.replace("calls=9", "calls=11")
            if calls > 6:
                prefix = f"native: Windows dialog resumed pid=5 calls={6 if calls == 7 else 7}\n" + prefix
            segments.append(prefix + line)
        return segments

    def test_each_park_and_resume_matches_one_native_caller(self):
        for short in [False, True]:
            for stage in [1, 2, 3]:
                log = SINGLE + "".join(self.dialogs(short)[:stage])
                self.assertEqual(check_process(log, cpus=1, short=short,
                                               complete=stage == 3, stage=stage), 5)
                for other in [1, 2, 3]:
                    if other != stage:
                        with self.assertRaises(RuntimeError):
                            check_process(log, cpus=1, short=short, complete=other == 3, stage=other)

    def test_missing_pages_wrong_task_and_changed_calls_fail(self):
        for short in [False, True]:
            parts = self.dialogs(short)
            good = "".join(parts)
            for bad in [good.replace("12288", "8192"), good + EXIT,
                        good.replace("pid=5", "pid=6", 1), good.replace("calls=7", "calls=6"),
                        good.replace("unknown=0", "unknown=1"), good.replace("exit=0", "exit=24"),
                        "".join(self.dialogs(not short)), parts[0] + parts[2]]:
                with self.subTest(short=short, events=bad), self.assertRaises(RuntimeError):
                    check_process(SINGLE + bad, cpus=1, short=short, complete=True, stage=3)


    def test_split_memory_requires_two_sparse_snapshots_and_all_checks(self):
        for short in (False, True):
            parts = self.dialogs(short)
            split = [fragment.replace("calls=6", "calls=10").replace("calls=7", "calls=12")
                     .replace("calls=11", "calls=25")
                     .replace("calls=12 saved_bytes=12288", "calls=12 saved_bytes=16384")
                     for fragment in parts]
            good = "".join(split)
            for stage in (1, 2, 3):
                log = SINGLE + "".join(split[:stage])
                self.assertEqual(check_process(log, cpus=1, short=short, stage=stage,
                                               complete=stage == 3, split=True), 5)
            for bad in ("".join(parts), good.replace("16384", "12288"), good.replace("12288", "8192"),
                        good.replace("calls=25", "calls=24"), good.replace("exit=0", "exit=29"),
                        good.replace("calls=12", "calls=11"), good.replace("pid=5", "pid=1", 1)):
                with self.subTest(short=short, events=bad), self.assertRaises(RuntimeError):
                    check_process(SINGLE + bad, cpus=1, short=short, stage=3, complete=True, split=True)
            with self.assertRaises(RuntimeError):
                check_process(SINGLE + good, cpus=1, short=short, stage=3, complete=True)
            with self.assertRaises(RuntimeError):
                check_process(SINGLE + (SHORT if short else "") + EXIT, cpus=1, short=short,
                              complete=True, split=True)

    def test_split_report_requires_every_reused_page_to_be_zero(self):
        for short, template, cpus in ((False, WIN64, 4), (True, WIN32, 1)):
            for label, answers, show in (("yes-retry", b"Answers 6 / 4  checks 2", True),
                                         ("no-cancel", b"Answers 7 / 2  checks 1", False)):
                lines = template.splitlines()
                record = b"Reserved 5  reset 5"
                lines[3:5] = [answers, record] + (lines[3:5] if show else [])
                report = b"\n".join(lines)
                check_output(report, cpus=cpus, short=short, questions=label, split=True)
                for bad in [report.replace(b"Reserved 5", b"Reserved 4"),
                            report.replace(b"reset 5", b"reset 4"), report.replace(record + b"\n", b"")]:
                    with self.assertRaises(RuntimeError):
                        check_output(bad, cpus=cpus, short=short, questions=label, split=True)
                with self.assertRaises(RuntimeError):
                    check_output(report, cpus=cpus, short=short, questions=label)

    def test_split_cannot_run_without_dialogs(self):
        with self.assertRaises(RuntimeError):
            SYSTEM["build"](None, short=False, split=True)
        with self.assertRaises(RuntimeError):
            check_output(WIN32, cpus=1, short=True, split=True)

    def test_query_requires_the_extra_import_and_saved_image_counter(self):
        for short in (False, True):
            def header(calls):
                return f"native: PE32 ring3 pid=5 imports=12 calls={calls}\n" if short else ""

            parts = [
                header(17) + "native: Windows dialog parked pid=5 calls=17 saved_bytes=16384\n",
                "native: Windows dialog resumed pid=5 calls=17\n" + header(20)
                + "native: Windows dialog parked pid=5 calls=20 saved_bytes=20480\n",
                "native: Windows dialog resumed pid=5 calls=20\n" + header(38)
                + EXIT.replace("calls=9", "calls=38"),
            ]
            for stage in (1, 2, 3):
                log = SINGLE + "".join(parts[:stage])
                self.assertEqual(check_process(log, cpus=1, short=short, stage=stage,
                                               complete=stage == 3, split=True, query=True), 5)
            invalid = [log.replace("16384", "12288"), log.replace("20480", "16384"),
                       log.replace("calls=17", "calls=16"), log.replace("calls=20", "calls=19"),
                       log.replace("calls=38", "calls=37"), log.replace("exit=0", "exit=35")]
            if short:
                invalid.append(log.replace("imports=12", "imports=11"))
            for bad in invalid:
                with self.assertRaises(RuntimeError):
                    check_process(bad, cpus=1, short=short, stage=3, complete=True, split=True, query=True)
            with self.assertRaises(RuntimeError):
                check_process(log, cpus=1, short=short, stage=3, complete=True, split=True)

    def test_query_report_counts_all_thirteen_queries_and_rejects_other_profiles(self):
        for short, template, cpus in ((False, WIN64, 4), (True, WIN32, 1)):
            lines = template.splitlines()
            lines[3:3] = [b"Answers 6 / 4  checks 2", b"Reserved 5  reset 5  queries 13"]
            report = b"\n".join(lines)
            opts = dict(cpus=cpus, short=short, questions="yes-retry")
            check_output(report, split=True, query=True, **opts)
            for invalid in (report.replace(b"queries 13", b"queries 12"), report.replace(b"  queries 13", b"")):
                with self.assertRaises(RuntimeError):
                    check_output(invalid, split=True, query=True, **opts)
            with self.assertRaises(RuntimeError):
                check_output(report, split=True, **opts)
            with self.assertRaises(RuntimeError):
                check_output(report, query=True, **opts)
            with self.assertRaises(RuntimeError):
                SYSTEM["build"](None, short=short, questions=True, query=True)

if __name__ == "__main__":
    unittest.main()
