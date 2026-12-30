"""Validate attribution, coverage and offline scheduling without a network."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import desktop_tool_reads as probe
from test_desktop_usb_reads import row

LAYOUT = {"first_data_lba": 4000, "sectors_per_cluster": 8,
          probe.MAIN: [2, 99], probe.HELPER: [100, 2462]}
BASE = 4000 + 98*8


def sample(arm, *, offset=256, small=False):
    expected = (row(BASE + offset, 256) if arm == "paired" and not small
                else row(BASE + offset, 128) + row(BASE + offset + 128, 128))
    before = row(4000, 8) + row(BASE + 1, 7) + expected
    after = row(BASE + offset + 256, 256)
    size = (8 + 7 + 256 + 256)*512
    counts = probe.ranges(before+after, len(before), LAYOUT, probe.desktop_usb.SECTORS, size)
    digest = ("a" if arm == "control" else "b") * 64
    return dict(app="discord", arm=arm, job={"mount_ms": 137}, network=False, disk_writes=0,
                vendor_sha256=probe.tool.release.PROGRAMS["discord"][0],
                interaction_confirmed=True, result="installer_cancel_observed",
                usb_reads=counts, device_bytes=size, operations=5, window_log_ns=451,
                setup={"paused": {"upper_ns": 890}},
                media={**probe.COMMON, probe.LOADER: (42000000, digest)})


def boots():
    return [sample(arm) for arm in probe.ORDER]


class Reads(unittest.TestCase):
    def test_only_exact_whole_helper_commands_before_the_window_count(self):
        runs = boots()
        result = probe.compare(runs)
        self.assertTrue(result["paired_128k_confirmed"])
        for pair in result["pairs"]:
            self.assertEqual(pair["wide_offset_bytes"], [128 << 10])
            self.assertEqual(pair["matched_offset_bytes"], [128 << 10])
            self.assertTrue(pair["same_sectors"])
            self.assertTrue(pair["same_split_order"])
            self.assertEqual((pair["added_sector_bytes"], pair["missing_sector_bytes"]), (0, 0))
            self.assertEqual(pair["paired_minus_control"]["helper_scsi_commands"], -1)
            self.assertEqual(pair["paired_minus_control"]["helper_unique_sector_bytes"], 0)
        self.assertNotIn("scsi_disk_dma_command_READ", json.dumps(result))

    def test_incomplete_coverage_or_missing_command_keeps_negative_evidence(self):
        runs = boots()
        runs[1] = sample("paired", small=True)
        self.assertFalse(probe.compare(runs)["paired_128k_confirmed"])
        runs[1] = sample("paired", offset=264)
        report = probe.compare(runs)
        self.assertFalse(report["paired_128k_confirmed"])
        self.assertFalse(report["pairs"][0]["same_sectors"])
        self.assertEqual(report["pairs"][0]["matched_offset_bytes"], [])
        self.assertEqual(report["pairs"][0]["added_sector_bytes"], 8 * 512)
        self.assertEqual(report["pairs"][0]["missing_sector_bytes"], 8 * 512)

    def test_order_and_coverage_are_independent_of_full_pair_matches(self):
        runs = boots()
        trace = runs[0]["usb_reads"]["helper_sector_ranges"]
        trace[0], trace[1] = trace[1], trace[0]
        pair = probe.compare(runs)["pairs"][0]
        self.assertTrue(pair["same_sectors"])
        self.assertFalse(pair["same_split_order"])
        trace[1][0] += 8
        result = probe.compare(runs)
        pair = result["pairs"][0]
        self.assertEqual(pair["wide_offset_bytes"], pair["matched_offset_bytes"])
        self.assertFalse(pair["same_sectors"])
        self.assertFalse(result["paired_128k_confirmed"])

    def test_invalid_geometry_partial_commands_and_unmatched_device_counters(self):
        for data in (row(BASE-1, 2), row(BASE+1, 256), row(BASE, 257), row(BASE, 1)*2049,
                     row(BASE + 18648, 256), row(BASE, 256)[:-1]):
            count = sum(int(m[2]) for line in data.splitlines(keepends=True) if (m := probe.proof.READ.fullmatch(line)))
            with self.assertRaises(ValueError):
                probe.ranges(data, len(data), LAYOUT, probe.desktop_usb.SECTORS, count*512)
        data = row(BASE, 256)
        for bound, total in ((None, 131072), (len(data), 512), (0, 131072)):
            with self.assertRaises(ValueError):
                probe.ranges(data, bound, LAYOUT, probe.desktop_usb.SECTORS, total)

    def test_mismatched_loader_placement_launch_or_owner_fails(self):
        rows = boots()
        for change in ({"network": True}, {"disk_writes": 1}, {"arm": "control"},
                       {"interaction_confirmed": False}, {"app": "other"},
                       {"media": rows[0]["media"]}, {"media": rows[1]["media"] | {probe.HELPER: (1, "2")}}):
            with self.assertRaises(ValueError):
                probe.compare([rows[0], rows[1] | change, *rows[2:]])
        changed = deepcopy(rows)
        changed[5]["usb_reads"]["files"][1]["lba"] += 8
        with self.assertRaises(ValueError):
            probe.compare(changed)
        with self.assertRaises(ValueError):
            probe.compare(rows[:-1])

    def test_six_dedicated_offline_guests_and_fixed_first_experimental_recording(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "proof"
            for name in ("base", "candidate"):
                (root / name).write_text(name)
            args = ["desktop_tool_reads.py", "--out", str(out), "--control-efi", str(root / "base"),
                    "--cpu-accelerator", "kvm", "--efi", str(root / "candidate"), "--updater-root", tmp]
            order = []

            def run(opts, exercise, **flags):
                self.assertEqual(flags, dict(network=False, cpus=1, memory_mib=3072, usb_boot=True, usb_read_proof=True))
                self.assertIs(exercise.keywords["tool_trace"], probe.Trace)
                self.assertEqual(opts.pkg.keywords["first"], tuple(probe.COMMON))
                self.assertEqual(opts.out == out, len(order) == 1)
                order.append("paired" if opts.efi.name == "candidate" else "control")
                opts.out.mkdir()
                (opts.out / "results.json").write_text(json.dumps(sample(order[-1])))

            with patch.object(sys, "argv", args), patch.object(probe.gui_fixture, "run", run), patch("builtins.print"):
                probe.main()
            self.assertEqual(tuple(order), probe.ORDER)
            summary = json.loads((out / "comparison.json").read_text())
            self.assertTrue(summary["result"]["paired_128k_confirmed"])
