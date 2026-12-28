"""Fresh live scanout and delayed confirmation of the offline HTML transition."""
from unittest.mock import Mock, patch
import unittest

from gui_fixture import touch
from test_chromium_window import FIRST, STOP, probe

document = probe["document"]
observe = probe["observe_document"]


class Transient(unittest.TestCase):
    def observe(self, *, stop=None, hold=True, initially=True, fast=True):
        proof = {"accelerator": "kvm" if fast else "tcg"}
        serial = Mock()
        serial.read_text.return_value = FIRST
        frames = []

        def capture(name, *, settle=True):
            frames.append((name, settle))
            if name == stop:
                serial.read_text.return_value += STOP
            return name

        def coverage(frame, color):
            if color == document.INITIAL:
                return float(initially)
            return 1.0 if frame == "clicked" or hold else 0.0

        def scanout(*args):
            return dict(toolbar_cells=11, changed_fraction=.9)

        with patch.dict(observe.__globals__, scanout=scanout, touch=Mock()) as env, \
                patch.object(document, "coverage", side_effect=coverage), patch("time.sleep"):
            shot = observe(None, serial, proof, "terminal", capture)
            clicks = env["touch"].call_count
        return proof.get("document"), clicks, shot, frames

    def test_no_pointer_input_if_terminal_status_arrives_during_capture(self):
        page, clicks, shot, frames = self.observe(stop="window")
        self.assertEqual((frames, clicks, shot), ([("window", False)], 0, "window"))
        self.assertEqual(page, dict(initial=1.0))
        self.assertFalse(document.prove(page))

    def test_no_stable_reply_after_an_early_colour_transition_and_exit(self):
        for stop in ("clicked", "settled"):
            with self.subTest(stop=stop):
                page, clicks, _, frames = self.observe(stop=stop)
                self.assertEqual((clicks, page["transition"]), (1, 1.0))
                self.assertNotIn("after", page)
                self.assertFalse(document.prove(page))
                self.assertEqual(frames[-1][0], stop)

    def test_hold_period_rejects_a_transient_click_response(self):
        page, clicks, shot, frames = self.observe(hold=False)
        self.assertEqual((clicks, page["transition"], page["after"]), (1, 1., 0.))
        self.assertEqual(frames, [("window", False), ("clicked", False), ("settled", True)])
        self.assertEqual(shot, "settled")
        self.assertFalse(document.prove(page))

    def test_bounded_fast_path_does_not_affect_normal_tcg_or_cold_pointer_timing(self):
        page, clicks, _, frames = self.observe(initially=False)
        self.assertEqual(clicks, 0)
        self.assertEqual(frames.count(("window", False)), 12)
        self.assertIn(("window", True), frames)
        self.assertFalse(document.prove(page))
        _, _, _, tcg = self.observe(fast=False)
        self.assertEqual(tcg, [("window", True), ("clicked", True)])
        for quick, expected in ((True, [.04, .065]), (False, [.15, .18, .18])):
            qmp = Mock()
            with patch("gui_fixture.time.sleep") as sleep:
                touch(qmp, 960, 590, quick=quick)
            self.assertEqual([arg[0][0] for arg in sleep.call_args_list], expected)
            events = [call.kwargs["events"] for call in qmp.call.call_args_list]
            self.assertEqual([event["type"] for event in events[0]], ["abs", "abs"])
            self.assertEqual([v[0]["data"] for v in events[1:]], [
                {"button": "left", "down": True}, {"button": "left", "down": False}])
