"""Exercise the original-program Files checks without starting an emulator."""
from hashlib import sha256
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    files = runpy.run_path(str(HERE / "qemu-win-files.py"))

BOOT = "Orbita OS: orbitafs medium=disk\n"
EVENT = "native: Windows ring3 pid=5 calls=31 exit=0 load_ms=28 run_ms=127 peak_threads=1 unknown=0\n"


class StockWindowsFiles(unittest.TestCase):
    def test_one_process_only_after_click(self):
        check = files["process"]
        check(BOOT)
        self.assertEqual(check(BOOT + EVENT, complete=True), (5, 31))
        with self.assertRaises(RuntimeError):
            check(BOOT + EVENT)
        for log in (BOOT, EVENT, BOOT + EVENT * 2, BOOT + EVENT.replace("exit=0", "exit=1"),
                    BOOT + EVENT.replace("unknown=0", "unknown=1"),
                    BOOT + EVENT.replace("Windows", "Linux"),
                    BOOT + EVENT.replace("calls=31", "calls=0")):
            with self.subTest(log=log), self.assertRaises(RuntimeError):
                check(log, complete=True)

    def test_no_terminal_or_alternate_execution(self):
        for line in ("desktop: builtin terminal opened", "shell-clock: start",
                     "compat offloaded to AP worker", "usb: RAM only:"):
            for suffix in ("", EVENT):
                with self.subTest(line=line, suffix=suffix), self.assertRaises(RuntimeError):
                    files["process"](BOOT + line + "\n" + suffix, complete=bool(suffix))

    def test_original_files_only(self):
        verify = files["verified"]
        payload = b"test"
        stamp = sha256(payload).hexdigest()
        with TemporaryDirectory() as root:
            source = Path(root) / "source"
            link = Path(root) / "link"
            source.write_bytes(payload)
            link.symlink_to(source)
            self.assertEqual(verify(source, 4, stamp), payload)
            for path, size in ((link, 4), (source, 5), (Path(root), 4)):
                with self.subTest(path=path, size=size), self.assertRaises(ValueError):
                    verify(path, size, stamp)
            source.write_bytes(b"Test")
            with self.assertRaises(ValueError):
                verify(source, 4, stamp)

    def test_manual_is_required_for_nroff_only(self):
        for profile, manual in (("nroff", None), ("xxd", Path("manual"))):
            with self.subTest(profile=profile), self.assertRaisesRegex(ValueError, "--manual"):
                files["prepare"](None, None, profile, manual)

    def test_exact_hex_dump(self):
        verify = files["verify_output"]
        correct = b"0007FF804F726269\n746120C2B7205769\n6E646F777320F09F\nAA900A\n"
        verify("xxd", correct)
        for changed in (correct.lower(), correct[:-1], correct.replace(b"\n", b""),
                        correct.replace(b"FF80", b"80FF"), correct + b"Ready\n"):
            with self.subTest(data=changed), self.assertRaises(RuntimeError):
                verify("xxd", changed)

    def test_manual_order_and_plain_text(self):
        verify = files["verify_output"]
        page = (b"VIMTUTOR(1)\nNAME\nstart the Vim tutor on a scratch copy\nSYNOPSIS\n"
                b"DESCRIPTION\noriginal is never changed\n" + b"words " * 140 +
                b"\nOPTIONS\nENVIRONMENT\nNOTES\nSEE ALSO\nVIMTUTOR(1)\n")
        verify("nroff", page)
        for changed in (page[:-14], b"\x1b[0m" + page, b".TH VIMTUTOR 1\n" + page,
                        page.replace(b"NOTES\nSEE ALSO", b"SEE ALSO\nNOTES"),
                        page.replace(b"words " * 140, b"")):
            with self.assertRaises(RuntimeError):
                verify("nroff", changed)


