"""Check that the Win64 disk probe detects eager reads and conversions."""
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from subprocess import CompletedProcess

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-files.py")))


class DesktopDiskTest(unittest.TestCase):
    @staticmethod
    def package(disk, images):
        builder = Path(__file__).parent / "fixtures" / "desktop-files" / "build.py"
        return runpy.run_path(str(builder))["package_disk"](disk, images)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mformat", "mmd", "mcopy")),
                         "requires mtools for the FAT16 comparison")
    def test_command_disk_matches_across_host_clocks_and_time_zones(self):
        images = {"linhome.orbimg": bytes(range(256)), "winhome.exe": b"\x00\tcommand\xff"}
        checksums = {name: hashlib.sha256(data).hexdigest() for name, data in images.items()}
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            for name, data in images.items():
                (folder / name).write_bytes(data)
            disks = []
            for tz, epoch in (("GMT+9", "978307200"), ("GMT-5", "1704067200")):
                with patch.dict(os.environ, TZ=tz, SOURCE_DATE_EPOCH=epoch):
                    path = folder / f"disk-{epoch}.img"
                    self.assertEqual(self.package(path, images), checksums)
                    self.assertEqual(os.environ["TZ"], tz)
                    self.assertEqual(os.environ["SOURCE_DATE_EPOCH"], epoch)
                    disks.append(path.read_bytes())
            self.assertEqual(len(disks[0]), 4 * 1024 * 1024)
            self.assertEqual(disks[0][54:62], b"FAT16   ")
            self.assertEqual(int.from_bytes(disks[0][39:43], "little"), 0x20000101)
            # The first root entry is /pkg. FAT stores local time in both
            # the creation and modification fields, so verify midnight UTC.
            data = disks[0]
            sector = int.from_bytes(data[11:13], "little")
            reserved = int.from_bytes(data[14:16], "little")
            sectors_per_fat = int.from_bytes(data[22:24], "little")
            root = (reserved + data[16] * sectors_per_fat) * sector
            self.assertEqual(data[root:root + 11], b"PKG        ")
            self.assertEqual(data[root + 14:root + 18], b"\x00\x00\x21\x28")
            self.assertEqual(data[root + 22:root + 26], b"\x00\x00\x21\x28")
            for disk in disks:
                self.assertEqual(disk[-sector:], bytes(sector))
            self.assertTrue(disks[0] == disks[1])

    def test_command_disk_still_rejects_a_changed_file(self):
        with (TemporaryDirectory() as tmp, patch("subprocess.run"),
              patch("subprocess.check_output", return_value=b"bad"),
              self.assertRaisesRegex(ValueError, "package round-trip failed")):
            self.package(Path(tmp) / "disk.img", {"winhome.exe": b"expected"})

    def test_command_disk_never_reuses_an_existing_file(self):
        with TemporaryDirectory() as tmp, patch("subprocess.run") as run:
            disk = Path(tmp) / "disk.img"
            disk.write_bytes(b"existing")
            with self.assertRaises(FileExistsError):
                self.package(disk, {})
            run.assert_not_called()
            self.assertEqual(disk.read_bytes(), b"existing")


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

    def test_sync_requires_deleted_entries_to_reach_disk_and_a_fresh_listing(self):
        written = [CompletedProcess([], 0, x) for x in (b"tree\0", b"kept\0", b"receipt\0")]
        stale = [CompletedProcess([], 0, b"tree\0prior\0"), *written[1:]]
        pending = [CompletedProcess([], 1), *stale]
        with (patch("subprocess.run", side_effect=pending + written) as read,
              patch("time.sleep") as wait):
            listing = probe["synced_tree"]("tool", "disk")
            self.assertEqual(read.call_count, 7)
            self.assertEqual(wait.call_count, 2)
            self.assertEqual(listing["/home/user"], b"tree\0")
        with (patch("subprocess.run", side_effect=stale),
              patch("time.monotonic", side_effect=[0, 0, 36]), patch("time.sleep")):
            with self.assertRaisesRegex(AssertionError, "stale"):
                probe["synced_tree"]("tool", "disk")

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

    def test_fresh_argument_line_has_an_empty_tail_after_a_quoted_pair(self):
        command = probe["argument_command"]
        self.assertEqual(command("/pkg/winhome.exe", "f3bbbc24798cedac"),
                         '/pkg/winhome.exe f3bbbc24798cedac "two words" ""')
        self.assertEqual(command("/pkg/winhome.exe", "f3bbbc24798cedac", "tabs"),
                         '/pkg/winhome.exe f3bbbc24798cedac "two words" "$(cat lintab)" ""')
        for token in ("", "a"*17, "0"*15, "0"*15+" "):
            with self.assertRaises(ValueError):
                command("/pkg/winhome.exe", token)

    def test_argument_routes_distinguish_identical_call_counts_and_the_control(self):
        check = probe["path_results"]
        seed = b"f3bbbc24798cedac"
        for name, suffix, imports in [
            ("files", b"", []),
            ("narrow", b" line A", ["GetCommandLineA"]),
            ("wide", b" line W", ["GetCommandLineW"]),
            ("argv", b" argv 4", ["GetCommandLineW", "CommandLineToArgvW"]),
            ("both", b" lines A W", ["GetCommandLineA", "GetCommandLineW"]),
            ("tabs", b" tab A W 5", ["GetCommandLineA", "GetCommandLineW", "CommandLineToArgvW"]),
        ]:
            flags = dict(timestamps=False, resize=False, tree=False, offsets=False, args=name)
            report = b"windows saved UTF-8 cwd" + suffix + b"\r\n"
            calls = 30 + len(imports)
            rows = dict(Windows=dict(direct=True, calls=calls))
            check(rows, seed, seed, report, **flags)
            self.assertEqual(rows["Windows"]["argument_imports"], imports)
            words = ["two words", "two\twords"] if name == "tabs" else ["two words"]
            self.assertEqual(rows["Windows"]["sent_arguments"], [seed.decode(), *words, ""])
            self.assertIs(rows["Windows"]["checked_arguments"], bool(imports))
            for count, line in [(calls-1, report), (calls, report+b" line W"),
                                (calls, report.replace(b" cwd", b" cwd line A"))]:
                candidate = dict(Windows=dict(direct=True, calls=count))
                with self.assertRaises(AssertionError):
                    check(candidate, seed, seed, line, **flags)
                self.assertNotIn("checked_arguments", candidate["Windows"])
            if suffix:
                for wrong in (b"", b" line A", b" line W", b" argv 4", b" lines A W", b" tab A W 5"):
                    if wrong != suffix:
                        with self.assertRaises(AssertionError):
                            check(rows, seed, seed, report.replace(suffix, wrong), **flags)

    def test_argument_marker_is_checked_before_the_offset_and_resize_reports(self):
        check = probe["info_results"]
        fields = b"0000000000001000 01daccd901234567\n"
        win = (fields + b"windows verified tree cleanup\r\n"
               + b"windows verified FILETIME basic and standard UTF-8 cwd argv 4"
               + b" offsets 4294967297 resized 8193 and restored\r\n")
        linux = (fields + b"linux verified tree receipt and cleanup\n"
                 + b"linux verified UTF-8 file\nlinux verified Win64 dates and size\n")
        flags = dict(resize=True, tree=True, offsets=True, paths=True)
        rows = dict(Windows=dict(calls=98), LinuxReader=dict(calls=17))
        for mode in (None, "files", "narrow", "wide", "both"):
            with self.assertRaises(AssertionError):
                check(rows, win, linux, args=mode, **flags)
        check(rows, win, linux, args="argv", **flags)
        both = win.replace(b" argv 4", b" lines A W")
        check(rows, both, linux, args="both", **flags)
        with self.assertRaises(AssertionError):
            check(rows, both, linux, args="argv", **flags)
        marked = win.replace(b" argv 4", b" argv 4 module A W")
        rows["Windows"]["calls"] += 8
        check(rows, marked, linux, args="argv", module=True, **flags)
        found = marked.replace(b" module A W", b" module A W find A 2")
        rows["Windows"]["calls"] += 16
        check(rows, found, linux, args="argv", module=True, find=True, **flags)
        with self.assertRaises(AssertionError):
            check(rows, marked, linux, args="argv", module=True, find=True, **flags)
        with self.assertRaises(AssertionError):
            check(rows, marked, linux, args="argv", **flags)
        with self.assertRaises(AssertionError):
            check(rows, win, linux, args="argv", module=True, **flags)
        self.assertEqual(rows["Windows"]["allocation_bytes"], 4096)

    def test_module_name_checks_both_imports_after_changing_the_directory(self):
        check = probe["path_results"]
        seed = b"0123456789abcdef"
        flags = dict(timestamps=False, resize=False, tree=False, offsets=False)
        for mode, suffix, calls in [(None, b"", 38), ("argv", b" argv 4", 40)]:
            label = b" module A W"
            line = b"windows saved UTF-8 cwd" + suffix + label + b"\r\n"
            rows = dict(Windows=dict(direct=True, calls=calls))
            check(rows, seed, seed, line, args=mode, module=True, **flags)
            self.assertEqual(rows["Windows"]["module_file"], r"C:\winhome.exe")
            self.assertEqual(rows["Windows"]["module_imports"], ["GetModuleFileNameA", "GetModuleFileNameW"])
            for enabled, count, data in [(False, calls, line), (True, calls-1, line),
                                         (True, calls, line.replace(label, b"")),
                                         (True, calls, line + label)]:
                candidate = dict(Windows=dict(direct=True, calls=count))
                with self.assertRaises(AssertionError):
                    check(candidate, seed, seed, data, args=mode, module=enabled, **flags)
                self.assertNotIn("module_file", candidate["Windows"])

    def test_utf8_directory_search_requires_the_two_name_record_and_read(self):
        check = probe["path_results"]
        seed = b"0123456789abcdef"
        flags = dict(timestamps=False, resize=False, tree=False, offsets=False)
        marker = b" find A 2"
        for module, calls in [(False, 46), (True, 54)]:
            line = b"windows saved UTF-8 cwd" + (b" module A W" if module else b"") + marker
            rows = dict(Windows=dict(direct=True, calls=calls))
            check(rows, seed, seed, line, module=module, find=True, **flags)
            self.assertEqual(rows["Windows"]["utf8_search_names"], ["файл.txt", "файл2.txt"])
            self.assertEqual(rows["Windows"]["find_record_bytes"], 320)
            for enabled, count, data in [(False, calls, line), (True, calls-1, line),
                                         (True, calls, line.replace(marker, b"")),
                                         (True, calls, line + marker)]:
                candidate = dict(Windows=dict(direct=True, calls=count))
                with self.assertRaises(AssertionError):
                    check(candidate, seed, seed, data, module=module, find=enabled, **flags)
                self.assertNotIn("utf8_search_names", candidate["Windows"])

    def test_directory_cursors_switch_encoding_and_exhaust_in_the_original_one(self):
        check = probe["path_results"]
        seed = b"0123456789abcdef"
        flags = dict(timestamps=False, resize=False, tree=False, offsets=False)
        one = b"windows saved UTF-8 cwd find A 2"
        both = one + b" cursor A W"
        rows = dict(Windows=dict(direct=True, calls=56))
        check(rows, seed, seed, both, find="mixed", **flags)
        self.assertEqual(rows["Windows"]["find_cursor_order"], ["A-W-A", "W-A-W"])
        self.assertEqual(rows["Windows"]["find_record_bytes"], 320)
        self.assertEqual(rows["Windows"]["find_wide_record_bytes"], 592)
        for mode, calls, line in [("mixed", 55, both), ("mixed", 56, one),
                                  ("utf8", 56, both), ("mixed", 56, both + b" cursor A W"),
                                  ("mixed", 56, both.replace(b" find A 2", b""))]:
            candidate = dict(Windows=dict(direct=True, calls=calls))
            with self.assertRaises(AssertionError):
                check(candidate, seed, seed, line, find=mode, **flags)
            self.assertNotIn("find_cursor_order", candidate["Windows"])

    def test_shared_path_needs_both_encodings_the_live_seed_and_the_full_calls(self):
        check = probe["path_results"]
        seed = b"0123456789abcdef"
        report = b"windows saved UTF-8 cwd\r\n"
        for tree, offsets, calls, reader in [
            (False, False, 30, 0), (False, True, 43, 0),
            (False, False, 46, 12), (True, True, 96, 17),
        ]:
            flags = dict(timestamps=bool(reader), resize=tree, tree=tree, offsets=offsets)
            rows = dict(Windows=dict(direct=True, calls=calls))
            if reader:
                rows["LinuxReader"] = dict(calls=reader)
            check(rows, seed, seed, report, **flags)
            for row in rows.values():
                self.assertEqual(row["shared_file"], "/home/user/тест/файл.txt")
                self.assertEqual(row["shared_bytes"], 16)
            self.assertEqual(rows["Windows"]["utf8_leaf_offset"], 12)
            self.assertEqual(rows["Windows"]["utf16_leaf_offset_bytes"], 16)
            variants = [
                (False, calls, seed, seed, report, reader),
                (True, calls-1, seed, seed, report, reader),
                (True, calls, seed, seed[::-1], report, reader),
                (True, calls, b"", b"", report, reader),
                (True, calls, seed, seed, b"windows saved\r\n", reader),
                (True, calls, seed, seed, report*2, reader),
            ]
            if reader:
                variants.append((True, calls, seed, seed, report, reader-1))
            for direct, n, challenge, file, text, reads in variants:
                candidate = dict(Windows=dict(direct=direct, calls=n))
                if reader:
                    candidate["LinuxReader"] = dict(calls=reads)
                with self.assertRaises(AssertionError):
                    check(candidate, challenge, file, text, **flags)
                self.assertNotIn("shared_file", candidate["Windows"])

    def test_linux_reader_must_confirm_its_own_unicode_open(self):
        check = probe["info_results"]
        fields = b"0000000000001000 01daccd901234567\n"
        win = fields + b"windows verified FILETIME basic and standard UTF-8 cwd\r\n"
        dates = b"linux verified Win64 dates and size\n"
        linux = fields + b"linux verified UTF-8 file\n" + dates
        rows = dict(Windows=dict(calls=46), LinuxReader=dict(calls=12))
        for w, l, paths in [(win, fields + dates, True),
                            (win.replace(b" UTF-8 cwd", b""), linux, True),
                            (win, linux, False)]:
            with self.assertRaises(AssertionError):
                check(rows, w, l, False, paths=paths)
        check(rows, win, linux, False, paths=True)
        self.assertEqual(rows["LinuxReader"]["allocation_bytes"], 4096)

    def test_split_offsets_require_the_original_pe_a_fresh_tail_and_full_call_count(self):
        check = probe["offset_results"]
        mark = b" offsets 4294967297"
        for dates, resize, info, tree, count in [
            (False, False, False, False, 24), (True, False, False, False, 25),
            (True, True, True, False, 49), (True, True, True, True, 77),
        ]:
            kwargs = dict(timestamps=dates, resize=resize, info=info, tree=tree)
            report = b"windows saved" + mark + (b" resized 8193 and restored" if resize else b"") + b"\r\n"
            windows = dict(direct=True, calls=count)
            check(windows, report, 30, **kwargs)
            self.assertEqual(windows["split_position"], 4294967297)
            self.assertEqual(windows["unchanged_length"], 30)
            self.assertTrue(windows["checked_last_byte"])
            for direct, n, line, size in [
                (False, count, report, 30), (True, count - 1, report, 30),
                (True, count, report.replace(mark, b""), 30),
                (True, count, report.replace(mark, mark * 2), 30),
                (True, count, report.replace(b"4294967297", b"1"), 30),
                (True, count, report, 31),
            ]:
                candidate = dict(direct=direct, calls=n)
                with self.assertRaises(AssertionError):
                    check(candidate, line, size, **kwargs)
                self.assertEqual(candidate, dict(direct=direct, calls=n))

    def test_split_offsets_survive_the_two_program_information_comparison(self):
        check = probe["info_results"]
        fields = b"0000000000001000 01daccd901234567\n"
        win = fields + b"windows verified FILETIME basic and standard offsets 4294967297\r\n"
        linux = fields + b"linux verified Win64 dates and size\n"
        results = dict(Windows=dict(calls=40), LinuxReader=dict(calls=9))
        with self.assertRaises(AssertionError):
            check(results, win, linux, False)
        check(results, win, linux, False, offsets=True)
        self.assertEqual(results["Windows"]["allocation_bytes"], 4096)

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

    def test_plain_commands_require_one_untouched_group_or_the_eager_stack(self):
        check = probe["check"]
        for mode, size in [("plain-eager", 2097152), ("plain-demand", 32768)]:
            rows = list(self.lines)
            for i in (1, 0):
                rows.insert(3 + 3 * i, f"v2-stack: pid={i+1} initial_bytes={size} "
                            f"committed_bytes={size} faults=0 install_us=5 setup_us=8")
            good = "\n".join(rows)
            result = check(good, 2048, mode)
            self.assertEqual(result["Linux"]["initial_bytes"], size)
            self.assertEqual(result["Windows"]["committed_bytes"], size)
            self.assertEqual(result["Windows"]["faults"], 0)
            for bad in (good.replace("committed_bytes=", "committed_bytes=9"),
                        good.replace("initial_bytes=", "initial_bytes=9"),
                        good.replace("faults=0", "faults=2"),
                        good.replace("calls=10", "calls=9")):
                with self.assertRaises(AssertionError):
                    check(bad, 2048, mode)
            for wrong in ("eager", "demand", "invalid"):
                with self.assertRaises(AssertionError):
                    check(good, 2048, wrong)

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

    def test_info_requires_third_distinct_linux_process_and_correct_reboot_boundary(self):
        check = probe["check"]
        first = "\n".join(self.lines).replace("calls=11", "calls=27")
        third = [
            "packages: read on demand bytes=1263 cluster=7",
            "native: ORBIMG console bytes=1263 regions=4",
            "native: Linux ring3 pid=3 calls=9 exit=0 load_ms=1 run_ms=2 peak_threads=1 unknown=0",
        ]
        one_boot = first + "\n" + "\n".join(third)
        result = check(one_boot, 2048, reader_bytes=1263)
        self.assertEqual(result["LinuxReader"]["pid"], 3)
        self.assertNotIn("boots", result)
        second = "\n".join(self.lines[:1] + third).replace("pid=3", "pid=1")
        result = check(first, 2048, second=second, reader_bytes=1263)
        self.assertEqual(result["boots"], 2)
        self.assertTrue(result["LinuxReader"]["after_reboot"])
        self.assertNotIn("after_reboot", result["Windows"])
        for bad in [first, one_boot.replace("pid=3", "pid=1"),
                    one_boot.replace("cluster=7", "cluster=5"),
                    one_boot.replace("bytes=1263", "bytes=671"),
                    one_boot.replace("ORBIMG console bytes=1263", "PE32+ console bytes=1263"),
                    one_boot.replace("calls=9", "calls=8"), one_boot + "\n" + third[0]]:
            with self.subTest(bad=bad), self.assertRaises(AssertionError):
                check(bad, 2048, reader_bytes=1263)
        for a, b in [
            (one_boot, self.lines[0]), (first, second.replace("exit=0", "exit=104")),
            (first, second.replace("unknown=0", "unknown=1")),
            (first + "\n" + third[0], second.replace(third[0], "")),
            ("\n".join(self.lines[:4]), "\n".join(self.lines[:1] + self.lines[4:] + third)),
        ]:
            with self.subTest(a=a, b=b), self.assertRaises(AssertionError):
                check(a, 2048, second=b, reader_bytes=1263)

    def test_info_checks_native_allocation_and_change_ticks_in_both_reports(self):
        verify = probe["info_results"]
        fields = b"0000000000001000 01db03c212345678\n"
        windows = fields + b"windows verified FILETIME basic and standard"
        reader = fields + b"linux verified Win64 dates and size\n"
        for resize, count in [(False, 27), (True, 36)]:
            suffix = b" resized 8193 and restored" if resize else b""
            line = windows + suffix + b"\r\n"
            results = {"Windows": {"calls": count}, "LinuxReader": {"calls": 9}}
            verify(results, line, reader, resize)
            for name in results:
                self.assertEqual(results[name]["allocation_bytes"], 4096)
                self.assertEqual(results[name]["change_filetime"], 0x01db03c212345678)
            for win, linux, win_calls, read_calls in [
                (line, reader, count-1, 9), (line, reader, count, 8),
                (line.replace(b"basic and standard", b""), reader, count, 9),
                (line, reader.replace(b"1000 ", b"2000 "), count, 9),
                (line, reader.replace(b"5678", b"5679"), count, 9),
                (line, reader[:-1], count, 9),
                (line.replace(b"1000 ", b"0000 "), reader.replace(b"1000 ", b"0000 "), count, 9),
                (line.replace(b"01db03c212345678", b"0000000000000000"),
                 reader.replace(b"01db03c212345678", b"0000000000000000"), count, 9),
            ]:
                result = {"Windows": {"calls": win_calls}, "LinuxReader": {"calls": read_calls}}
                with self.subTest(win=win, linux=linux), self.assertRaises(AssertionError):
                    verify(result, win, linux, resize)
                self.assertNotIn("change_filetime", result["Windows"])

    def test_info_stack_report_for_the_independent_reader_cannot_be_skipped(self):
        rows = list(self.lines)
        rows.extend([
            "packages: read on demand bytes=1263 cluster=7",
            "native: ORBIMG console bytes=1263 regions=4",
            "native: Linux ring3 pid=3 calls=9 exit=0 load_ms=1 run_ms=2 peak_threads=1 unknown=0",
        ])
        for i, groups in reversed(list(enumerate((13, 6, 3)))):
            rows.insert(3 + 3 * i, f"v2-stack: pid={i+1} initial_bytes=32768 "
                        f"committed_bytes={groups*32768} faults=2 install_us=5 setup_us=8")
        log = "\n".join(rows).replace("calls=10", "calls=19")
        result = probe["check"](log, 2048, "demand", reader_bytes=1263)
        self.assertEqual(result["LinuxReader"]["committed_bytes"], 98304)
        with self.assertRaises(AssertionError):
            probe["check"](log.replace("v2-stack: pid=3", "missing"), 2048,
                           "demand", reader_bytes=1263)

    def test_tree_requires_independent_win_and_linux_reports(self):
        verify = probe["info_results"]
        fields = b"0000000000001000 01db03c212345678\n"
        win_note = b"windows verified tree cleanup\r\n"
        linux_note = b"linux verified tree receipt and cleanup\n"
        reader = fields + linux_note + b"linux verified Win64 dates and size\n"
        result = {"Windows": {"calls": 64}, "LinuxReader": {"calls": 14}}
        for resize in [False, True]:
            suffix = b" resized 8193 and restored" if resize else b""
            line = fields + win_note + b"windows verified FILETIME basic and standard" + suffix + b"\r\n"
            verify(result, line, reader, resize, True)
            for win, linux, tree in [
                (line, reader, False),
                (line.replace(win_note, b""), reader, True),
                (line, reader.replace(linux_note, b""), True),
                (line, reader.replace(linux_note, 2 * linux_note), True),
                (line.replace(b"1000 ", b"2000 "), reader, True),
            ]:
                with self.subTest(win=win, linux=linux, tree=tree), self.assertRaises(AssertionError):
                    verify(result, win, linux, resize, tree)

    def test_tree_requires_a_fresh_receipt_clean_disk_and_all_three_call_counts(self):
        verify = probe["tree_results"]
        seed = b"0123456789abcdef"
        home, tree, kept = "/home/user", "/home/user/tree", "/home/user/tree/kept"
        listing = {home: b"deskseed\0tree\0winreport\0", tree: b"kept\0", kept: b"receipt\0"}
        for resize, win in [(False, 55), (True, 64)]:
            for allocate, lin in [(False, 16), (True, 23)]:
                def counts(linux=lin, windows=win, reader=14):
                    return {"Linux": {"calls": linux}, "Windows": {"calls": windows},
                            "LinuxReader": {"calls": reader}}
                result = counts()
                verify(result, seed, seed, seed[::-1], listing, resize, allocate)
                self.assertEqual(result["Linux"]["created"], home + "/prior/cache")
                self.assertEqual(result["Windows"]["receipt"], kept + "/receipt")
                self.assertEqual(result["LinuxReader"]["removed_directories"],
                                 [home + "/prior", tree + "/stage"])
                for bad in [counts(linux=lin-1), counts(windows=win-1), counts(reader=13)]:
                    with self.assertRaises(AssertionError):
                        verify(bad, seed, seed, seed[::-1], listing, resize, allocate)
                    self.assertNotIn("receipt", bad["Windows"])
                for name, data in [(home, b"prior\0tree\0"), (home, b"deskseed\0"),
                                   (home, b"tree\0tree\0"), (tree, b"kept\0stage\0"),
                                   (kept, b""), (kept, b"receipt\0probe\0")]:
                    with self.subTest(name=name, data=data), self.assertRaises(AssertionError):
                        verify(counts(), seed, seed, seed[::-1], {**listing, name: data}, resize, allocate)
        for data, old, new in [(seed, seed, seed), (seed, b"", seed[::-1]), (b"", b"", b"")]:
            with self.assertRaises(AssertionError):
                verify(counts(), data, old, new, listing, resize, allocate)
