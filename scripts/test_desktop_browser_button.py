"""Snapshots around a local button. No software from a vendor is used here."""
import hashlib
import runpy
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch
from urllib.parse import unquote

import desktop_browser_button as button
import desktop_browser_page as page
from frame_timing import Sample
from test_desktop_browser_page import JOB, LETTERS, frame


def document(color=page.TEAL, *, label="RUN", dx=0, title=True, popup=False):
    rgb = bytearray(frame(title=title)[2])

    def paint(x, y, w, h, fill):
        for j in range(y, y+h):
            i = (page.W*j + x)*3
            rgb[i:i+3*w] = fill*w

    paint(482, 335, 900, 486, color)
    paint(492+dx, 343, 130, 62, page.GOLD)
    letters = {**LETTERS, "U": [17, 17, 17, 17, 17, 17, 14],
               "N": [17, 25, 25, 21, 19, 19, 17]}
    for i, c in enumerate(label):
        for y, bits in enumerate(letters[c]):
            for x in range(5):
                if bits & (16 >> x):
                    paint(503+i*39+dx+x*6, 353+y*6, 6, 6, bytes(3))
    if popup:
        paint(720, 600, 340, 80, b"\xff"*3)
    return page.W, page.H, bytes(rgb)


def loaded():
    q = button.ButtonPage(100)
    q.report["presses"] = [dict(action=action) for action in page.ACTIONS]
    return q