class StockWindowsUuids(unittest.TestCase):
    full = b"2cf6da01-bbac-4dcd-adcb-23456789abcd\n"
    batch = b"".join(str(i).encode() + b"CF6DA01-BBAC-4DCD-ADCB-23456789ABCD\n" for i in range(3, 7))

    def test_count_case_version_variant_and_different_processes(self):
        check = files["uuid_output"]
        check(self.full)
        check(self.batch, self.full)
        for changed in (self.full.upper(), self.full[:-1], self.full + b"\n",
                        self.full.replace(b"-4dcd", b"-7dcd"),
                        self.full.replace(b"-adcb", b"-4dcb"),
                        self.full.replace(b"-adcb", b"-cdcb"),
                        self.full.replace(b"2c", b"+c"), b"Ready\n"):
            with self.subTest(data=changed), self.assertRaises(RuntimeError):
                check(changed)
        for changed in (self.batch.lower(), self.batch[:-37], self.batch + b"\n",
                        self.batch[:37] * 4, self.full.upper() + self.batch[37:]):
            with self.subTest(data=changed), self.assertRaises(RuntimeError):
                check(changed, self.full)

    def test_previous_is_one_validated_report(self):
        previous = files["first_uuid"]
        with TemporaryDirectory() as root:
            source = Path(root) / "uuid.txt"
            alias = Path(root) / "alias"
            alias.symlink_to(source)
            source.write_bytes(self.full)
            self.assertEqual(previous(source), self.full)
            with self.assertRaises(ValueError):
                previous(alias)
            source.write_bytes(self.batch)
            with self.assertRaises(ValueError):
                previous(source)
            source.write_bytes(b"?" * 37)
            with self.assertRaises(RuntimeError):
                previous(source)

    def test_requires_the_real_fill_before_completion(self):
        check = files["process"]
        boot = BOOT + "Orbita OS: TLS entropy from UEFI RNG\n"
        for count, ordinal in [(1, 7), (4, 11)]:
            event = f"win32: random call={ordinal} ok=true\n"
            done = EVENT.replace("calls=31", f"calls={ordinal+4}")
            log = boot + event + done
            self.assertEqual(check(log, complete=True, uuid_count=count), (5, ordinal + 4))
            check(boot, uuid_count=count)
            with self.assertRaises(RuntimeError):
                check(boot + event, uuid_count=count)
            for bad in (BOOT + event + done, boot + done, boot + done + event,
                        boot + event + event + done, log.replace("ok=true", "ok=false"),
                        log.replace("UEFI RNG", "unknown"), boot + event + EVENT,
                        log.replace(f"call={ordinal}", "call=1")):
                with self.subTest(log=bad), self.assertRaises(RuntimeError):
                    check(bad, complete=True, uuid_count=count)

    def test_source_profile_is_pinned_and_has_no_stdin_document(self):
        with TemporaryDirectory() as root:
            work = Path(root)
            code = work / "source"
            code.write_bytes(b"MZ" + b"." * 21654)
            with self.assertRaisesRegex(ValueError, "unexpected W64DevKit input"):
                files["prepare"](work, code, "uuidgen", None)
            self.assertEqual(set(work.iterdir()), {code})
            with self.assertRaisesRegex(ValueError, "--manual"):
                files["prepare"](work, code, "uuidgen", work / "manual")


class StockWindowsPages(unittest.TestCase):
    stack = "v2-stack: pid=5 initial_bytes=32768 committed_bytes=32768 faults=0 install_us=17 setup_us=48\n"
    bss = "win32-bss: pid=5 bytes=2097152 initial_bytes=32768 committed_bytes=65536 faults=1\n"

    def test_measured_data_pages_are_distinct_from_the_baseline(self):
        check = files["page_profile"]
        base = check(self.stack, 5, "eager")
        self.assertEqual((base["stack_bytes"], base["install_us"], base["setup_us"]), (32768, 17, 48))
        self.assertIsNone(base["bss"])
        data = check(self.stack + self.bss, 5, "demand")["bss"]
        self.assertEqual(data, dict(bytes=2097152, initial_bytes=32768, committed_bytes=65536, faults=1))
        data = check(self.stack + self.bss.replace("65536", "98304"), 5, "demand")["bss"]
        self.assertEqual(data["faults"], 1)

    def test_rejects_the_wrong_stack_owner_geometry_and_order(self):
        check = files["page_profile"]
        for bad in ("", self.bss, self.stack + self.bss, self.stack * 2,
                    self.stack.replace("pid=5", "pid=6"), self.stack.replace("17", "49"),
                    self.stack.replace("32768", "2097152"), self.stack.replace("faults=0", "faults=1")):
            with self.subTest(log=bad), self.assertRaises(RuntimeError):
                check(bad, 5, "eager")
        with self.assertRaises(RuntimeError):
            check(self.bss + self.stack, 5, "demand")

    def test_rejects_missing_or_inconsistent_deferred_section(self):
        check = files["page_profile"]
        for bad in ("", self.bss * 2, self.bss.replace("pid=5", "pid=4"),
                    self.bss.replace("2097152", "1048576"), self.bss.replace("32768", "0"),
                    self.bss.replace("65536", "65535"), self.bss.replace("65536", "2097152"),
                    self.bss.replace("faults=1", "faults=2"), self.bss.replace("faults=1", "faults=0")):
            with self.subTest(log=bad), self.assertRaises(RuntimeError):
                check(self.stack + bad, 5, "demand")


