"""Matched local-frame boots. No system images or guest are needed."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_local as local
from test_desktop_usb_touch import PREFIX, WORK, large

DIRECT = ("usb-local: pid=2 mode=1 turns=1 entries=2 clocks=3 identities=4 direct=6"
          " clock_ns=700 identity_ns=400 entry_ns=1900 trap_ns=110\n")
COPIED = DIRECT.replace("mode=1", "mode=0").replace("direct=6", "direct=0")


def result(log, direct=True, enabled=True):
    size = large.API["CLIENT"]["SYSTEM"][0] + 360448
    return large.API["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                               usb_profile=True, usb_work=True, usb_local=enabled, direct=direct)


class Local(unittest.TestCase):
    def test_strict_counts_matching_stage_and_no_arbitrary_text(self):
        good = PREFIX + WORK + DIRECT
        row = result(good)
        self.assertEqual(row["guest_local"]["direct"], 6)
        self.assertEqual(result(PREFIX + WORK + COPIED, False)["guest_local"]["direct"], 0)
        self.assertNotIn("guest_local", result(PREFIX + WORK, False, False))
        for bad in (good[:-1], good + DIRECT, good + local.TAG,
                    good.replace("trap_ns=110", "trap_ns=110 text"),
                    good.replace("usb-local: pid=2", "usb-local: pid=12"),
                    good.replace("identities=4", "identities=04"),
                    good.replace("entries=2", "entries=0"),
                    good.replace("clocks=3", "clocks=130"),
                    good.replace("direct=6", "direct=0"),
                    good.replace("direct=6", "direct=8"),
                    good.replace("mode=1", "mode=0"),
                    good.replace("clock_ns=700", "clock_ns=1400"),
                    good.replace("entry_ns=1900", "entry_ns=10000"),
                    good.replace("turns=1 entries", "turns=2 entries"),
                    good.replace(WORK, ""), PREFIX + DIRECT + WORK, PREFIX + WORK):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                result(bad)
        for direct, enabled in ((False, False), (True, False), (False, True)):
            with self.assertRaises(ValueError):
                result(good, direct, enabled)
        with self.assertRaises(ValueError):
            local.read(large.BOOT + DIRECT, good, row["guest_start"], row["guest_work"],
                       expected=True, direct=True)
        r = row["guest_local"]
        for flags in (dict(direct=True), dict(mode=True), dict(pid=2.0),
                      dict(entries=1 << 64), dict(identities=0, direct=2), dict(text=3)):
            with self.assertRaises(ValueError):
                local.check(dict(r, **flags), row["guest_start"], row["guest_work"], direct=True)

    def test_both_images_use_same_observer_and_report_spread(self):
        api = large.API
        self.assertEqual(api["control_policy"]("usb-local"), "usb-work")
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in local.POLICIES:
                (root / policy).write_bytes(policy.encode())
                fast = policy == "usb-local"
                for rank, change in zip(api["RANKS"], (10, -1, -7), strict=True):
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    row = result(PREFIX + WORK + (DIRECT if fast else COPIED), fast)
                    first = 70 + (change if fast else 0)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               device_read_operations_after_selection=40,
                               host_observed_ns=api["observed"](1, 20, first, 120, 150, 500, 590,
                                                               released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-local", root / "usb-work", root / "usb-local"
            report = api["compare"](*args, run_button=True, full_system=True)
            self.assertEqual(report["local_change"]["paired_median"]["direct"], 6)
            self.assertEqual(report["work_change"]["paired_median"]["reads"], 0)
            self.assertEqual(report["guest_local"]["usb-local"][0]["copied"], 1)
            self.assertEqual(report["guest_local"]["usb-work"][0]["other_entry_ns"], 690)
            self.assertEqual(report["paired_spread"]["host_ns"]["press_to_welcome"],
                             dict(min=-7, max=10, mad=6))
            for policy in local.POLICIES:
                self.assertEqual(len(report["guest_work"][policy]), 3)
                target = root / f"second-{policy}/results.json"
                saved = target.read_text()
                original = json.loads(saved)
                missing = original.copy()
                del missing["guest_local"]
                wrong = dict(original["guest_local"], direct=0 if policy == "usb-local" else 1)
                for corrupt in (missing, dict(original, guest_local=wrong),
                                dict(original, guest_work={}), dict(original, guest_touch={}),
                                dict(original, device_read_operations_after_selection=0)):
                    target.write_text(json.dumps(corrupt))
                    with self.assertRaises(ValueError):
                        api["compare"](*args, run_button=True, full_system=True)
                target.write_text(saved)


if __name__ == "__main__":
    unittest.main()
