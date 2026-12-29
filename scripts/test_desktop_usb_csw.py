"""A paired trial must prove both real transport paths and equal group policy."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_csw as stages
from test_desktop_usb_groups import PREFIX, WORK, WIDE, NARROW, large


def sample(staged):
    return (f"usb-csw: pid=2 mode={int(staged)} commands=6 bytes=360448 copies={6 if staged else 0}"
            f" cbw_ns=200 data_ns={275 if staged else 300} csw_ns={215 if staged else 200}\n")


def result(log, staged=True, enabled=True):
    size = large.API["CLIENT"]["SYSTEM"][0] + 360448
    return large.API["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                               usb_profile=True, usb_work=True, usb_groups=True, usb_csw=enabled,
                               staged=staged)


class Status(unittest.TestCase):
    def test_both_paths_require_full_groups_and_matching_file_totals(self):
        api = large.API
        for mode in [False, True]:
            valid = sample(mode)
            text = PREFIX + WORK + WIDE
            row = result(text + valid, mode)
            self.assertEqual(row["guest_csw"]["copies"], 6 if mode else 0)
            with self.assertRaises(ValueError):
                api["cold"](large.BOOT + valid)
            with self.assertRaises(ValueError):
                result(text + valid, mode, False)
            with self.assertRaises(ValueError):
                result(text + valid, not mode)
            for wrong in (text, text + valid * 2, text + valid[:-1], text + " " + valid,
                          PREFIX + WORK + valid + WIDE, PREFIX + WORK + NARROW + valid,
                          text + valid.replace("commands=6", "commands=7"),
                          text + valid.replace("copies=6", "copies=4").replace("copies=0", "copies=1"),
                          text + valid.replace("360448", "360960"), text + valid.replace("pid=2", "pid=3"),
                          text + valid.replace("cbw_ns=200", "cbw_ns=0"),
                          text + valid.replace("cbw_ns=200", "cbw_ns=0200"),
                          text + valid.replace("cbw_ns=200", "cbw_ns=800"),
                          text + valid.replace("cbw_ns=200", "cbw_ns=18446744073709551616"),
                          text + valid.rstrip() + " raw=1\n"):
                with self.assertRaises(ValueError):
                    result(wrong, mode)
            with self.assertRaises(ValueError):
                stages.read(large.BOOT + valid, text + valid, row["guest_start"], row["guest_work"],
                            row["guest_groups"], expected=True, staged=mode)
            for sectors in [703, 6 * 128 + 1]:
                with self.assertRaises(ValueError):
                    stages.check(dict(row["guest_csw"], bytes=sectors * 512), row["guest_start"],
                                 dict(row["guest_work"], sectors=sectors), row["guest_groups"], staged=mode)

    def test_full_six_way_validation_and_net_time_include_the_copy(self):
        api = large.API
        self.assertEqual(api["control_policy"]("usb-csw"), "usb-work")
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in stages.POLICIES:
                (root / policy).write_bytes(policy.encode())
                staged = policy == "usb-csw"
                for rank, delay in zip(api["RANKS"], [-3, 2, 11], strict=True):
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    row = result(PREFIX + WORK + WIDE + sample(staged), staged)
                    first = 70 + (delay if staged else 0)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               device_read_operations_after_selection=40,
                               host_observed_ns=api["observed"](1, 20, first, 120, 150, 500, 590,
                                                               released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-csw", root / "usb-work", root / "usb-csw"
            report = api["compare"](*args, run_button=True, full_system=True)
            med = report["csw_change"]["paired_median"]
            self.assertEqual((med["total_ns"], med["outside_ns"], med["csw_ns"]), (-10, 10, 15))
            self.assertEqual(report["paired_median_ns"]["press_to_welcome"], 2)
            self.assertEqual(report["paired_spread"]["csw"]["total_ns"], dict(min=-10, max=-10, mad=0))
            for policy in stages.POLICIES:
                self.assertEqual(len(report["guest_csw"][policy]), 3)
                for rank in api["RANKS"]:
                    target = root / f"{rank}-{policy}/results.json"
                    saved = target.read_text()
                    original = json.loads(saved)
                    missing = original.copy()
                    del missing["guest_csw"]
                    invalid = dict(original["guest_csw"], copies=True)
                    wrong = dict(original["guest_groups"], rx_limit=32768)
                    for corrupt in (missing, dict(original, guest_csw=invalid),
                                    dict(original, guest_groups=wrong), dict(original, guest_local={}),
                                    dict(original, device_reads_after_selection_bytes=api["CLIENT"]["SYSTEM"][0]),
                                    dict(original, device_read_operations_after_selection=0)):
                        target.write_text(json.dumps(corrupt))
                        with self.assertRaises(ValueError):
                            api["compare"](*args, run_button=True, full_system=True)
                    target.write_text(saved)


if __name__ == "__main__":
    unittest.main()
