"""Keep the disk and execution samples separate from their inclusive intervals."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_work as work
from test_desktop_usb_profile import BIG, large


def record(pid=2):
    return (f"usb-work: pid={pid} enter_us=2 dispatch_us=5 service_us=0 timer_us=0"
            " rotate_us=0 parked_us=0 commands=2 sectors=6 reads=1 bytes=2550 wait_ns=900"
            " forks=1 samples=3,1,0,0,1,0,0 top=9/3,0/1,1/1,0/0,0/0,0/0,0/0,0/0\n")


class Work(unittest.TestCase):
    def test_numeric_only_and_owner(self):
        before = "ready\n"
        after = before+"usb-open: pid=2\n"+record()
        start = dict(pid=2, active_us=8)
        row = work.read(before, after, start, expected=True)
        self.assertEqual(row["top"][0], [9, 3])
        self.assertEqual(row["samples"]["client"], 3)
        for invalid in (after[:-1], after+record(), after.replace("usb-open:", "other:"),
                        after+"usb-work:", after.replace("pid=2 enter", "pid=3 enter"),
                        after.replace("wait_ns=900", "wait_ns=0900"), after+"usb-work: private\n",
                        before+record()+"usb-open: pid=2\n", after.replace("0/0\n", "0/0 extra\n")):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                work.read(before, invalid, start, expected=True)
        with self.assertRaises(ValueError):
            work.read(before, after, start, expected=False)
        self.assertIsNone(work.read(before, before, None, expected=False))
        for change in (dict(commands=7), dict(sectors=0), dict(bytes=0), dict(wait_ns=9001),
                       dict(enter_us=True), dict(enter_us=4), dict(parked_us=1 << 64),
                       dict(samples={}), dict(top=[]), dict(note="private")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                work.check({**row, **change}, start)
        for i, pair in [(0, [9, 4]), (1, [9, 1]), (1, [2, 1]), (4, [1, 0]), (0, [512, 3])]:
            invalid = deepcopy(row)
            invalid["top"][i] = pair
            with self.subTest(pair=pair), self.assertRaises(ValueError):
                work.check(invalid, start)

    def test_six_matched_boots_require_activity_for_exactly_one_side(self):
        api = large.API
        size = api["CLIENT"]["SYSTEM"][0] + 512
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in ("base", "usb-work"):
                (root / policy).write_bytes(policy.encode())
                for rank in api["RANKS"]:
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    measured = policy == "usb-work"
                    timing = BIG.replace("active_us=1", "active_us=8")
                    timing = timing.replace("accepted_us=139", "accepted_us=146").replace("submitted_us=145", "submitted_us=152")
                    log = large.BOOT + large.OPEN + (timing + record() if measured else "")
                    row = api["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                                        usb_profile=measured, usb_work=measured)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               host_observed_ns=api["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-work", root / "base", root / "usb-work"
            result = api["compare"](*args, run_button=True, full_system=True)
            self.assertEqual(result["guest_work_median"]["dispatch_us"], 5)
            self.assertEqual(len(result["guest_work"]), 3)
            target = root / "second-usb-work/results.json"
            data = json.loads(target.read_text())
            data.pop("guest_work")
            target.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                api["compare"](*args, run_button=True, full_system=True)
