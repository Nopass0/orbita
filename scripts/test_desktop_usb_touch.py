"""Cold USB first-touch checks, without a guest or client-controlled strings."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_touch as touch
from test_desktop_usb_work import BIG, large, record


TIMING = (BIG.replace("active_us=1", "active_us=8")
          .replace("accepted_us=139", "accepted_us=146")
          .replace("submitted_us=145", "submitted_us=152"))
WORK = record().replace("commands=2 sectors=6 reads=1 bytes=2550",
                        "commands=6 sectors=704 reads=6 bytes=360448")
TOUCH = ("usb-touch: pid=2 probe_us=5"
         " rx_faults=4 rx_pages=64 rx_inspected=4 rx_anchors=4 rx_neighbors=60 rx_accessed=28"
         " r_faults=2 r_pages=24 r_inspected=2 r_anchors=2 r_neighbors=22 r_accessed=10"
         " fetches=3 fault_ns=6300 publish_ns=2300 full64=5 windows8=24 windows16=14 windows32=9 pair128=2 quad256=1"
         " ordered128=1 ordered256=0 compared=4 same_page=3 same_pc=1\n")
PREFIX = large.BOOT + large.OPEN + TIMING


def result(log, enabled=True):
    size = large.API["CLIENT"]["SYSTEM"][0] + 360448
    return large.API["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                               usb_profile=True, usb_work=True, usb_touch=enabled)


class Touch(unittest.TestCase):
    def test_strict_owner_order_counts_and_no_arbitrary_text(self):
        good = PREFIX + WORK + TOUCH
        row = result(good)
        self.assertEqual(row["guest_touch"]["full64"], 5)
        self.assertEqual(row["guest_touch"]["r_pages"], 24)
        self.assertNotIn("guest_touch", result(PREFIX + WORK, False))
        for invalid in (good[:-1], good + TOUCH, good + "usb-touch: more",
                        good.replace("same_pc=1", "same_pc=1 private"),
                        good.replace("usb-touch: pid=2", "usb-touch: pid=3"),
                        good.replace("fault_ns=6300", "fault_ns=06300"),
                        good.replace(WORK, ""), PREFIX + TOUCH + WORK, PREFIX + WORK,
                        good.replace("bytes=360448", "bytes=360447"),
                        good.replace("reads=6", "reads=5")):
            with self.assertRaises(ValueError):
                result(invalid)
        with self.assertRaises(ValueError):
            result(good, False)
        with self.assertRaises(ValueError):
            touch.read(large.BOOT + TOUCH, good, row["guest_start"], row["guest_work"], expected=True)

    def test_invalidation_or_unavailable_coverage_is_never_reported_as_zero_use(self):
        row = result(PREFIX + WORK + TOUCH)
        sample = row["guest_touch"]
        start, activity = row["guest_start"], row["guest_work"]
        for bad in (dict(probe_us=7), dict(compared=6), dict(same_pc=4), dict(ordered128=3),
                    dict(ordered256=2), dict(ordered256=1), dict(pair128=1), dict(full64=6), dict(pair128=3), dict(quad256=2),
                    dict(rx_pages=63), dict(r_accessed=23), dict(rx_inspected=5),
                    dict(rx_anchors=0), dict(rx_neighbors=61), dict(r_anchors=3),
                    dict(fetches=0), dict(fetches=5), dict(publish_ns=6301),
                    dict(fault_ns=147001), dict(pid=False), dict(pid=True),
                    dict(fault_ns=1 << 64), dict(note="private")):
            with self.subTest(**bad), self.assertRaises(ValueError):
                touch.check({**sample, **bad}, start, activity)
        missing = dict(sample, r_inspected=0, r_anchors=0, r_neighbors=0, r_accessed=0,
                       full64=4, windows8=20, windows16=12, windows32=8)
        self.assertEqual(touch.check(missing, start, activity), missing)
        fractions = touch.summary([missing])["touch_fractions"][0]
        self.assertEqual(fractions["r_coverage"], 0)
        self.assertIsNone(fractions["r_neighbor_accessed"])
        self.assertEqual(fractions["same_pc"], .25)

    def test_smaller_windows_count_only_inspected_complete_groups(self):
        row = result(PREFIX + WORK + TOUCH)
        sample, start, act = row["guest_touch"], row["guest_start"], row["guest_work"]
        windows = touch.summary([sample])["smaller_windows_kib"][0]
        self.assertEqual(windows["8"], dict(groups=24, extra_groups=19, bytes=196608, saved_bytes=131072))
        self.assertEqual(windows["16"]["saved_bytes"], 98304)
        self.assertEqual(windows["32"]["extra_groups"], 4)
        for bad in (dict(windows8=17), dict(windows8=29), dict(windows16=19),
                    dict(windows16=8), dict(windows32=4), dict(windows32=11),
                    dict(rx_accessed=1, r_accessed=0), dict(windows32=True)):
            with self.subTest(**bad), self.assertRaises(ValueError):
                touch.check({**sample, **bad}, start, act)
        # Partial groups can still have observed neighbors without any
        # complete, aligned interval available for this size comparison.
        partial = dict(sample, rx_pages=60, rx_neighbors=56, full64=0, windows8=0, windows16=0, windows32=0,
                       pair128=0, quad256=0, ordered128=0, ordered256=0)
        touch.check(partial, start, act)
        self.assertIsNone(touch.summary([partial])["smaller_windows_kib"][0])

    def test_matched_usb_work_and_touch_recheck_every_row_and_both_devices(self):
        api = large.API
        self.assertEqual(api["control_policy"]("usb-touch"), "usb-work")
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in ("usb-work", "usb-touch"):
                (root / policy).write_bytes(policy.encode())
                for rank in api["RANKS"]:
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    probe = policy == "usb-touch"
                    row = result(PREFIX + WORK + (TOUCH if probe else ""), probe)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               device_read_operations_after_selection=40,
                               host_observed_ns=api["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-touch", root / "usb-work", root / "usb-touch"
            report = api["compare"](*args, run_button=True, full_system=True)
            self.assertEqual(report["touch_median"]["fetches"], 3)
            self.assertEqual(report["work_change"]["paired_median"]["reads"], 0)
            self.assertEqual(len(report["guest_touch"]), 3)
            for policy in ("usb-work", "usb-touch"):
                self.assertEqual(len(report["guest_work"][policy]), 3)
                target = root / f"second-{policy}/results.json"
                saved = target.read_text()
                original = json.loads(saved)
                wrong = dict(original, guest_touch=report["guest_touch"][0])
                if policy == "usb-touch":
                    del wrong["guest_touch"]
                for corrupt in (wrong, dict(original, guest_work={}),
                                dict(original, device_read_operations_after_selection=0)):
                    target.write_text(json.dumps(corrupt))
                    with self.assertRaises(ValueError):
                        api["compare"](*args, run_button=True, full_system=True)
                target.write_text(saved)


if __name__ == "__main__":
    unittest.main()
