"""Check that the Win64 disk probe detects eager reads and conversions."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-files.py")))


class DesktopFilesTest(unittest.TestCase):
    lines = [
        "Orbita OS: UEFI entry reached",
        "packages: read on demand bytes=671 cluster=3",
        "native: ORBIMG console bytes=671 regions=3",
        "native: Linux ring3 pid=1 calls=10 exit=0 load_ms=2 run_ms=3 peak_threads=1 unknown=0",
        "packages: read on demand bytes=2048 cluster=5",
        "native: PE32+ console bytes=2048 regions=3",
        "native: Windows ring3 pid=2 calls=11 exit=0 load_ms=3 run_ms=2 peak_threads=1 unknown=0",
    ]

    def test_direct_pe_needs_a_distinct_late_read_and_original_size(self):
        check = probe["check"]
        log = "\r\n".join(self.lines)
        self.assertTrue(check(log, 2048)["Windows"]["direct"])
        self.assertNotIn("direct", check(log)["Windows"])
        for old, new in [
            ("cluster=5", "cluster=3"), ("PE32+", "ORBIMG"), ("regions=3", "regions=0"),
            ("pid=2", "pid=1"), ("unknown=0", "unknown=1"), ("calls=11", "calls=10"),
            ("bytes=2048", "bytes=1900"), ("exit=0", "exit=125"),
            ("671 regions", "700 regions"), ("peak_threads=1", "peak_threads=2"),
        ]:
            with self.subTest(old=old), self.assertRaises(AssertionError):
                check(log.replace(old, new), 2048)

    def test_boot_order_and_single_reads_are_required(self):
        for order in ([0, 1, 4, 2, 3, 5, 6], [0, 1, 2, 3, 5, 4, 6],
                      [0, 1, 2, 3, 4, 4, 5, 6], [0, 1, 2, 3, 5, 6], [0, 1, 2]):
            with self.subTest(order=order), self.assertRaises(AssertionError):
                probe["check"]("\n".join(self.lines[i] for i in order), 2048)

    def test_timestamp_probe_requires_both_programs_and_floors_before_the_epoch(self):
        verify = probe["timestamp_results"]
        for allocate, required in [(False, 12), (True, 19)]:
            for linux, windows in [(required-1, 12), (required, 11)]:
                with self.assertRaises(AssertionError):
                    verify({"Linux": {"calls": linux}, "Windows": {"calls": windows}}, allocate)
            result = {"Linux": {"calls": required}, "Windows": {"calls": 12}}
            verify(result, allocate)
            self.assertEqual(result["Linux"]["checked_unix_ns"][0], -1)
            self.assertEqual(result["Windows"]["checked_filetime"],
                             [116444735999999999, 133644748341234567])

    def test_resize_requires_distinct_report_call_budget_and_shorter_final_file(self):
        check = probe["resize_results"]
        report = b"windows verified FILETIME resized 8193 and restored\r\n"
        for timestamps, required in [(False, 20), (True, 21)]:
            win = {"calls": required}
            check(win, report, 30, timestamps)
            self.assertEqual((win["extended_to"], win["restored_to"],
                              win["checked_zero_tail"]), (8193, 30, 2))
            for count, msg, size in [(30, b"windows verified FILETIME\r\n", 30),
                                     (required - 1, report, 30),
                                     (required, report, 0), (required, report, 8193)]:
                result = {"calls": count}
                with self.assertRaises(AssertionError):
                    check(result, msg, size, timestamps)
                self.assertEqual(result, {"calls": count})

    def test_stack_report_matches_the_exact_process_and_deep_page_touches(self):
        check = probe["check"]
        for mode, sizes in (("eager", (2097152, 2097152)), ("demand", (425984, 196608))):
            initial, faults = (32768, 2) if mode == "demand" else (2097152, 0)
            rows = list(self.lines)
            for i, count in reversed(list(enumerate(sizes))):
                rows.insert(3 + 3 * i, f"v2-stack: pid={i+1} initial_bytes={initial} "
                            f"committed_bytes={count} faults={faults} install_us=5 setup_us=8")
            good = "\n".join(rows).replace("calls=10", "calls=16")
            self.assertEqual(check(good, 2048, mode)["Windows"]["committed_bytes"], sizes[1])
            for bad in (good.replace("install_us=5", "install_us=9"),
                        good.replace("v2-stack: pid=2", "v2-stack: pid=1"),
                        good.replace("calls=16", "calls=15"),
                        good.replace("initial_bytes=", "initial_bytes=9"),
                        good.replace("committed_bytes=", "committed_bytes=9"),
                        good.replace("faults=", "faults=9"),
                        good + "\nv2-stack:", good.replace("v2-stack:", "other:")):
                with self.subTest(mode=mode, bad=bad), self.assertRaises(AssertionError):
                    check(bad, 2048, mode)

    def test_reboot_read_uses_only_the_disk_and_permits_pid_reuse(self):
        first = "\n".join(self.lines[:4])
        second = "\n".join(self.lines[:1] + self.lines[4:]).replace("pid=2", "pid=1")
        result = probe["check"](first, 2048, second=second)
        self.assertEqual(result["boots"], 2)
        self.assertTrue(result["Windows"]["after_reboot"])
        self.assertTrue(result["Windows"]["direct"])
        self.assertEqual(result["Windows"]["pid"], result["Linux"]["pid"])
        self.assertNotIn("after_reboot", probe["check"]("\n".join(self.lines), 2048)["Windows"])
        for a, b in [
            (first, ""), (first, second + "\nPANIC:"), (first + "\nException Type", second),
            (first, first), (second, first), (first, second + "\n" + self.lines[6]),
            ("\n".join(self.lines), self.lines[0]), (first + "\n" + self.lines[4],
              second.replace(self.lines[4], "")),
            (first, second.replace("PE32+", "ORBIMG")),
            (first, second.replace("cluster=5", "cluster=3")),
            (first, second.replace("bytes=2048", "bytes=2047")),
            (first, second.replace("unknown=0", "unknown=1")),
        ]:
            with self.subTest(a=a, b=b), self.assertRaises(AssertionError):
                probe["check"](a, 2048, second=b)

    def test_process_failure_is_reported_before_waiting_for_a_success_file(self):
        early = probe["fail_early"]
        early("", "Linux")
        early("\n".join(self.lines), "Windows")
        for platform, row in [("Windows", self.lines[6]), ("Linux", self.lines[3])]:
            for code in [65, -1]:
                with self.assertRaisesRegex(AssertionError, f"{platform} process exited with status {code}"):
                    early(row.replace("exit=0", f"exit={code}"), platform)
