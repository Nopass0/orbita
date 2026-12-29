"""Browser page reuse tests use inert pixels and numeric receipts. No network or guest."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import json
import os
import subprocess
import unittest
from unittest.mock import patch

import desktop_reuse as reuse
import desktop_reuse_pair as paired
from frame_timing import Sample
from test_desktop_release import LOAD, WINDOW
from test_desktop_usb_profile import BIG
from test_desktop_browser import page


BEFORE = "desktop ready\n"
OPEN = BIG.replace("kind=1 system_bytes=51363840", f"kind=2 system_bytes={reuse.SYSTEM}")
PREFIX = BEFORE + LOAD + WINDOW + OPEN
STATS = ("usb-reuse: pid=2 root_exec=0 child_exec=1 root_rx=89 root_ro=55 child_rx=34 child_ro=21"
         " root_rx_shared=0 root_ro_shared=0 child_rx_shared=0 child_ro_shared=0\n")


def fixture(arm, *, resources=False):
    report = dict(app="yandex", network=False, disk_writes=0, private_executable=True, entry_only=False,
                  vendor_sha256=reuse.release.PROGRAMS["yandex"][0], hold_ns=10, window_log_ns=55,
                  screenshots_ns=[41, 75, 91], device_bytes=8192, operations=3,
                  job=dict(pid=2, mapping_ms=0, mount_ms=1))
    media = {name: list(reuse.PINNED.get(name, (length, "d"*64)))
             for name, (_, length) in reuse.COMMON.items()}
    media[reuse.LOADER] = [42000, ("a" if arm == "control" else "b")*64]
    report["media"] = media
    layout = dict(first_data_lba=3872, sectors_per_cluster=8)
    start = 10
    for name, (_, length) in reuse.COMMON.items():
        end = start + (length-1)//4096
        layout[name] = [start, end]
        start = end+1
    dialog = reuse.Dialog(arm, 100, 110)
    if resources:
        report["resource_counts"] = dict(pid=2, opened=1, used=1, opens=3, read=0, mapped=24576,
                                         first=1, first_bytes=8192, repeat=2, repeat_bytes=16384,
                                         partial=0, partial_bytes=0, first_io=4096,
                                         repeat_io=8192 if arm == "control" else 0)
    receipt = STATS if arm == "control" and not resources else STATS.replace("child_rx_shared=0", "child_rx_shared=8")
    with patch.object(reuse.desktop_browser, "choices", side_effect=[None, (True, True), (True, True)]):
        for begin, finish in ((124, 141), (160, 175), (180, 191)):
            dialog.observe(report["job"], None, Sample(begin, finish))
    with patch.object(reuse.placement, "allocation_for", return_value=layout):
        dialog.finish(report, BEFORE, PREFIX+receipt, None, resource_pair=resources)
    return report


class Counters(unittest.TestCase):
    def test_only_indexed_two_volume_owners_and_canonical_rows(self):
        valid = PREFIX+STATS
        opened, counts = reuse.read(BEFORE, valid, 2, "control")
        self.assertEqual((opened["kind"], opened["system_bytes"]), (2, 65_054_720))
        self.assertEqual(counts["child_exec"], 1)
        cases = [
            PREFIX, valid+STATS, valid[:-1], valid.replace(STATS, "."+STATS),
            valid.replace("pid=2 root", "pid=3 root"), valid.replace("kind=2", "kind=1"),
            valid.replace("archive_us=110", "archive_us=0").replace("transfer_us=0", "transfer_us=110"),
            valid.replace("65054720", "51363840"), valid.replace("child_rx=34", "child_rx=-34"),
            valid.replace("child_ro=21", "child_ro=021"), valid.replace("root_rx=89", "root_rx=0"),
            valid.replace("child_exec=1", f"child_exec={1<<64}"), valid.replace("root_ro=", "x="),
            valid.replace("root_rx_shared=0", "root_rx_shared=2"), valid.replace("child_rx=34", "child_rx=٣٤"),
            BEFORE + LOAD + WINDOW + STATS + OPEN, STATS+PREFIX, valid[:-1]+" raw\n",
        ]
        for data in cases:
            with self.subTest(data=data[-160:]), self.assertRaises(ValueError):
                reuse.read(BEFORE, data, 2, "control")
        for row in ({**counts, "pid": True}, {**counts, "root_exec": 1.0}, {**counts, "text": 0}):
            with self.assertRaises(ValueError):
                reuse.check(row, 2, "shared")

    def test_matching_frames_must_be_new_consecutive_and_after_release(self):
        trace = reuse.Dialog("shared", 100, 110)
        job = {"mount_ms": 6}
        shot = page()
        with self.assertRaises(ValueError):
            trace.observe(job, shot, Sample(109, 121))
        self.assertFalse(trace.observe(job, shot, Sample(120, 123)))
        self.assertFalse(trace.observe(job, page(statistics=False), Sample(125, 129)))
        self.assertFalse(trace.observe(job, shot, Sample(130, 135)))
        with self.assertRaises(ValueError):
            trace.observe(job, shot, Sample(134, 136))
        self.assertTrue(trace.observe(job, shot, Sample(136, 138)))
        self.assertEqual(trace.first, Sample(130, 135))
        with self.assertRaises(ValueError):
            trace.observe(job, shot, Sample(139, 140))
        for invalid in (dict(exit=0), dict(failure={})):
            with self.assertRaises(ValueError):
                reuse.Dialog("shared", 100, 110).observe(invalid, shot, Sample(113, 115))

    def test_three_pairs_report_regressions_and_zero_hits(self):
        runs = [fixture(name) for name in reuse.ORDER]
        runs[1]["device_bytes"] += 1024
        runs[2]["device_bytes"] -= 512
        runs[5]["reuse"]["child_rx_shared"] = 0
        result = paired.summarize(runs)
        self.assertEqual([p["device_bytes"] for p in result["shared_minus_control"]], [1024, -512, 0])
        self.assertEqual([p["shared_pages"] for p in result["shared_minus_control"]], [8, 8, 0])
        self.assertEqual(result["medians"]["shared"]["dialog_release_ns"], 65)
        self.assertEqual(result["samples"][3]["lower_press_ns"], 24)

    def test_mismatched_geometry_files_timeline_and_labels_fail(self):
        runs = [fixture(name) for name in reuse.ORDER]
        with self.assertRaises(ValueError):
            paired.summarize(runs[:-1])
        for path, bad in [
                (("arm",), "shared"), (("job", "pid"), 3), (("network",), True), (("disk_writes",), False),
                (("guest_start", "kind"), 1), (("reuse", "child_rx_shared"), 1), (("screenshots_ns", 0), 42),
                (("host_observed_ns", "dialog"), 76), (("confirmed_ns",), 90), (("hold_ns",), 70),
                (("common_fat", reuse.OWNER, 0), 100), (("media", reuse.HELPER, 1), "e"*64),
                (("media", reuse.OWNER, 0), 1), (("media", reuse.LOADER, 1), "b"*64),
                (("media", reuse.OWNER+".files/icudtl.dat", 1), "3"*64)]:
            edited = deepcopy(runs)
            obj = edited[0]
            for elem in path[:-1]:
                obj = obj[elem]
            obj[path[-1]] = bad
            with self.subTest(field=path), self.assertRaises(ValueError):
                paired.summarize(edited)
        for row in runs:
            row["media"][reuse.LOADER][1] = "7"*64
        with self.assertRaises(ValueError):
            paired.summarize(runs)

    def test_each_qemu_process_checks_kvm_before_exec_with_clean_stdout(self):
        source = Path(__file__).with_name("qemu-ci-kvm.sh")
        self.assertTrue(os.access(source, os.X_OK))
        with TemporaryDirectory(prefix="hosted runner ") as tmp:
            base = Path(tmp)
            script, fake = base / source.name, base / "qemu"
            script.write_text(source.read_text().replace("/usr/bin/qemu-system-x86_64", f'"{fake}"'))
            check = base / "qemu-ci-cpu.sh"
            check.write_text('echo "$1" >> checked\necho kvm\n')
            fake.write_text('#!/bin/sh\nprintf "%s\\\\n" "$@"\n')
            fake.chmod(0o700)
            command = ["bash", str(script), "-qmp", "stdio", "two words"]
            for i in range(6):
                run = subprocess.run(command, cwd=base, capture_output=True, text=True, check=True)
                self.assertEqual(run.stdout.splitlines(), command[2:])
                self.assertEqual((base/"checked").read_text().splitlines(), ["kvm"]*(i+1))
            check.write_text("echo denied >&2\nexit 12\n")
            run = subprocess.run(command, cwd=base, capture_output=True, text=True)
            self.assertEqual((run.returncode, run.stdout), (12, ""))

    def test_resource_comparison_requires_two_shared_executables_and_no_repeat_source_io(self):
        runs = [fixture(name, resources=True) for name in reuse.ORDER]
        data = paired.summarize(runs, resource_pair=True)
        self.assertTrue(data["same_requests"])
        self.assertEqual(data["experiment"], "resources")
        self.assertEqual([pair["repeat_io"] for pair in data["shared_minus_control"]], [-8192]*3)
        self.assertEqual([row["shared_pages"] for row in data["samples"]], [8]*6)
        with self.assertRaises(ValueError):
            paired.summarize(runs)
        for idx, key, field, value in [
                (0, "reuse", "child_rx_shared", 0), (1, "reuse", "child_rx_shared", 0),
                (0, "resource_counts", "repeat_io", 0), (1, "resource_counts", "repeat_io", 1),
                (0, "resource_counts", "pid", 9), (1, "resource_counts", "first_io", 0),
                (0, "resource_counts", "repeat", True), (1, "resource_counts", "first_bytes", 8191),
                (1, "resource_counts", "unknown", 0)]:
            changed = deepcopy(runs)
            changed[idx][key][field] = value
            with self.assertRaises(ValueError):
                paired.summarize(changed, resource_pair=True)
        runs[3]["resource_counts"]["read"] = 1
        self.assertFalse(paired.summarize(runs, resource_pair=True)["same_requests"])

    def test_runner_uses_fresh_outputs_and_the_first_experiment_movie(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(efi=root/"a", paired_efi=root/"b", out=root/"proof")
            args.efi.write_bytes(b"a")
            args.paired_efi.write_bytes(b"b")
            sequence = []

            def boot(trial, program, *, arm):
                self.assertEqual(trial.efi, args.efi if arm == "control" else args.paired_efi)
                self.assertEqual(trial.out == args.out, len(sequence) == 1)
                trial.out.mkdir()
                sequence.append(arm)
                (trial.out/"results.json").write_text(json.dumps(fixture(arm)))

            with patch("builtins.print"):
                paired.compare(args, None, boot)
            self.assertEqual(tuple(sequence), reuse.ORDER)
            data = json.loads((args.out/"comparison.json").read_text())
            self.assertEqual(data["result"], paired.summarize(data["runs"]))
            with self.assertRaises(ValueError):
                paired.compare(args, None, boot)