class StockWindowsRoot(unittest.TestCase):
    stack = "v2-stack: pid=5 initial_bytes=32768 committed_bytes=32768 faults=0 install_us=17 setup_us=48\n"
    root = "v2-root: pid=5 tables=3 supervisor_2m=8 fixed=0\n"

    def test_standalone_console_and_bss_measurements_are_compatible(self):
        check = files["root_profile"]
        self.assertIsNone(check(self.stack, 5, "sdk")["tables"])
        rows = self.stack + StockWindowsPages.bss.replace("65536 faults=1", "98304 faults=2") + self.root
        mapping = check(rows, 5, "private")
        self.assertEqual(mapping["tables"], dict(owned=3, supervisor_2m=8, fixed=False))
        pages = files["page_profile"](rows, 5, "demand")
        for field in ("pid", "install_us", "setup_us", "stack_bytes"):
            self.assertEqual(mapping[field], pages[field])
        self.assertEqual(pages["bss"]["faults"], 2)

    def test_another_console_may_need_more_stack_pages(self):
        rows = self.stack.replace("committed_bytes=32768 faults=0", "committed_bytes=98304 faults=2")
        mapping = files["root_profile"](rows + self.root, 5, "private")
        self.assertEqual((mapping["stack_bytes"], mapping["stack_faults"]), (98304, 2))

    def test_rejects_wrong_owner_duplicate_tables_and_fixed_layout(self):
        check = files["root_profile"]
        for bad in ("", self.root * 2, self.root.replace("pid=5", "pid=6"),
                    self.root.replace("tables=3", "tables=4"), self.root.replace("2m=8", "2m=7"),
                    self.root.replace("fixed=0", "fixed=1")):
            with self.subTest(row=bad), self.assertRaises(RuntimeError):
                check(self.stack + bad, 5, "private")
        for bad in ("", self.stack * 2, self.stack.replace("17", "49"),
                    self.stack.replace("faults=0", "faults=1"), self.stack.replace("pid=5", "pid=1"),
                    self.stack.replace("committed_bytes=32768", "committed_bytes=32767")):
            with self.subTest(stack=bad), self.assertRaises(RuntimeError):
                check(bad + self.root, 5, "private")
        with self.assertRaises(RuntimeError):
            check(self.root + self.stack, 5, "private")
        with self.assertRaises(RuntimeError):
            check(self.stack + self.root, 5, "sdk")


class StockWindowsInput(unittest.TestCase):
    record = ("win-input: window=17 sequence=40 poll_us=1 release_us=2 approval_frame_us=3 "
              "approved_us=4 frame_us=5 begin_us=6 ready_us=7 drawn_us=8 submitted_us=9\n")

    def test_frame_is_distinct_from_launcher_and_journal_time(self):
        report = files["input_profile"](BOOT + EVENT + self.record, 5)
        self.assertEqual((report["window"], report["sequence"], report["pid"]), (17, 40, 5))
        self.assertEqual(report["release_to_present_us"], 7)
        self.assertEqual((report["release_to_call_us"], report["call_us"],
                          report["return_to_present_us"]), (4, 1, 2))

    def test_no_window_or_event_can_substitute_for_the_completed_command(self):
        for bad in (self.record, EVENT, self.record + EVENT, EVENT * 2 + self.record,
                    EVENT + self.record * 2, EVENT.replace("pid=5", "pid=50") + self.record,
                    EVENT + self.record.replace("window=17", "window=-1")):
            with self.subTest(log=bad), self.assertRaises(RuntimeError):
                files["input_profile"](bad, 5)

    def test_rejects_invalid_clocks_or_reversed_drawing(self):
        for bad in ("poll_us=0", "release_us=4", "approval_frame_us=1", "frame_us=3",
                    "approved_us=8", "ready_us=5", "drawn_us=6", "submitted_us=7",
                    "begin_us=-1", "window=18446744073709551616", "sequence=18446744073709551615"):
            key = bad.partition("=")[0] + "="
            before = next(part for part in self.record.split() if part.startswith(key))
            with self.subTest(record=bad), self.assertRaises(RuntimeError):
                files["input_profile"](EVENT + self.record.replace(" " + before, " " + bad), 5)


