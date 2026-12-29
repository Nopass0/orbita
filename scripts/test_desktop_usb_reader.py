"""Check reader attribution and both cold comparison paths without launching a VM."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_usb_profile as profile
import desktop_usb_reader as reader
import test_desktop_usb_fat as fat
import test_desktop_usb_profile as fixtures
import test_qemu_desktop_small as small
import test_qemu_desktop_usb as large


PROOF = "usb-reader: pid=2 reader_pid=1 tables=3\n"


class PrivateReader(unittest.TestCase):
    def test_requires_a_single_earlier_reader_and_this_client(self):
        running = small.BOOT + small.OPEN + fixtures.SMALL
        guest = profile.read(small.BOOT, running, 2, 0, 2345560, expected=True)
        good = running + PROOF
        proof = reader.read(small.BOOT, good, guest, expected=True, final=good + small.EXIT)
        self.assertEqual(proof, dict(pid=2, reader_pid=1, tables=3))
        self.assertIsNone(reader.read(small.BOOT, running, guest, expected=False))
        for malformed in (running, good[:-1], good + PROOF, good.replace("tables=3", "tables=2"),
                          good.replace("tables=3", "tables=3 anything"), good.replace("reader_pid=1", "reader_pid=2"),
                          good.replace("reader_pid=1", "reader_pid=01"), good.replace("reader_pid=1", "reader_pid=0"),
                          good.replace("reader: pid=2", "reader: pid=3"), PROOF + running,
                          small.BOOT + small.OPEN + PROOF + fixtures.SMALL):
            with self.assertRaises(ValueError):
                reader.read(small.BOOT, malformed, guest, expected=True)
        for before, now, final, enabled in ((PROOF + small.BOOT, PROOF + running, PROOF + running, True),
                                             (small.BOOT, good, good, False), (small.BOOT, running, good, True),
                                             (small.BOOT, good, good + PROOF, True)):
            with self.assertRaises(ValueError):
                reader.read(before, now, guest, expected=enabled, final=final)
        for invalid in (dict(proof, reader_pid=True), dict(proof, pid=1), dict(proof, extra=1), None):
            with self.assertRaises(ValueError):
                reader.check(invalid, guest)

    def test_small_selection_needs_an_exclusive_profiled_boot(self):
        name = reader.SAMPLES[0]
        args = dict(reader_sample=name, program=Path(fat.NAME), system=None, fat_sample=None,
                    cpu_accelerator="kvm", usb_profile=True, out=Path(name))
        for diff in (dict(fat_sample="first-standard"), dict(cpu_accelerator="tcg"),
                     dict(usb_profile=False), dict(program=Path("shm")), dict(out=Path("wrong")),
                     dict(reader_sample="unexpected"), dict(system=Path("desktop.tar"))):
            with self.assertRaises(ValueError):
                small.API["boot_trial"](SimpleNamespace(**{**args, **diff}))

    def test_compact_pair_preserves_device_totals_and_slowdowns(self):
        base = fat.FreshFatTests()
        base.setUp()
        self.addCleanup(base.doCleanups)
        trial = base.root / "trial"
        trial.write_bytes(b"reader")
        self.assertEqual(reader.SAMPLES, ("first-compact-profile", "first-compact-reader",
                                         "second-compact-reader", "second-compact-profile",
                                         "third-compact-profile", "third-compact-reader"))
        guest = profile.read(small.BOOT, small.BOOT + small.OPEN + fixtures.SMALL,
                             2, 0, 2345560, expected=True)
        for sample in reader.SAMPLES:
            row = base.timed_report(sample, frame=305 if sample.endswith("-reader") else 300)
            row["guest_start"] = guest
            if sample.endswith("-reader"):
                row["efi_sha256"] = sha256(trial.read_bytes()).hexdigest()
                row["private_reader"] = dict(pid=2, reader_pid=1, tables=3)
                row["guest_start"] = dict(guest, reader_us=3, accepted_us=114, submitted_us=120)
            folder = base.root / sample
            folder.mkdir()
            file = folder / "results.json"
            file.write_text(json.dumps(row))
        args = base.root, base.efi, trial, base.client, fat.NAME, base.pins[fat.PROGRAM], 2345560
        summary = reader.compact(*args)
        self.assertEqual(summary["guest_us"]["paired_median"]["reader_us"], -1)
        host = summary["host_and_device"]["paired_median"]
        self.assertEqual(host["press_to_first_frame_ns"], 5)
        self.assertEqual(host["device_read_operations_through_first_frame"], 0)
        self.assertEqual(len(summary["private_readers"]), 3)
        frames = summary["host_frame_bounds"]["samples"]
        self.assertEqual(frames["first-compact-reader"]["press_to_first_frame"]["upper_ns"], 305)
        legacy = dict(row)
        del legacy["host_frame_bounds"]
        file.write_text(json.dumps(legacy))
        with self.assertRaisesRegex(ValueError, "cannot pair"):
            reader.compact(*args)
        for changed in (dict(private_reader=None), dict(guest_start=None), dict(efi_sha256=base.pins[fat.LOADER][1]),
                        dict(device_writes=1), dict(exit=139), dict(sample=reader.SAMPLES[0]),
                        dict(fat32={**row["fat32"], "capacity": 42})):
            file.write_text(json.dumps(dict(row, **changed)))
            with self.assertRaises(ValueError):
                reader.compact(*args)

    def test_large_pair_needs_two_matching_profiles_and_login(self):
        api = large.API
        compare = api["compare"]
        size = api["CLIENT"]["SYSTEM"][0] + 512
        self.assertEqual(api["control_policy"]("usb-reader"), "usb-profile")
        before = large.BOOT
        opened = before + large.OPEN + fixtures.BIG
        with TemporaryDirectory() as temp, patch.dict(compare.__globals__, review_frames=Mock()) as host:
            root = Path(temp)
            for policy in ("usb-profile", "usb-reader"):
                active = policy == "usb-reader"
                (root / policy).write_bytes(policy.encode())
                for rank in api["RANKS"]:
                    folder = root / f"{rank}-{policy}"
                    folder.mkdir()
                    report = api["result"](before, opened + (PROOF if active else ""), .4, size,
                                           run_button=True, full_system=True, usb_profile=True, usb_reader=active)
                    report.update(sample=folder.name, efi_sha256=sha256(policy.encode()).hexdigest(),
                                  device_read_operations_after_selection=202 - int(active),
                                  host_observed_ns=api["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    file = folder / "results.json"
                    file.write_text(json.dumps(report))
            args = root, "usb-reader", root / "usb-profile", root / "usb-reader"
            result = compare(*args, run_button=True, full_system=True)
            self.assertEqual(host["review_frames"].call_count, 6)
            self.assertEqual(result["guest_us"]["paired_median"]["reader_us"], 0)
            self.assertEqual(result["device_pair"]["paired_median"]["operations"], -1)
            self.assertEqual(len(result["private_readers"]), 3)
            self.assertEqual(len(result["guest_starts"]["usb-profile"]), 3)
            self.assertEqual(result["paired_median_ns"]["button_release_to_login"], 0)
            for bad in (dict(private_reader=None), dict(guest_start=None), dict(welcome_clicks=0),
                        dict(device_reads_after_selection_bytes=1), dict(guest_work={}), dict(pid=9),
                        dict(device_read_operations_after_selection=None)):
                file.write_text(json.dumps(dict(report, **bad)))
                with self.assertRaises(ValueError):
                    compare(*args, run_button=True, full_system=True)
            for actual, expected in ((opened + PROOF, False), (opened, True)):
                with self.assertRaises(ValueError):
                    api["result"](before, actual, .4, size, run_button=True, full_system=True,
                                  usb_profile=True, usb_reader=expected)
