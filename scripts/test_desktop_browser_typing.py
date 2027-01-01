"""Deterministic host checks of the real QMP edge and serial receipt paths."""
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, call, patch

import desktop_browser_button as button
import desktop_browser_page as page
import desktop_browser_typing as typing
from frame_timing import Sample

TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
JOB = dict(pid=3, mount_ms=20)
LOG = ("desktop: load wayland pid=3 mapping+image=7ms sdk_pages=0\n"
       "desktop: native window opened wayland pid=3 mount_ms=20\n"
       "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=3 parked=0 protocol=0\n"
       "usb-first-read: pid=3 focused=1\n")


def receipt(last, *, lost=False):
    rows = [LOG]
    for n in page.COUNTS:
        if n > last:
            break
        missing = int(lost and n == last)
        state = "previous=0 focused=0 committed=0" if missing else "previous=3 focused=1 committed=1"
        rows.append(f"usb-strokes: pid=3 events={n} delivered={n-missing} {state}\n")
    return "".join(rows)


class Clock:
    now = 100

    def sleep(self, seconds):
        self.now += round(seconds * 1e9)

    def capture(self, label):
        start = self.now + 1
        self.now += 7_000_000
        return None, Sample(start, self.now)


class FastTyping(unittest.TestCase):
    def navigate(self, ready, jobs=None, *, typed=True):
        clock, qmp = Clock(), Mock()
        probe = button.ButtonPage(0, ready=ready, fast_typing=True)
        probe.owner = JOB["pid"]
        probe.pending = "navigate"
        probe.report["presses"] = [dict(action="address"), dict(action="focus")]
        current = Mock(side_effect=jobs) if jobs else lambda: JOB
        with patch.object(page.time, "monotonic_ns", side_effect=lambda: clock.now), \
                patch.object(page.time, "sleep", side_effect=clock.sleep), patch.object(page, "_typed", return_value=typed):
            probe.press(qmp, "navigate", clock.capture, current_job=current)
            with self.assertRaises(ValueError):
                probe.press(qmp, "navigate", clock.capture, current_job=current)
        return probe, qmp

    def test_control_remains_default_and_interrupted_shifted_stroke_is_released(self):
        qmp = Mock()
        with patch.object(page.time, "sleep") as pause:
            page._key(qmp, "ret")
            self.assertEqual(pause.call_args_list, [call(.055), call(.105)])
        with patch.object(page.time, "sleep", side_effect=OSError), self.assertRaises(OSError):
            page._key(qmp, "shift", "5", fast=True)
        release = qmp.call.call_args.kwargs["events"]
        self.assertEqual([edge["data"]["key"]["data"] for edge in release], ["5", "shift"])
        self.assertTrue(all(not edge["data"]["down"] for edge in release))
        self.assertIsNone(button.ButtonPage(0).replay)

    def test_all_124_characters_use_distinct_down_and_up_events_and_a_separate_enter(self):
        ready = Mock(return_value=True)
        probe, qmp = self.navigate(ready)
        self.assertEqual(ready.call_args_list, [call(3, 1), call(3, 125), call(3, 125)])
        events = qmp.call.call_args_list
        self.assertEqual(len(events), 250)
        chords = []
        for press, release in zip(events[::2], events[1::2], strict=True):
            keys = tuple(e["data"]["key"]["data"] for e in press.kwargs["events"])
            for item, down in ((press, True), (release, False)):
                self.assertEqual(item.args, ("input-send-event",))
                self.assertEqual(item.kwargs["events"], [
                    dict(type="key", data=dict(down=down, key=dict(type="qcode", data=code)))
                    for code in (keys if down else reversed(keys))])
            chords.append(keys)
        self.assertEqual(chords[-1], ("ret",))
        symbols = {("shift", "semicolon"): ":", ("shift", "5"): "%", ("equal",): "=",
                   ("slash",): "/", ("comma",): ",", ("minus",): "-", ("semicolon",): ";"}
        address = "".join(symbols.get(k, k[-1].upper() if len(k) == 2 else k[0]) for k in chords[:-1])
        self.assertEqual(address, button.URL)
        self.assertEqual(probe.replay.pairs, sum(map(len, chords[:-1])))
        self.assertEqual(probe.replay.sent, 124)
        self.assertEqual(probe.replay.active, 2_480_000_000)
        self.assertEqual(probe.replay.last - probe.replay.first, 2_501_000_000)
        self.assertEqual(len(probe.report["progress_ns"]), 3)
        self.assertEqual(probe.report["enter_ns"] - probe.replay.last, 174_000_000)

    def test_missing_receipt_interrupted_owner_or_hidden_address_never_gets_enter(self):
        for allowed, owners, visible, strokes, reason in [
            ([False], None, True, 0, "focus_unconfirmed"),
            ([True], [JOB, dict(JOB, pid=4)], True, 31, "owner_changed"),
            ([True], [JOB, JOB, dict(JOB, exit=0)], True, 62, "owner_changed"),
            ([True, False], None, True, 124, "delivery_unconfirmed"),
            ([True, True, False], None, True, 124, "delivery_unconfirmed"),
            ([True, True], None, False, 124, "address_unconfirmed"),
        ]:
            probe, qmp = self.navigate(Mock(side_effect=allowed), owners, typed=visible)
            self.assertEqual(qmp.call.call_count, 2 * strokes)
            self.assertEqual(probe.replay.stopped, reason)
            self.assertTrue(probe.report["input_blocked"])
            self.assertNotIn("enter_ns", probe.report)

    def test_missing_enter_receipt_cannot_authorize_a_button_press(self):
        ready = Mock(side_effect=[True, True, True, False])
        probe, qmp = self.navigate(ready)
        probe.pending = "activate"
        probe.press(qmp, "activate", Mock(), current_job=lambda: JOB)
        self.assertEqual(ready.call_args, call(3, 126))
        self.assertEqual(qmp.call.call_count, 250)
        self.assertEqual(probe.replay.stopped, "enter_unconfirmed")
        self.assertNotIn("release_ns", probe.report)

    def test_fast_receipts_allow_backlog_without_injecting_or_retrying_keys(self):
        check = TRIAL["keyboard_ready"]
        serial = Mock()
        with patch.object(page.time, "sleep"):
            serial.read_text.side_effect = [receipt(124)] * 11 + [receipt(125)]
            self.assertTrue(check("", serial, 3, 125, fast=True))
            serial.read_text.side_effect = None
            for text, target, expected in [
                (LOG, 1, True), (LOG.replace("focused=1", "focused=0"), 1, False),
                (receipt(2), 1, False), (receipt(125, lost=True), 125, False),
                (receipt(126), 125, False), (receipt(126), 126, True),
                (receipt(126).replace("protocol=0", "protocol=1"), 126, False),
                (receipt(126).replace("pid=3", "pid=7"), 126, False),
                (receipt(126)[:-1], 126, False),
                (receipt(126) + "Orbita OS panic\n", 126, False),
            ]:
                serial.read_text.return_value = text
                self.assertIs(check("", serial, 3, target, fast=True), expected)

    def test_sparse_reports_distinguish_loss_from_an_unconfirmed_tail(self):
        probe, _ = self.navigate(Mock(return_value=True))
        entered = probe.report["enter_ns"]
        probe.report.update(page=dict(upper_ns=entered + 440), button_confirmed_ns=entered + 805)
        for last, lost, js, passed in [(126, False, True, True), (126, False, False, False),
                                       (126, True, True, False), (64, False, True, False),
                                       (128, False, True, False)]:
            proof = page.delivery("", receipt(last, lost=lost), JOB)
            result = probe.replay.summary(probe.report, dict(proof, javascript_confirmed=js))
            self.assertIs(result["confirmed"], passed)
            self.assertEqual(result["undelivered_at_checkpoint"], int(lost))
            self.assertEqual(result["unconfirmed_tail"], max(0, 126-last))
            self.assertEqual(result["extra_at_checkpoint"], max(0, last-126))
            self.assertEqual(result["active_characters_per_second"], 50)
            self.assertEqual((result["first_page_upper_ns"], result["page_confirmation_ns"]), (440, 805))
            self.assertNotIn("data:text", str(result))
        with self.assertRaises(ValueError):
            probe.replay.record(1, 2, 1)
        self.assertFalse(typing.live(lambda: dict(JOB, failure={}), 3))

    def test_requires_the_reviewed_interactive_offline_profile(self):
        check = TRIAL["page_requirements"]
        args = dict(fast_typing=True, interactive_page=True, app="yandex", offline_page=True, widget_map=True,
                    widget_file=True, widget=True, first_run=True, crashpad_root=Path("pinned"), jitless=True)
        self.assertIsNone(check(SimpleNamespace(**args)))
        for key in set(args) - {"fast_typing"}:
            self.assertIsNotNone(check(SimpleNamespace(**{**args, key: False})))
        workflow = (Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release.yml").read_text()
        self.assertIn("default: false", workflow.split("      fast_typing:")[1].split("      reuse_pair:")[0])
        self.assertIn('if [[ "${{ inputs.fast_typing }}" == true ]]; then options+=(--fast-typing); fi', workflow)