class Interactive(unittest.TestCase):
    def test_same_keyboard_milestones_and_pinned_local_document(self):
        self.assertEqual(len(button.URL), len(page.URL))
        self.assertIn(len(button.URL)+1, page.COUNTS)
        self.assertEqual(unquote(button.URL), "data:text/html,<body bgcolor=teal>"
                         "<button id=red style=font-size:56px;background:gold onclick=bgColor=id>RUN")
        self.assertTrue(all(c.isalnum() or c in page.KEYS for c in button.URL))
        self.assertEqual(loaded().report["url_sha256"], hashlib.sha256(button.URL.encode()).hexdigest())

    def test_unrelated_surfaces_cannot_authorize_a_click(self):
        for shot in (document(title=False), document(dx=20), document(popup=True),
                     document(button.RED), document(label=""), document(label="III"),
                     document(label="ORO"), frame("rendered")):
            self.assertIsNone(button.button(shot, page.TEAL))
        self.assertEqual(button.button(document(), page.TEAL), (492, 343, 130, 62))

    def test_confirm_twice_click_once_and_measure_first_of_two_responses(self):
        q, qmp = loaded(), Mock()
        a, b = document(), document(button.RED)
        for s, t in [(a, 140), (b, 145), (a, 150)]:
            self.assertIsNone(q.observe(JOB, s, Sample(t, t+2)))
        self.assertEqual(q.observe(JOB, a, Sample(155, 157)), "activate")
        self.assertEqual(q.result(JOB), "offline_page_unconfirmed")
        self.assertEqual(q.report["page"]["upper_ns"], 52)
        with self.assertRaises(ValueError):
            q.observe(JOB, b, Sample(158, 159))
        shot = Mock(return_value=(a, Sample(165, 166)))
        with patch.object(page.time, "monotonic_ns", return_value=160), patch.object(page, "_click", return_value=162) as click:
            live = Mock(return_value=JOB)
            q.press(qmp, "activate", shot, current_job=live)
            click.assert_called_once_with(qmp, (557, 374), measure=True)
            self.assertEqual(live.call_count, 2)
            with self.assertRaises(ValueError):
                q.press(qmp, "activate", shot)
        shot.assert_called_once_with("activate")
        with self.assertRaises(ValueError):
            q.observe(JOB, b, Sample(165, 168))
        with self.assertRaises(ValueError):
            q.observe(dict(JOB, pid=4), b, Sample(170, 171))
        for s, t in [(a, 175), (b, 180), (document(button.RED, dx=1), 184), (b, 190)]:
            self.assertIsNone(q.observe(JOB, s, Sample(t, t+2)))
            self.assertEqual(q.result(JOB), "offline_page_unconfirmed")
        self.assertIsNone(q.observe(JOB, b, Sample(200, 202)))
        self.assertEqual(q.result(JOB), "offline_page_rendered")
        self.assertEqual(q.report["click_ns"], 60)
        self.assertEqual(q.report["response_upper_ns"], 32)
        self.assertEqual(q.report["release_ns"], 62)
        self.assertEqual(q.report["release_upper_ns"], 30)
        self.assertEqual(q.report["response"]["upper_ns"], 92)
        self.assertEqual(q.report["confirmed_ns"], 102)
        self.assertEqual(q.result(dict(JOB, exit=0)), "browser_exited")
        self.assertEqual(q.result(dict(JOB, failure={})), "browser_exited")
        self.assertEqual(q.result(dict(JOB, pid=7)), "offline_page_unconfirmed")

    def test_count_immediate_frame_only_after_live_confirmation(self):
        q, qmp = loaded(), Mock()
        a, b = document(), document(button.RED)
        q.observe(JOB, a, Sample(140, 142))
        q.observe(JOB, a, Sample(150, 152))
        shot = Mock(return_value=(b, Sample(166, 169)))
        with patch.object(page.time, "monotonic_ns", side_effect=[160, 164]), patch.object(page.time, "sleep") as delay:
            q.press(qmp, "activate", shot, current_job=lambda: JOB)
        self.assertEqual(qmp.call.call_count, 4)
        self.assertEqual([call.args[0] for call in delay.call_args_list], [.15, .15, 0])
        self.assertEqual(q.result(JOB), "offline_page_unconfirmed")
        self.assertNotIn("response", q.report)
        with self.assertRaises(ValueError):
            q.observe(JOB, b, Sample(166, 169))
        q.observe(JOB, b, Sample(180, 183))
        self.assertEqual(q.result(JOB), "offline_page_rendered")
        self.assertEqual(q.report["release_upper_ns"], 5)
        self.assertEqual(q.report["response_upper_ns"], 9)
        self.assertEqual(q.report["response"]["upper_ns"], 69)
        self.assertEqual(q.report["confirmed_ns"], 83)
        self.assertEqual(q.report["presses"][-1]["capture_ns"], 69)
        self.assertEqual(q.result(dict(JOB, window_stop={})), "browser_exited")

    def test_stopped_owner_and_replayed_release_cannot_authorize_click(self):
        a, b = document(), document(button.RED)
        for invalid in [{}, dict(JOB, pid=12), dict(JOB, exit=0), dict(JOB, window_stop={}), dict(JOB, failure={})]:
            q, qmp = loaded(), Mock()
            q.observe(JOB, a, Sample(140, 142))
            q.observe(JOB, a, Sample(150, 152))
            with self.assertRaises(ValueError):
                q.press(qmp, "activate", Mock(), current_job=lambda: invalid)
            qmp.call.assert_not_called()
        for release in (152, 166, None):
            q = loaded()
            q.observe(JOB, a, Sample(140, 142))
            q.observe(JOB, a, Sample(150, 152))
            with patch.object(page.time, "monotonic_ns", return_value=160), patch.object(page, "_click", return_value=release):
                with self.assertRaises(ValueError):
                    q.press(Mock(), "activate", lambda _: (b, Sample(166, 169)), current_job=lambda: JOB)
            self.assertNotIn("response", q.report)

    def test_confirmation_after_a_missed_first_sample_uses_new_pair(self):
        q = loaded()
        a, b = document(), document(button.RED)
        q.observe(JOB, a, Sample(140, 142))
        q.observe(JOB, a, Sample(150, 152))
        with patch.object(page.time, "monotonic_ns", return_value=160), patch.object(page, "_click", return_value=164):
            q.press(Mock(), "activate", lambda _: (b, Sample(166, 169)), current_job=Mock(side_effect=[JOB, {}]))
        q.observe(JOB, b, Sample(180, 183))
        self.assertNotIn("response", q.report)
        q.observe(JOB, b, Sample(190, 193))
        self.assertEqual(q.report["release_upper_ns"], 19)
        self.assertEqual(q.report["response_upper_ns"], 23)
        self.assertEqual(q.report["confirmed_ns"], 93)

    def test_require_the_reviewed_interactive_profile(self):
        check = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))["page_requirements"]
        flags = dict(interactive_page=True, app="yandex", offline_page=True, widget_map=True,
                     widget_file=True, widget=True, first_run=True, crashpad_root=Path("pinned"), jitless=True)
        self.assertIsNone(check(SimpleNamespace(**flags)))
        for k in set(flags)-{"interactive_page"}:
            self.assertIsNotNone(check(SimpleNamespace(**{**flags, k: False})))
