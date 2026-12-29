"""Exercise both release policies, without an image or a guest."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_groups as sizes
from test_desktop_usb_touch import PREFIX, WORK, large

R = " r_reads=2 r_bytes=122880 r_max=65536 r_pages=30 fault_ns=3400 publish_ns=100\n"
NARROW = ("usb-groups: pid=2 rx_limit=32768 rx_reads=4 rx_bytes=114688"
          " rx_max=32768 rx_pages=23" + R)
WIDE = ("usb-groups: pid=2 rx_limit=65536 rx_reads=3 rx_bytes=163840"
        " rx_max=65536 rx_pages=40" + R)


def result(log, narrow=True, enabled=True):
    size = large.API["CLIENT"]["SYSTEM"][0] + 360448
    return large.API["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                               usb_profile=True, usb_work=True, usb_groups=enabled, narrow=narrow)


class Groups(unittest.TestCase):
    def test_actual_width_of_both_classes_and_guarded_media(self):
        good = PREFIX + WORK + NARROW
        row = result(good)
        self.assertEqual(row["guest_groups"]["rx_max"], 32768)
        self.assertEqual(result(PREFIX + WORK + WIDE, False)["guest_groups"]["rx_max"], 65536)
        self.assertNotIn("guest_groups", result(PREFIX + WORK, False, False))
        for bad in (good[:-1], good + NARROW, good + sizes.TAG,
                    good.replace("publish_ns=100", "publish_ns=100 text"),
                    good.replace("usb-groups: pid=2", "usb-groups: pid=12"),
                    good.replace("r_reads=2", "r_reads=02"),
                    good.replace("r_bytes=122880", "r_bytes=122881"),
                    good.replace("rx_reads=4", "rx_reads=5"),
                    good.replace("rx_reads=4", "rx_reads=2"),
                    good.replace("rx_max=32768", "rx_max=65536"),
                    good.replace("r_max=65536", "r_max=32768"),
                    good.replace("rx_limit=32768", "rx_limit=65536"),
                    good.replace("rx_pages=23", "rx_pages=29"),
                    good.replace("rx_pages=23", "rx_pages=27"),
                    good.replace("fault_ns=3400", "fault_ns=90"),
                    good.replace("fault_ns=3400", "fault_ns=11000"),
                    good.replace("bytes=360448", "bytes=99000"),
                    good.replace(WORK, ""), PREFIX + NARROW + WORK, PREFIX + WORK):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                result(bad)
        for narrow, enabled in ((False, False), (True, False), (False, True)):
            with self.assertRaises(ValueError):
                result(good, narrow, enabled)
        with self.assertRaises(ValueError):
            sizes.read(large.BOOT + NARROW, good, row["guest_start"], row["guest_work"],
                       expected=True, narrow=True)
        r = row["guest_groups"]
        for flags in (dict(rx_reads=True), dict(rx_limit=True), dict(pid=2.0),
                      dict(rx_reads=1 << 64), dict(rx_pages=1), dict(text=3)):
            with self.assertRaises(ValueError):
                sizes.check(dict(r, **flags), row["guest_start"], row["guest_work"], narrow=True)

    def test_profiled_controls_recheck_all_six_and_keep_a_slowdown(self):
        api = large.API
        self.assertEqual(api["control_policy"]("usb-rx32"), "usb-work")
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in sizes.POLICIES:
                (root / policy).write_bytes(policy.encode())
                narrow = policy == "usb-rx32"
                for rank, change in zip(api["RANKS"], (-4, 9, 12), strict=True):
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    row = result(PREFIX + WORK + (NARROW if narrow else WIDE), narrow)
                    first = 70 + (change if narrow else 0)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               device_read_operations_after_selection=40,
                               host_observed_ns=api["observed"](1, 20, first, 120, 150, 500, 590,
                                                               released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-rx32", root / "usb-work", root / "usb-rx32"
            report = api["compare"](*args, run_button=True, full_system=True)
            change = report["group_change"]["paired_median"]
            self.assertEqual((change["rx_bytes"], change["rx_reads"]), (-49152, 1))
            self.assertEqual(report["paired_median_ns"]["press_to_welcome"], 9)
            self.assertEqual(report["paired_spread"]["host_ns"]["press_to_welcome"],
                             dict(min=-4, max=12, mad=3))
            for policy in sizes.POLICIES:
                self.assertEqual(len(report["guest_groups"][policy]), 3)
                target = root / f"second-{policy}/results.json"
                saved = target.read_text()
                original = json.loads(saved)
                missing = original.copy()
                del missing["guest_groups"]
                wrong = dict(original["guest_groups"], rx_max=65536 if policy == "usb-rx32" else 32768)
                for corrupt in (missing, dict(original, guest_groups=wrong),
                                dict(original, guest_work={}), dict(original, guest_local={}),
                                dict(original, device_read_operations_after_selection=0)):
                    target.write_text(json.dumps(corrupt))
                    with self.assertRaises(ValueError):
                        api["compare"](*args, run_button=True, full_system=True)
                target.write_text(saved)


if __name__ == "__main__":
    unittest.main()