class StockWindowsRaster(unittest.TestCase):
    base = ("Orbita OS: smp AP bring-up started_cpus=2 firmware_aps=1\n"
            "Orbita OS: gui first frame (software) async AP\n" + EVENT +
            StockWindowsInput.record.replace("submitted_us=9", "submitted_us=17"))
    cost = ("win-raster: window=17 sequence=40 frame_us=5 recorded_us=9 queued_us=10 start_us=11 "
            "prepared_us=12 painted_us=13 finished_us=14 copying_us=15 copied_us=16 submitted_us=17 "
            "width=1920 height=1080 workers=1 items=260 regions=2 pixels=25601 copies=3 "
            "copy_pixels=25701 area=160,100,320,80 area=0,0,1,1\n")

    def check(self, log, cpus=2):
        return files["raster_profile"](log, files["input_profile"](log, 5), cpus)

    def test_cost_belongs_to_real_output_and_separates_the_cursor(self):
        result = self.check(self.base + self.cost)
        self.assertEqual(result["areas"], [[160, 100, 320, 80], [0, 0, 1, 1]])
        self.assertEqual((result["cpus"], result["pid"], result["pixels"], result["copy_pixels"]),
                         (2, 5, 25601, 25701))
        self.assertEqual(len(result["durations"]), 9)
        self.assertEqual(set(result["durations"].values()), {1})

    def test_four_cpus_can_use_fewer_painters(self):
        log = self.base.replace("cpus=2 firmware_aps=1", "cpus=4 firmware_aps=3")
        for workers in (1, 2, 3):
            report = self.check(log + self.cost.replace("workers=1", f"workers={workers}"), 4)
            self.assertEqual(report["workers"], workers)
        for cpus in (1, 2, 3, 8):
            with self.subTest(cpus=cpus), self.assertRaises(RuntimeError):
                self.check(log + self.cost, cpus)

    def test_mismatched_time_identity_topology_or_surface_fails(self):
        for bad in ("window=9", "sequence=41", "frame_us=4", "submitted_us=18", "start_us=9",
                    "copied_us=18", "painted_us=11", "workers=0", "workers=2", "items=0",
                    "items=18446744073709551616", "width=1919", "height=720", "copies=1", "copies=5",
                    "copy_pixels=25600", "pixels=25600", "regions=1", "regions=13"):
            part = next(w for w in self.cost.split() if w.startswith(bad.split("=")[0] + "="))
            with self.subTest(record=bad), self.assertRaises(RuntimeError):
                self.check(self.base + self.cost.replace(" " + part, " " + bad))
        for log in (self.base, self.cost + self.base, self.base + self.cost * 2,
                    self.base.replace("async AP", "fallback") + self.cost, self.base + self.cost + "win-raster:\n"):
            with self.subTest(record=log), self.assertRaises(RuntimeError):
                self.check(log)

    def test_corrupt_partial_or_out_of_bounds_regions_fail(self):
        for area in ("1920,0,1,1", "0,1080,1,1", "0,0,0,1", "0,0,1,0", "-1,0,1,1", "0,1,1",
                     "0,0,1.0,1", "0,0,1,1,0", "0,0,1,2", "0,0,1,1 trailing"):
            with self.subTest(area=area), self.assertRaises(RuntimeError):
                self.check(self.base + self.cost.replace(" area=0,0,1,1", " area=" + area))


if __name__ == "__main__":
    unittest.main()
