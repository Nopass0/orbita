"""The counter trial shares both the system bytes and their offsets with its control."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import tomllib
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_usb_index as check
import desktop_usb_index_reads as probe
import desktop_usb_pairs as cases
import test_desktop_usb_index as previous
from test_qemu_desktop_usb import API, BOOT, OPEN


CLIENT = API["CLIENT"]
BUILD = API["BUILD"]
CONTROL, TRIAL = cases.ARCHIVE_TRIALS
LOAD, WINDOW = OPEN.splitlines(keepends=True)
# Same sequence as the Rust overlap test. The wait ticks are synthetic.
MARK = ("usb-index: pid=2 sectors=96 promoted=1,12288 linker=1,8192,2,0,0,3 header=2,1472,4,2,0,7 "
        "whole=1,12288,3,2,1,8 mapping=1,4096,1,1,1,3 partial=1,1,1,1,0,6 data=1,2,1,1,0,2\r\n")
AFTER = BOOT + LOAD + MARK + WINDOW
READS = CLIENT["INDEX"][0] + 96 * 512


def launch():
    return API["result"](BOOT, AFTER, .3, READS, run_button=True, archive_probe=True)["guest_index_reads"]


class Reads(unittest.TestCase):
    def test_counters_are_explicit_and_both_kernels_use_the_same_index(self):
        root = Path(__file__).resolve().parents[1]
        kernel, abi = [tomllib.loads((root / "crates" / name / "Cargo.toml").read_text())["features"]
                       for name in ("orbita-kernel", "orbita-linux-abi")]
        flag = "desktop-usb-index-reads"
        self.assertEqual(kernel[flag], ["desktop-usb-index", "orbita-linux-abi/source-index-reads"])
        self.assertEqual(abi["source-index-reads"], ["source-desktop-index"])
        self.assertFalse(any(flag in flags for flags in kernel.values()))
        self.assertFalse(any("source-index-reads" in flags for flags in abi.values()))
        self.assertEqual(cases.fields(TRIAL),
                         (TRIAL, CONTROL, cases.FAST + ",desktop-usb-index", flag, "--index-reads-pair", "-", "1"))
        for name in (*API["POLICIES"], None):
            for full in False, True:
                self.assertEqual(cases.valid_sample(name, {"--index-reads-pair"}, full=full, run=True, profile=False),
                                 not full and name in (CONTROL, TRIAL))

    def test_both_images_place_the_archive_program_and_index_before_the_efi(self):
        trial = API["boot_trial"]
        files = {BUILD["LOADER"]: dict(sha256="a"*64)}
        for target, pin in (("LIBRARIES", "SYSTEM"), ("MAIN", "PROGRAM"), ("DIRECTORY", "INDEX")):
            files[CLIENT[target]] = dict(zip(("bytes", "sha256"), CLIENT[pin], strict=True))
        for name in CONTROL, TRIAL:
            args = SimpleNamespace(efi=1, system=2, index=3, program=4, index_reads_pair=True,
                                   sample="third-" + name, run_button=True)
            build = Mock(return_value=dict(files=files))
            with patch.dict(BUILD, build=build), patch.dict(trial.__globals__, exercise=Mock()) as env:
                run = trial(args)
                args.pkg(0)
                build.assert_called_once_with(0, 1, 2, 3, [4],
                                              first=(CLIENT["LIBRARIES"], CLIENT["MAIN"], CLIENT["DIRECTORY"]))
                run(5, 6, 7, 8)
                env["exercise"].assert_called_once_with(
                    5, 6, 7, 8, sample=(args.sample, "a"*64), run_button=True, full_system=False,
                    usb_pair=True, check_cpus=1, shared_index=True)

    def test_overlap_is_not_an_estimate_of_saved_device_wait(self):
        row = launch()
        self.assertEqual(row["mapping"]["from_header"], 1)
        self.assertEqual(row["whole"]["from_header"], 1)
        self.assertEqual(probe.totals(row), dict(requests=7, logical_bytes=26051, verified_page_bytes=49152,
                                                 unique_page_bytes=20480, repeated_page_bytes=28672,
                                                 first_reuse_after_header_bytes=8192, metadata_sectors=0, wait_ns=29))
        measured = [{**row, "sectors": n} for n in (96, 112, 104)]
        self.assertEqual(probe.summary(measured)["median"]["metadata_sectors"], 8)
        with self.assertRaises(ValueError):
            probe.summary(measured[:2])

    def test_the_one_numeric_line_must_be_between_load_and_window(self):
        result = API["result"]
        for early, late in [(BOOT + MARK, OPEN), (BOOT, OPEN), (BOOT, MARK + OPEN), (BOOT, OPEN + MARK),
                            (BOOT, LOAD + MARK * 2 + WINDOW), (BOOT, LOAD + "x" + MARK + WINDOW),
                            (BOOT, LOAD + MARK.strip() + WINDOW)]:
            with self.subTest(late=late), self.assertRaises(ValueError):
                result(early, early + late, .3, READS, run_button=True, archive_probe=True)
        for flags in (dict(), dict(run_button=True), dict(archive_probe=True),
                      dict(run_button=True, full_system=True, archive_probe=True)):
            with self.assertRaises(ValueError):
                result(BOOT, AFTER, .3, READS, **flags)
        for before, after in [("pid=2", "pid=1"), ("sectors=96", "sectors=096"), ("header=", "headers="),
                              ("\r\n", " extra=2\r\n"), ("8192", "18446744073709551616"), ("1472", "-1")]:
            with self.assertRaises(ValueError):
                result(BOOT, BOOT + LOAD + MARK.replace(before, after) + WINDOW, .3, READS,
                       run_button=True, archive_probe=True)

    def test_persisted_counters_are_checked_against_each_other_and_the_device(self):
        row = launch()
        for change in [
            dict(sectors=95), dict(sectors=97), dict(sectors=True), dict(pid=True), dict(filenames=[]),
            dict(promoted=5), dict(promoted_bytes=20000), dict(promoted=0),
            dict(linker=dict(row["linker"], repeated=1)), dict(header=dict(row["header"], from_header=1)),
            dict(header=dict(row["header"], bytes=1471)), dict(data=dict(row["data"], pages=10)),
            dict(whole=dict(row["whole"], from_header=2)), dict(mapping=dict(row["mapping"], repeated=0)),
            dict(partial=dict(row["partial"], wait_ns=1 << 64)), dict(data=None),
        ]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                probe.check({**row, **change}, 2, READS, CLIENT)
        with self.assertRaises(ValueError):
            probe.check(row, 2, READS - 512, CLIENT)
        with self.assertRaises(ValueError):
            probe.check(row, 2, READS, dict(CLIENT, SYSTEM=(4096, "")))


class Comparison(unittest.TestCase):
    def setUp(self):
        previous.Summary.setUp(self)
        self.args = self.root, TRIAL, self.root / CONTROL, self.root / TRIAL
        (self.root / TRIAL).write_bytes(TRIAL.encode())
        start = self.layout["program"][1] + 1
        self.layout["index"] = [start, start + (CLIENT["INDEX"][0] - 1) // 4096]
        for rank in API["RANKS"]:
            path = self.root / f"{rank}-{CONTROL}" / "results.json"
            data = json.loads(path.read_text())
            data.update(common_fat=self.layout)
            path.write_text(json.dumps(data))
            folder = self.root / f"{rank}-{TRIAL}"
            folder.mkdir()
            data.update(sample=folder.name, efi_sha256=sha256(TRIAL.encode()).hexdigest(), guest_index_reads=launch())
            (folder / "results.json").write_text(json.dumps(data))

    def test_identical_indexed_systems_and_no_probe_in_control(self):
        report = self.compare(*self.args, **self.options)
        self.assertEqual(report["system_index_by_policy"], {CONTROL: True, TRIAL: True})
        self.assertEqual(report["system_files"][CONTROL], check.metadata(CLIENT, True))
        self.assertEqual(report["system_files"][CONTROL], report["system_files"][TRIAL])
        self.assertEqual(report["index_reads"]["samples"], [launch()] * 3)
        self.assertEqual(report["device_pair"]["paired_median"], dict(bytes=0, operations=0))
        for name in CONTROL, TRIAL:
            path = self.root / f"second-{name}" / "results.json"
            data = json.loads(path.read_text())
            broken = deepcopy(self.layout)
            broken["index"][0] += 1
            changes = [dict(common_fat=broken), dict(system_index=False), dict(guest_index_reads=None)]
            if name == CONTROL:
                changes.append(dict(guest_index_reads=launch()))
            else:
                changes.append(dict(guest_index_reads=dict(launch(), pid=3)))
            for change in changes:
                path.write_text(json.dumps({**data, **change}))
                with self.assertRaises(ValueError):
                    self.compare(*self.args, **self.options)
            path.write_text(json.dumps(data))
