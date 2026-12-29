"""Offline checks of the pairing protocol, device identity and evidence budget."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

import desktop_usb_fat as fat
import frame_timing as ft
from test_qemu_desktop_small import API, BOOT, EXIT, OPEN


NAME = "weston-simple-shm"
PROGRAM = "/programs/" + NAME
LOADER = "/EFI/BOOT/BOOTX64.EFI"


class FreshFatTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.efi, self.client = self.root / "app.efi", self.root / NAME
        self.efi.write_bytes(b"ordinary")
        self.client.write_bytes(bytes(31328))
        self.pins = {name: (path.stat().st_size, sha256(path.read_bytes()).hexdigest())
                     for name, path in ((LOADER, self.efi), (PROGRAM, self.client))}

    def report(self, sample):
        compact = sample.endswith("-compact")
        size, spc, stride = (66 * 2048, 2, 524) if compact else (448 * 2048, 8, 896)
        clusters = (size - 32 - 2 * stride) // spc
        shape = dict(sectors=size, sectors_per_cluster=spc, capacity=size+4096, clusters=clusters,
                     mirror_bytes=((clusters + 2 + 127) // 128) * 1024)
        volume = shape["mirror_bytes"] + 31744 + 6 * 512
        opened = 210 if compact else 200
        frame = 301 if compact else 300
        clicks = 18 if compact else 22
        return dict(sample=sample, pid=2, program=PROGRAM, program_bytes=31328, fat32=shape,
                    sha256=self.pins[PROGRAM][1], efi_sha256=self.pins[LOADER][1],
                    run_clicks=1, escape_strokes=1, launched_from="files", network=False,
                    system_archive=False, exit=0, changed_fraction=.4, device_writes=0,
                    device_reads_after_selection_bytes=volume, device_read_operations_after_selection=clicks,
                    device_reads_through_first_frame_bytes=volume, device_read_operations_through_first_frame=clicks,
                    host_observed_ns=dict(press_to_window_log=opened, run_hold=180,
                                          press_to_first_frame=frame, release_to_first_frame=frame-180,
                                          escape_to_exit_log=40, escape_to_closed=81))

    def timed_report(self, sample, *, frame=None):
        row = self.report(sample)
        if frame is not None:
            row["host_observed_ns"].update(press_to_first_frame=frame, release_to_first_frame=frame-180)
        previous, hit = ft.Sample(235, 250), ft.Sample(290, row["host_observed_ns"]["press_to_first_frame"])
        ft.add(row, dict(press_to_first_frame=ft.bounds(0, previous, hit),
                         release_to_first_frame=ft.bounds(180, previous, hit),
                         escape_to_closed=ft.bounds(0, None, ft.Sample(74, 81))))
        return row

    def test_rejects_wrong_clock_units_and_inconsistent_screenshot_edges(self):
        sample = "first-compact"
        for field, value in (("clock", "efi"), ("unit", "us"), ("edge", "read_ppm"), ("events", {})):
            report = self.timed_report(sample)
            report["host_frame_bounds"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                fat.measurements(report, sample, self.pins)
        for key, edge, value in (("press_to_first_frame", "lower_ns", 209),
                                 ("press_to_first_frame", "previous_end_ns", 234),
                                 ("press_to_first_frame", "previous_end_ns", 291),
                                 ("release_to_first_frame", "lower_ns", True),
                                 ("release_to_first_frame", "accepted_start_ns", 111),
                                 ("release_to_first_frame", "upper_ns", 121.0),
                                 ("release_to_first_frame", "upper_ns", 121000),
                                 ("escape_to_closed", "lower_ns", 1),
                                 ("escape_to_closed", "accepted_start_ns", 36),
                                 ("escape_to_closed", "accepted_start_ns", 82)):
            report = self.timed_report(sample)
            report["host_frame_bounds"]["events"][key][edge] = value
            with self.subTest(key=key, edge=edge, value=value), self.assertRaises(ValueError):
                fat.measurements(report, sample, self.pins)

    def test_new_pairs_preserve_bounds_and_cannot_include_legacy_measurements(self):
        for sample in fat.SAMPLES:
            folder = self.root / sample
            folder.mkdir()
            path = folder / "results.json"
            path.write_text(json.dumps(self.timed_report(sample)))
        args = self.root, self.efi, self.client, NAME, self.pins[PROGRAM]
        result = fat.summarize(*args)
        block = result["host_frame_bounds"]
        self.assertEqual(block["unit"], "ns")
        self.assertEqual(tuple(block["samples"]), fat.SAMPLES)
        self.assertEqual(block["samples"][sample]["release_to_first_frame"]["upper_ns"], 121)
        path.write_text(json.dumps(self.report(sample)))
        with self.assertRaisesRegex(ValueError, "cannot pair"):
            fat.summarize(*args)

    def test_three_adjacent_pairs_preserve_a_slowdown_and_all_counters(self):
        self.assertEqual(fat.SAMPLES, ("first-standard", "first-compact", "second-compact",
                                       "second-standard", "third-standard", "third-compact"))
        for sample in fat.SAMPLES:
            folder = self.root / sample
            folder.mkdir()
            (folder / "results.json").write_text(json.dumps(self.report(sample)))
        result = fat.summarize(self.root, self.efi, self.client, NAME, self.pins[PROGRAM])
        self.assertEqual(len(result["compact_minus_standard"]), 3)
        delta = result["paired_median"]
        self.assertEqual(delta["press_to_first_frame_ns"], 1)
        self.assertEqual(delta["press_to_window_log_ns"], 10)
        self.assertEqual(delta["device_read_operations_after_selection"], -4)
        self.assertEqual(delta["device_reads_through_first_frame_bytes"], -379904)
        self.efi.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            fat.summarize(self.root, self.efi, self.client, NAME, self.pins[PROGRAM])

    def test_inconsistent_transfers_inputs_and_host_order_fail(self):
        sample = "first-compact"
        for field, value in (("sample", "second-compact"), ("pid", True), ("program", "shm"),
                             ("exit", 1), ("guest_start", {}), ("system_archive", True),
                             ("device_writes", 1), ("network", True),
                             ("device_reads_through_first_frame_bytes", 31744),
                             ("device_read_operations_through_first_frame", 1),
                             ("device_read_operations_after_selection", 17)):
            report = self.report(sample)
            report[field] = value
            with self.assertRaises(ValueError):
                fat.measurements(report, sample, self.pins)
        for section, key in (("fat32", "capacity"), ("fat32", "clusters"), ("fat32", "sectors"),
                             ("fat32", "mirror_bytes"), ("host_observed_ns", "run_hold")):
            report = self.report(sample)
            report[section][key] += 1
            with self.assertRaises(ValueError):
                fat.measurements(report, sample, self.pins)

    def test_same_protected_volume_is_required_before_and_after_the_click(self):
        boot = BOOT.replace("921600", "139264").replace("917504", "135168")
        validate = API["lifecycle"]
        self.assertEqual(validate(boot, boot+OPEN, boot+OPEN+EXIT, sectors=135168), 2)
        with self.assertRaises(ValueError):
            validate(boot, boot+OPEN, boot+OPEN+EXIT)
        with self.assertRaises(ValueError):
            validate(boot, BOOT+OPEN, BOOT+OPEN+EXIT, sectors=135168)
        for change in (dict(program=self.root/"shm"), dict(out=self.root/"first-standard"),
                       dict(cpu_accelerator="tcg"), dict(usb_profile=True), dict(system=self.root/"desktop.tar")):
            settings = dict(program=self.client, out=self.root/"first-compact", system=None,
                            fat_sample="first-compact", usb_profile=False, cpu_accelerator="kvm")
            settings.update(change)
            with self.assertRaisesRegex(ValueError, "FAT comparison"):
                API["boot_trial"](SimpleNamespace(**settings))

    def test_each_boot_gets_an_independent_frame_budget(self):
        frame = bytes.fromhex("89504e470d0a1a0a0000000d494844520000078000000438")
        for name in fat.FRAMES:
            (self.root / f"small-{name}.png").write_bytes(frame)
        fat.check_frames(self.root)
        image = self.root / "small-first.png"
        with image.open("ab") as stream:
            stream.truncate(24_000_000)
        with self.assertRaisesRegex(ValueError, "budget"):
            fat.check_frames(self.root)
        image.write_bytes(frame[:-1])
        with self.assertRaisesRegex(ValueError, "PNG"):
            fat.check_frames(self.root)
        image.unlink()
        with self.assertRaisesRegex(ValueError, "missing"):
            fat.check_frames(self.root)


if __name__ == "__main__":
    unittest.main()
