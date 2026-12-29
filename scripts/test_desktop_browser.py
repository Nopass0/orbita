"""Inert controls at the pinned test resolution, without vendor media."""
import unittest
from unittest.mock import Mock, patch

import desktop_browser as browser
from frame_timing import Sample


def page(default=True, statistics=True, *, button=True, labels=True, link=True):
    rgb = bytearray(b"\xf5" * (1920*1080*3))

    def paint(x, y, w, h, color=b"\x22"*3):
        for j in range(y, y+h):
            i = (1920*j+x)*3
            rgb[i:i+w*3] = color*w

    blue = bytes((14, 84, 204))
    if button:
        paint(1284, 807, 112, 28, bytes((255, 200, 0)))
        paint(1334, 817, 12, 6)
    if link:
        paint(470, 815, 40, 3, blue)
    for y, selected in ((272, default), (307, statistics)):
        if labels:
            paint(497, y+5, 120, 5)
        if selected is None:
            continue
        paint(468, y, 16, 16, blue if selected else b"\x80"*3)
        if selected:
            paint(472, y+7, 9, 2, b"\xff"*3)
        else:
            paint(470, y+2, 12, 12, b"\xf5"*3)
    return 1920, 1080, bytes(rgb)


class OfflineFirstRun(unittest.TestCase):
    def test_only_accept_complete_dialog_and_interior_of_both_boxes(self):
        for mask in (*browser.STATES, (False, True)):
            self.assertEqual(browser.choices(page(*mask)), mask)
        for kw in (dict(default=None), dict(statistics=None), dict(button=False),
                   dict(labels=False), dict(link=False)):
            self.assertIsNone(browser.choices(page(**kw)))
        for frame in ((1920, 1080, b""), (0, 0, b"")):
            with self.assertRaises(ValueError):
                browser.choices(frame)

    def test_no_blind_click_after_single_frame_mismatch_or_exit(self):
        test = browser.FirstRun(40)
        qmp = Mock()
        for i, (job, frame) in enumerate((({}, page()), ({"mount_ms": 1}, page()),
                                         ({"mount_ms": 1}, page(True, False)),
                                         ({"mount_ms": 1}, page()), ({"mount_ms": 1, "exit": 2}, page()))):
            self.assertIsNone(test.observe(job, frame, Sample(50+10*i, 54+10*i)))
            with self.assertRaises(ValueError):
                test.press(qmp, "statistics-off", Mock())
        qmp.call.assert_not_called()
        self.assertNotEqual(test.result({}), "first_run_dismissed")

    def test_press_once_after_two_matching_frames_and_wait_for_visible_changes(self):
        test = browser.FirstRun(100)
        qmp, capture = Mock(), Mock()
        job = dict(mount_ms=20)
        with patch.object(browser, "move_pointer") as move, patch.object(browser.time, "sleep"), \
                patch.object(browser.time, "monotonic_ns", side_effect=(130, 140, 180, 190, 230, 240)):
            for i, action in enumerate(("statistics-off", "default-off", "continue")):
                t = 100+i*50
                frame = page(*browser.STATES[i])
                if i:
                    with self.assertRaises(ValueError):
                        test.observe(job, frame, Sample(t-11, t))
                    for k in (0, 2):
                        self.assertIsNone(test.observe(job, page(*browser.STATES[i-1]), Sample(t+k, t+k+1)))
                self.assertIsNone(test.observe(job, frame, Sample(t+5, t+10)))
                self.assertEqual(test.observe(job, frame, Sample(t+15, t+20)), action)
                with self.assertRaises(ValueError):
                    test.press(qmp, "continue" if not i else "statistics-off", capture)
                test.press(qmp, action, capture)
                move.assert_any_call(qmp, *browser.POINTS[i])
                with self.assertRaises(ValueError):
                    test.press(qmp, action, capture)
        self.assertEqual([c.kwargs["events"][0]["data"]["down"] for c in qmp.call.call_args_list],
                         [True, False]*3)
        self.assertEqual(test.report["seen"][-1], dict(default=False, statistics=False,
                                                       first_ns=110, confirmed_ns=120))
        self.assertEqual(test.result(job), "first_run_unconfirmed")
        changed = page(button=False)
        test.observe(job, changed, Sample(270, 280))
        self.assertEqual(test.result(job), "first_run_unconfirmed")
        test.observe(job, changed, Sample(310, 320))
        self.assertEqual(test.result(job), "first_run_dismissed")
        self.assertEqual(test.result(dict(job, exit=1)), "browser_exited")
        self.assertEqual(test.result(dict(job, failure={})), "browser_exited")
        test.observe(job, page(False, False), Sample(330, 340))
        self.assertEqual(test.result(job), "first_run_unconfirmed")

    def test_release_even_when_evidence_capture_fails(self):
        test, qmp = browser.FirstRun(40), Mock()
        for t in (50, 70):
            test.observe({"mount_ms": 1}, page(), Sample(t, t+10))
        with patch.object(browser, "move_pointer"), patch.object(browser.time, "sleep"), \
                self.assertRaises(OSError):
            test.press(qmp, "statistics-off", Mock(side_effect=OSError))
        self.assertEqual(qmp.call.call_count, 2)
        self.assertFalse(qmp.call.call_args.kwargs["events"][0]["data"]["down"])
        self.assertEqual(test.report["presses"], [])
