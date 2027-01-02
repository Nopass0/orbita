"""Offline contracts for the two original desktop owners and the host USB trace."""
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest

import desktop_usb as disk
import desktop_usb_reads as proof


TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
WINDOW = "desktop: native window opened wayland pid=2 mount_ms=23\n"
ROW = (f"usb-open: pid=2 kind=2 system_bytes={TRIAL['reuse'].SYSTEM} transfer_us=0 reader_us=20"
       " archive_us=110 system_us=2 job_us=1 queue_us=0 recheck_us=3 open_us=1 turns=1"
       " active_us=1 gap_us=0 snapshot_us=1 accepted_us=139 frame=1 handoff_us=6 submitted_us=145\n")


def arguments(app, mode, **changes):
    options = dict(app=app, verified_reads=mode, resources=True, retain_resources=True,
                   paired_efi=None, resource_pair=False, cpu_accelerator="kvm", widget=False,
                   widget_map=False, widget_file=False, first_run=False, jitless=False,
                   offline_page=False, crashpad_root=app == "yandex", origin_root=app == "discord-client")
    return SimpleNamespace(**(options | changes))


class VerifiedReads(unittest.TestCase):
    def test_only_one_offline_owner_can_be_measured(self):
        required = TRIAL["page_requirements"]
        for app in ("yandex", "discord-client"):
            for mode in ("control", "wide"):
                self.assertIsNone(required(arguments(app, mode)))
                for change in (dict(resources=False), dict(retain_resources=False), dict(paired_efi=True),
                               dict(resource_pair=True), dict(cpu_accelerator="tcg"),
                               dict(origin_root=False, crashpad_root=False)):
                    self.assertIn("--verified-reads", required(arguments(app, mode, **change)))
        self.assertIn("--verified-reads", required(arguments("discord", "wide")))

    def test_missing_window_has_no_duration_and_cannot_borrow_a_receipt(self):
        read = TRIAL["verified_start"]
        self.assertIsNone(read("", "", dict(pid=2)))
        self.assertIsNone(read("", "", {}))
        with self.assertRaises(ValueError):
            read("", WINDOW + ROW, dict(pid=2))
        job = dict(pid=2, mount_ms=23)
        self.assertEqual(read("", WINDOW + ROW, job)["active_us"], 1)
        for invalid in (WINDOW, ROW + WINDOW, WINDOW + ROW + ROW, WINDOW + ROW[:-1],
                        WINDOW + ROW.replace("pid=2", "pid=3"), WINDOW + ROW.replace("kind=2", "kind=1"),
                        WINDOW + ROW.replace("active_us=1", "active_us=2")):
            with self.assertRaises(ValueError):
                read("", invalid, job)

    def test_only_whole_reads_inside_an_owner_before_the_observed_window_count(self):
        layout = dict(first_data_lba=4000, sectors_per_cluster=8, a=[10, 41], b=[42, 73])

        def row(lba, count):
            return f"scsi_disk_dma_command_READ Read (sector {lba}, count {count})\n".encode("ascii")

        before = row(4064, 256) + row(4320, 128) + row(4065, 256)
        data = before + row(4320, 256)
        counts = proof.summarize(data, len(before), layout, ("a", "b"), disk.SECTORS, 896*512, widths=True)
        self.assertTrue(counts["matches_device_bytes"])
        self.assertEqual([f["commands_128k"] for f in counts["files"]], [1, 0])
        self.assertEqual(counts["other"]["commands_128k"], 1)
        timeout = proof.summarize(data, None, layout, ("a", "b"), disk.SECTORS, 896*512, widths=True)
        self.assertEqual([f["commands_128k"] for f in timeout["files"]], [1, 1])
        self.assertFalse(timeout["window_observed"])
