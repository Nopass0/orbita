"""Boundary checks for the fixed, offline native V8 fan-out fixture."""

import json
from unittest import TestCase, main

from check_v8_fanout import EARLY, LATE, handles, replies
from check_v8_timing import DOM, LOOKUP, REPORT, done


def timing(steps=121):
    return REPORT.pack(1, 1, 2, steps, 0, 0, 1, *([1] * 7), 255)


class FanoutTests(TestCase):
    def test_source_budgets_match_the_aggregates(self):
        self.assertEqual((len(EARLY), len(LATE)), (109, 16))
        self.assertEqual(sum(EARLY), 5_863_762)
        self.assertEqual(sum(EARLY) + sum(LATE[:5]), 11_767_455)
        self.assertEqual(sum(EARLY) + sum(LATE), 18 << 20)
        self.assertEqual(max(EARLY + LATE), 5_717_377)

    def test_late_handles_are_unique_ordered_and_complete(self):
        keys = [[key, False] for key in range(4, 20)]
        row = json.loads(DOM) + [None, [], keys]
        self.assertEqual(handles(row), list(range(4, 20)))
        for malformed in (keys[:-1], keys + [[20, False]], [None], "private"):
            with self.assertRaises(ValueError):
                handles(row[:10] + [malformed])
        for entry in ([4, False], [19, True], [3, False], [1 << 32, False],
                      [19.0, False], [19, 0], [19], [19, False, "private"]):
            with self.assertRaises(ValueError):
                handles(row[:10] + [keys[:-1] + [entry]])

    def test_failure_truncation_and_unmatched_replies_are_rejected(self):
        initial = LOOKUP + done(1, data=DOM + timing())
        good = done(2, data=DOM)
        self.assertEqual(len(replies(initial + good, 2)), 2)
        dirty = json.loads(DOM)
        dirty[7] = 1
        for data in (initial, initial + good[:-1], initial + good + good,
                     initial + done(3, data=DOM), initial + done(2, errors=1, data=DOM),
                     initial + done(2, data=json.dumps(dirty).encode()),
                     LOOKUP + done(1, data=DOM + timing(120)) + good,
                     LOOKUP + done(1, data=DOM) + good):
            with self.assertRaises(ValueError):
                replies(data, 2)


if __name__ == "__main__":
    main()
