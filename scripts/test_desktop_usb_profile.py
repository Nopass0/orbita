"""Offline contract tests for the optional USB launch measurements."""
import hashlib
import json
from pathlib import Path, PurePosixPath
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_profile as profile
import frame_timing as ft
import test_qemu_desktop_small as small
import test_qemu_desktop_usb as large


SMALL = ("usb-open: pid=2 kind=0 system_bytes=2345560 transfer_us=2 reader_us=4 archive_us=0 system_us=5"
         " job_us=7 queue_us=11 recheck_us=13 open_us=17 turns=2 active_us=11 gap_us=42"
         " snapshot_us=3 accepted_us=115 frame=3 handoff_us=6 submitted_us=121\n")
BIG = ("usb-open: pid=2 kind=1 system_bytes=51363840 transfer_us=0 reader_us=20 archive_us=110 system_us=2"
       " job_us=1 queue_us=0 recheck_us=3 open_us=1 turns=1 active_us=1 gap_us=0"
       " snapshot_us=1 accepted_us=139 frame=1 handoff_us=6 submitted_us=145\n")


class Startup(unittest.TestCase):
    def test_invalid_or_misplaced_records_never_admitted(self):
        prefix = small.BOOT + small.OPEN

        def read(log, before=small.BOOT, final=None, expected=True):
            return profile.read(before, log, 2, 0, 2345560, expected=expected, final=final)

        valid = prefix + SMALL
        self.assertEqual(read(valid)["frame"], 3)
        self.assertIsNone(read(prefix, expected=False))
        for broken in (prefix, valid[:-1], valid + SMALL, small.BOOT + SMALL + small.OPEN,
                       valid.replace("open_us=17", "open_us=017"),
                       valid.replace("pid=2 kind", "pid=3 kind"),
                       valid.replace("turns=2", "turns=0"), valid.replace("frame=3", "frame=0"),
                       valid.replace("archive_us=0", "archive_us=2").replace("transfer_us=2", "transfer_us=0"),
                       valid.replace("transfer_us=2", "transfer_us=0"),
                       valid.replace("submitted_us=121", "submitted_us=122"),
                       valid.replace("snapshot_us=3", "snapshot_us=0"),
                       valid.replace("active_us=11", "active_us=10"),
                       valid.replace("system_bytes=2345560", "system_bytes=2345561"),
                       valid.replace("turns=2", "turns=18446744073709551616"),
                       valid.replace("gap_us=42", "unexpected=42"), prefix + BIG):
            with self.assertRaises(ValueError):
                read(broken)
        for options in [dict(final=valid + SMALL), dict(final=prefix),
                        dict(before=valid), dict(expected=False)]:
            with self.assertRaises(ValueError):
                read(valid, **options)
        for key, invalid in (("turns", True), ("pid", 2.0), ("gap_us", -1), ("user_text", 1)):
            with self.assertRaises(ValueError):
                profile.check({**read(valid), key: invalid}, 2, 0, 2345560)

    def test_compact_client_checks_motion_and_owner_before_returning_guest_times(self):
        api = small.API
        exercise = api["exercise"]
        self.assertEqual(sum(pin[0] for _, _, _, pin, _ in small.USB["FILES"]["COMPONENTS"]), 2345560)
        for name in api["NAMES"]:
            with self.subTest(name=name), TemporaryDirectory() as temp:
                root = Path(temp)
                serial = root / "serial.log"
                serial.write_text(small.BOOT)
                running = small.BOOT + small.OPEN + SMALL

                def press(*args):
                    serial.write_text(running)
                    return 1, 2

                def escape(command, **args):
                    self.assertEqual(command, "send-key")
                    self.assertEqual(args, {"keys": [dict(type="qcode", data="esc")], "hold-time": 55})
                    serial.write_text(running + small.EXIT)

                path = PurePosixPath("/programs") / name
                pins = {str(path): api["PROGRAM"], small.BUILD["LOADER"]: (3, "efi")}
                def select(qmp, serial, key, capture, **kwargs):
                    capture("selected")
                    return small.BOOT, (1214, 701)

                restored = Mock(return_value=True)
                sharp = small.frame(12, 930, 553)
                dim = bytes(sharp[2]).translate(bytes(int(c*.84) for c in range(256)))
                capture = Mock(side_effect=["files", ((1920, 1080, dim), ft.Sample(15, 20)),
                                            (sharp, ft.Sample(40, 60)), "stable", "moving",
                                            ("closed", ft.Sample(95, 105))])
                actions = Mock(return_value=(None, None, capture, None))
                qmp = Mock()
                qmp.call.side_effect = escape
                with patch.dict(exercise.__globals__, actions=actions, print=Mock(),
                                time=Mock(monotonic=Mock(return_value=1), monotonic_ns=Mock(side_effect=[10, 70, 90])),
                                window=Mock(side_effect=[None, (930, 553), (930, 551)]),
                                restored=restored, motion=Mock(return_value=.85)), \
                        patch.dict(small.USB, press_run=press, select=select), \
                        patch.dict(small.DISK, media_stats=Mock(side_effect=[(0, 0), (32768, 4), (32768, 4)])), \
                        patch.dict(small.BUILD, readback=lambda _, key: pins[key], require_archive_only=Mock()):
                    exercise(qmp, root, root, None, path=path, pins=pins, usb_profile=True)
                self.assertEqual(qmp.call.call_count, 1)
                restored.assert_called_once_with("files", "closed", (930, 551))
                report = json.loads((root / "results.json").read_text())
                self.assertFalse(report["system_archive"])
                self.assertEqual(report["guest_start"]["submitted_us"], 121)
                self.assertEqual(report["guest_start"]["accepted_us"], 115)
                # No ordering can be inferred across guest microseconds and host nanoseconds.
                self.assertEqual(report["host_observed_ns"]["press_to_first_frame"], 59)
                self.assertEqual(report["opening"]["press"]["upper_ns"], 19)
                self.assertEqual(report["opening"]["release"]["upper_ns"], 18)
                self.assertEqual(report["opening"]["strict_lag_ns"], 40)
                self.assertEqual(small.gui_fixture.gui["read_ppm"](root / "small-opening.ppm")[2], dim)
                event = report["host_frame_bounds"]["events"]["release_to_first_frame"]
                self.assertEqual(event, dict(lower_ns=13, previous_end_ns=18, accepted_start_ns=38, upper_ns=58))

    def test_full_archive_requires_correct_policy_and_host_evidence(self):
        api = large.API
        before = large.BOOT
        after = before + large.OPEN + BIG
        size = api["CLIENT"]["SYSTEM"][0] + 512
        for run, full, expected in [(True, False, True), (False, True, True), (True, True, False)]:
            with self.assertRaises(ValueError):
                api["result"](before, after, .4, size, run_button=run, full_system=full, usb_profile=expected)
        compare = api["compare"]
        with TemporaryDirectory() as temp, patch.dict(compare.__globals__, review_frames=Mock()) as host:
            root = Path(temp)
            for policy in ("base", "usb-profile"):
                (root / policy).write_bytes(policy.encode())
                for rank in api["RANKS"]:
                    folder = root / f"{rank}-{policy}"
                    folder.mkdir()
                    enabled = policy == "usb-profile"
                    row = api["result"](before, after if enabled else before + large.OPEN, .4, size,
                                        run_button=True, full_system=True, usb_profile=enabled)
                    row.update(sample=folder.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               host_observed_ns=api["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    path = folder / "results.json"
                    path.write_text(json.dumps(row))
            args = root, "usb-profile", root / "base", root / "usb-profile"
            summary = compare(*args, run_button=True, full_system=True)
            self.assertEqual(host["review_frames"].call_count, 6)
            self.assertEqual(summary["guest_median_us"]["archive_us"], 110)
            self.assertEqual(summary["paired_median_ns"]["press_to_welcome"], 0)
            self.assertEqual(len(summary["guest_starts"]), 3)
            self.assertEqual(summary["device_reads_after_selection_bytes"]["base"], [size]*3)
            for invalid in ({"guest_start": None}, {"pid": 1},
                            {"guest_start": {**row["guest_start"], "active_us": 12}},
                            {"guest_start": {**row["guest_start"], "kind": 0}}):
                path.write_text(json.dumps({**row, **invalid}))
                with self.assertRaises(ValueError):
                    compare(*args, run_button=True, full_system=True)
            path.write_text(json.dumps(row))
            path = root / "first-base" / "results.json"
            other = json.loads(path.read_text())
            other["guest_start"] = row["guest_start"]
            path.write_text(json.dumps(other))
            with self.assertRaises(ValueError):
                compare(*args, run_button=True, full_system=True)
