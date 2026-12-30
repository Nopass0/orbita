"""Controller and detector tests. Inert rectangles only, no vendor screenshots or binaries."""
import unittest
from unittest.mock import Mock, patch

import desktop_setup as setup
from frame_timing import Sample


def blank():
    return 1920, 1080, b"\x10" * (1920*1080*3)


def blocks(cx=932, cy=701, *, controls=True, labels=True):
    rgb = bytearray(blank()[2])

    def paint(x, y, w, h, color):
        for row in range(y+cy, y+cy+h):
            i = 3*(row*1920 + x+cx)
            rgb[i:i+w*3] = color*w

    paint(-480, -450, 960, 600, setup.SLATE)
    if controls:
        paint(-108, -16, 102, 32, setup.CANCEL)
        paint(6, -16, 102, 32, setup.RETRY)
    if labels:
        for x, y, w, h in [(-28, -330, 55, 4), (-28, -249, 56, 43),
                           (-50, -127, 100, 4), (-100, -91, 200, 5),
                           (-71, -3, 28, 5), (44, -3, 27, 5)]:
            paint(x, y, w, h, b"\xf0"*3)
    return 1920, 1080, bytes(rgb)


class PausedInstaller(unittest.TestCase):
    def test_blank_wrong_geometry_missing_controls_and_missing_text_are_not_accepted(self):
        for frame in (blank(), blocks(controls=False), blocks(labels=False)):
            self.assertIsNone(setup.paused(frame))
        with self.assertRaises(ValueError):
            setup.paused((1920, 1080, b""))
        self.assertEqual(setup.paused(blocks()), (932, 701))
        self.assertEqual(setup.paused(blocks(907, 677)), (907, 677))

    def test_pause_must_be_stable_and_a_screenshot_alone_never_confirms_return(self):
        empty, frame = blank(), blocks()
        trial = setup.Setup(empty, 1000)
        job = dict(pid=3, mount_ms=10)
        self.assertIsNone(trial.observe(dict(pid=3), frame, Sample(1001, 1002)))
        self.assertIsNone(trial.observe(job, frame, Sample(1005, 1015)))
        self.assertIsNone(trial.observe(job, empty, Sample(1020, 1040)))
        self.assertIsNone(trial.observe(job, frame, Sample(1050, 1065)))
        self.assertEqual(trial.observe(job, frame, Sample(1080, 1089)), "retry")
        span = trial.report["paused"]
        self.assertEqual((span["lower_ns"], span["upper_ns"]), (20, 65))
        self.assertNotEqual(trial.result(job), "installer_cancelled")
        qmp = Mock()
        with patch.object(setup, "move_pointer") as move, patch.object(setup.time, "sleep"), \
                patch.object(setup.time, "monotonic_ns", side_effect=(1090, 1095, 1170, 1180)):
            trial.press(qmp, "retry", Mock())
            move.assert_any_call(qmp, 989, 701)
            with self.assertRaises(ValueError):
                trial.press(qmp, "retry", Mock())
            with self.assertRaises(ValueError):
                trial.observe(job, blocks(920, 708), Sample(1098, 1099))
            self.assertIsNone(trial.observe(job, frame, Sample(1100, 1120)))
            self.assertEqual(trial.observe(job, frame, Sample(1150, 1168)), "cancel")
            trial.press(qmp, "cancel", Mock())
            move.assert_any_call(qmp, 875, 701)
        self.assertEqual([call.kwargs["events"][0]["data"]["down"] for call in qmp.call.call_args_list],
                         [True, False, True, False])
        self.assertIsNone(trial.observe(job, empty, Sample(1200, 1220)))
        self.assertFalse(trial.report["returned"])
        trial.observe(dict(job, exit=0), frame, Sample(1250, 1260))
        self.assertFalse(trial.report["returned"])
        trial.observe(dict(job, exit=0), empty, Sample(1300, 1320))
        self.assertTrue(trial.report["returned"])
        self.assertEqual(trial.result(dict(job, exit=1)), "installer_exited")
        self.assertEqual(trial.result(dict(job, exit=0)), "installer_cancelled")
        wait = dict(error=0, children=0, protocol=0, exit_call=231, reaped=1,
                    api=1, copied=1, exec=1, status=33280, child_exit=130)
        stopped = dict(job, exit=2, wait=wait)
        self.assertEqual(trial.result(stopped), "installer_cancel_observed")
        self.assertEqual(trial.result(dict(job, exit=2)), "installer_exited")
        self.assertEqual(trial.result(dict(stopped, failure={})), "installer_exited")
        for key in wait:
            with self.subTest(key=key):
                other = dict(wait)
                other[key] ^= 1
                self.assertEqual(trial.result(dict(stopped, wait=other)), "installer_exited")
                other.pop(key)
                self.assertEqual(trial.result(dict(stopped, wait=other)), "installer_exited")
        # A signal number is not a normal process exit. A lone cancellation
        # without a stable second pause is not the requested sequence.
        self.assertEqual(trial.result(dict(stopped, wait=dict(wait, status=2))), "installer_exited")
        for fields in (dict(retry_seen_ns=92), dict(return_upper_ns=180),
                       dict(presses=trial.report["presses"][1:]), dict(confirmed_ns=91),
                       dict(retry_confirmed_ns=171), dict(returned=False)):
            with patch.dict(trial.report, fields):
                self.assertEqual(trial.result(stopped), "installer_exited")

    def test_stable_retry_requires_two_frames_captured_after_release(self):
        trial = setup.Setup(blank(), 500)
        trial.center = (932, 701)
        trial.report["presses"].append(dict(action="retry", down_ns=50, up_ns=60))
        frame = blocks()
        job = dict(pid=2, mount_ms=5)
        self.assertIsNone(trial.observe(job, frame, Sample(556, 563)))
        with self.assertRaisesRegex(ValueError, "stale"):
            trial.observe(job, frame, Sample(570, 580))

    def test_unrecorded_press_needs_no_frame_or_gui_report_between_button_events(self):
        trial = setup.Setup(blank(), 0)
        trial.center = 932, 701
        qmp = Mock()
        now = 0

        def advance(seconds):
            nonlocal now
            now += round(seconds * 1e9)

        with patch.object(setup, "move_pointer"), patch.object(setup.time, "sleep", advance), \
                patch.object(setup.time, "monotonic_ns", lambda: now):
            trial.press(qmp, "retry", None)
            trial.press(qmp, "cancel", None)
        self.assertEqual([c.kwargs["events"][0]["data"]["down"] for c in qmp.call.call_args_list],
                         [True, False, True, False])
        self.assertEqual(trial.report["presses"], [
            dict(action="retry", down_ns=0, up_ns=150_000_000),
            dict(action="cancel", down_ns=150_000_000, up_ns=300_000_000),
        ])

    def test_failure_cannot_leave_the_mouse_pressed(self):
        trial = setup.Setup(blank(), 0)
        qmp = Mock()
        with self.assertRaises(ValueError):
            trial.press(qmp, "retry", Mock())
        trial.center = 932, 701
        with patch.object(setup, "move_pointer"), patch.object(setup.time, "sleep"), \
                self.assertRaises(OSError):
            trial.press(qmp, "retry", Mock(side_effect=OSError))
        self.assertEqual(qmp.call.call_count, 2)
        self.assertFalse(qmp.call.call_args.kwargs["events"][0]["data"]["down"])
        self.assertEqual(trial.report["presses"], [])
