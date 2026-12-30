"""Two independent windows from real input receipts and a bounded diagnostic."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import telegram_short_public as public
import telegram_short_work as work
from test_telegram_short_response import API, BASE, FIRST, SECOND, OPTIONS, completed


ROW = ("usb-action: pid=2 release=1 turns=3 parked=1 span_us=121 work_us=79 idle_gap_us=16 "
       "ready_gap_us=26 longest_us=40 enter_us=31 dispatch_us=12 service_us=21 scheduler_us=1 "
       "leader_us=25 workers_us=5 children_us=1\r\n")
LAST = ROW.replace("release=1", "release=2").replace("parked=1", "parked=2")


def sample(one=FIRST + ROW, two=SECOND + LAST):
    return work.parse(BASE, BASE + one, BASE + one + two, 2)


class Work(unittest.TestCase):
    def test_pair_matches_only_after_its_corresponding_accepted_gesture(self):
        values = sample()
        self.assertEqual(values["start"]["span_us"], 121)
        self.assertEqual(values["settings"]["parked"], 2)
        for one, two in [(FIRST, SECOND + ROW + LAST), (FIRST + ROW + LAST, SECOND),
                         (ROW + FIRST, SECOND + LAST), (FIRST + LAST, SECOND + ROW),
                         (FIRST + ROW, SECOND + LAST + LAST), (FIRST + ROW, SECOND + LAST[:-1]),
                         (FIRST + ROW, SECOND + LAST.replace("pid=2", "pid=3")),
                         (FIRST + ROW, SECOND + LAST.replace("turns=3", "turns=03")),
                         (FIRST + ROW, SECOND + LAST.replace("pid=2", "pid=2 private=x")),
                         (FIRST + ROW, LAST), (FIRST + ROW, SECOND + LAST.replace("release=2", "release=1"))]:
            with self.subTest(one=one, two=two), self.assertRaises(ValueError):
                sample(one, two)

    def test_accounting_rejects_inconsistent_clocks_and_unbounded_values(self):
        data = sample()
        for key, bad in (("turns", 0), ("parked", 4), ("span_us", 120), ("turns", False),
                         ("idle_gap_us", -1), ("longest_us", 20), ("longest_us", 80),
                         ("workers_us", 7), ("private", 77), ("service_us", 80),
                         ("parked", 0), ("parked", 3), ("turns", 2**64)):
            trial = deepcopy(data)
            trial["start"][key] = bad
            with self.subTest(key=key, bad=bad), self.assertRaises(ValueError):
                work.check(trial)
        with self.assertRaises(ValueError):
            work.check({"start": data["start"]})

    def test_public_summary_keeps_confirmed_fields_only_and_rejects_mixed_boots(self):
        with TemporaryDirectory() as folder:
            row = completed(Path(folder))
            clean = deepcopy(row)
            row[work.KEY] = sample()
            report = API["summary"]([row]*3, OPTIONS, False, input_profile=True)
            self.assertEqual(report[work.KEY]["settings"]["turns"]["samples"], [3]*3)
            self.assertEqual(public.public(row, done=True)[work.KEY], sample())
            with self.assertRaises(ValueError):
                API["summary"]([row, clean], OPTIONS, False, input_profile=True)
            with self.assertRaises(ValueError):
                work.aggregate([row], False)
            row[work.KEY]["settings"]["text"] = "secret"
            with self.assertRaises(ValueError):
                public.public(row, done=True)
            self.assertNotIn(work.KEY, public.public(clean, done=True))

    def test_control_and_comparison_do_not_enable_gesture_counters(self):
        root = Path(__file__).resolve().parents[1]
        flow = (root / ".github/workflows/source-desktop.yml").read_text()
        self.assertIn("fast-short-work", flow)
        self.assertEqual(flow.count("features+=,desktop-input-work"), 1)
        self.assertIn("options+=(--input-profile --input-work)", flow)
        for title in ("Build ordinary desktop", "Compare six fresh", "Collect paired", "Save only public"):
            part = flow.split("name: " + title, 1)[1].splitlines()[1]
            self.assertIn("inputs.release_pair != 'fast-short-work'", part)
        for title in ("Build one production", "Measure three short", "Save offline short-click"):
            part = flow.split("name: " + title, 1)[1].splitlines()[1]
            self.assertIn("inputs.release_pair == 'fast-short-work'", part)


if __name__ == "__main__":
    unittest.main()
