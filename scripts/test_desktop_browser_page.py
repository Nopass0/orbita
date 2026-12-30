"""Synthetic keyboard and display checks. No package, browser, account or network."""
import json
import unittest
from unittest.mock import Mock, patch
from urllib.parse import unquote

import desktop_browser_page as page
from frame_timing import Sample


JOB = dict(pid=3, mount_ms=6559)
# Five-bit rows of a small monospace control, solely for detector tests.
LETTERS = {
    "O": [14, 17, 17, 17, 17, 17, 14],
    "R": [30, 17, 17, 30, 20, 18, 17],
    "B": [30, 17, 17, 30, 17, 17, 30],
    "I": [31, 4, 4, 4, 4, 4, 31],
    "T": [31, 4, 4, 4, 4, 4, 4],
    "A": [14, 17, 17, 31, 17, 17, 17],
    "E": [31, 16, 16, 30, 16, 16, 31],
}


def frame(stage="blank", *, word="ORBITA", alice=True, title=True, edge=False,
          width=336, color=page.TEAL, panel=page.GOLD):
    rgb = bytearray(b"\xff"*(1920*1080*3))

    def paint(x, y, w, h, c=b"\x12"*3):
        for row in range(y, y+h):
            off = (1920*row+x)*3
            rgb[off:off+3*w] = c*w

    paint(494, 215, 202, 24)
    if title:
        paint(499, 219, 100, 3, b"\xff"*3)
    for x in (466, 1396):
        paint(x, 332, 2, 460)
    paint(711, 270, 4, 7)
    paint(790, 263, 300, 12, bytes((0, 76, 111)))
    paint(539, 305, 9, 10)
    paint(644, 310, 110, 2)
    if alice:
        paint(1220, 304, 13, 13, bytes((251, 95, 147)))
    paint(1244, 305, 60, 5)
    paint(1353, 306, 7, 8)
    if stage in ("blank", "badge", "still_titled"):
        paint(851, 310, 118, 2)
    if stage == "badge":
        paint(640, 303, 120, 20, b"\xd3"*3)
        paint(851, 310, 118, 2, b"\x38"*3)
    if stage in ("focused", "still_titled"):
        paint(640, 303, 120, 20, bytes((125, 170, 240)))
    if stage in ("long", "solid", "wrong-blue", "thin", "split"):
        paint(646, 304, 581, 17, bytes((51, 144, 255) if stage != "wrong-blue" else (65, 100, 202)))
        if stage != "solid":
            for x in range(650, 1223, 8):
                paint(x, 310, 5, 2 if stage == "thin" else 7, b"\xee\xf8\xff")
        if stage == "split":
            paint(640, 313, 590, 1, b"\xff"*3)
    if stage in ("typed", "short"):
        paint(637, 307, 496 if stage == "typed" else 204, 3)
    if stage == "rendered":
        paint(482, 335, 900, 486, color)
        paint(490, 343, width, 112, panel)
        for i, letter in enumerate(word):
            for y, bits in enumerate(LETTERS[letter]):
                for x in range(5):
                    if bits & (16 >> x):
                        paint(494+i*34+x*5, 353+y*5, 5, 5)
        if edge:
            paint(1040, 520, 160, 90, b"\xff"*3)
    return 1920, 1080, bytes(rgb)


class OfflinePage(unittest.TestCase):
    def test_proportional_capitals_with_overlapping_t_and_a(self):
        # First O wider than an average cell and a single-stem I.
        origins = (3, 49, 84, 117, 135, 167)
        widths = (8, 6, 6, 5, 7, 6)

        def word(text):
            ink = []
            for char, left, dx in zip(text, origins, widths):
                rows = [4]*7 if char == "I" else LETTERS[char]
                if char == "A":
                    rows = [14, 14, *rows[2:]]
                for y, bits in enumerate(rows):
                    for x in range(5):
                        if bits & (16 >> x):
                            for u in range(dx):
                                for v in range(5):
                                    ink.append((left+dx*x+u, 9+y*5+v))
            return ink

        ink = word("ORBITA")
        self.assertTrue(page._word(ink, 56))
        self.assertFalse(page._word(word("ORBETA"), 56))
        self.assertFalse(page._word(word("ORBIAT"), 56))
        self.assertFalse(page._word(ink+[(219, 19)], 56))
        self.assertFalse(page._word(ink+[(x, 14) for x in range(43, 49)], 56))

    def test_long_selection_needs_margins_and_text_across_the_field(self):
        selected = frame("long")
        self.assertEqual(page._address_after_click(selected), "selected")
        self.assertTrue(page.focused(selected))
        self.assertFalse(page._typed(selected))
        for bad in ("solid", "wrong-blue", "thin", "split"):
            self.assertFalse(page.focused(frame(bad)), bad)
        self.assertFalse(page.focused(frame("long", title=False)))

    def test_delivery_counts_are_monotone_and_only_follow_the_first_key(self):
        first = "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=0 protocol=0\r\n"
        row = "usb-strokes: pid=3 events={} delivered={}\r\n"
        log = first
        for count in page.COUNTS:
            log += row.format(count, count - 1)
        self.assertEqual(page.progress("", "", JOB), [])
        self.assertEqual(page.progress("", first, JOB), [])
        self.assertEqual(page.progress("", log, JOB)[-1], dict(events=128, delivered=127))
        two = row.format(2, 1)
        for bad in (two, first + two + two, first + two.rstrip(), first + row.format(4, 3),
                    first + row.format(2, 0), first + row.format(2, 3), first + two + row.format(4, 4),
                    first + two.replace("pid=3", "pid=2"), log + two, first + "text " + two):
            with self.assertRaises(ValueError):
                page.progress("", bad, JOB)
        with self.assertRaises(ValueError):
            page.progress(two, two + first, JOB)

    def test_single_drained_packet_needs_no_later_keystroke_or_commit(self):
        first = "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=0 protocol=0\r\n"
        read = "usb-first-read: pid=3 focused=0\r\n"
        self.assertIsNone(page.delivery("", first, JOB)["keyboard_first_read"])
        self.assertIsNone(page.delivery("", "", JOB)["keyboard_first_read"])
        for focused in (0, 1):
            line = read.replace("focused=0", f"focused={focused}")
            report = page.delivery("boot\n", "boot\n" + first + line, JOB)
            self.assertEqual(report["keyboard_first_read"], dict(state="drained", focused=bool(focused)))
            self.assertEqual(report["keyboard_progress"], [])
            self.assertEqual(report["keyboard"], page.keyboard("", first, JOB))
        next_key = "usb-strokes: pid=3 events=2 delivered=2 previous=3 focused=0 committed=1\n"
        report = page.delivery("", first + read + next_key, JOB)
        self.assertTrue(report["keyboard_progress"][0]["previous"]["committed"])
        unknown = next_key.replace("previous=3", "previous=0").replace("committed=1", "committed=0")
        self.assertIsNone(page.progress("", first + read + unknown, JOB)[0]["previous"])

    def test_first_read_must_follow_exactly_one_successful_handoff_and_precede_progress(self):
        first = "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=0 protocol=0\n"
        read = "usb-first-read: pid=3 focused=1\n"
        next_key = "usb-strokes: pid=3 events=2 delivered=2 previous=3 focused=1 committed=0\n"
        for log in (read, read + first, first + read + read, first + read.rstrip(),
                    first + "x" + read, first + read.replace("=1", "=2"),
                    first + read.replace("=3", "=03"), first + read.replace("=3", "=4"),
                    first + read.replace("=1", "=1 text=1"), first.replace("delivered=1", "delivered=0") + read,
                    first + next_key + read, first + read + next_key.replace("previous=3", "previous=2"),
                    first + read + next_key.replace("focused=1", "focused=0"),
                    first + read + next_key.split(" previous=")[0] + "\n"):
            with self.subTest(log=log), self.assertRaises(ValueError):
                page.delivery("", log, JOB)
        with self.assertRaises(ValueError):
            page.delivery(read, read + first, JOB)

    def test_preceding_packet_requires_an_observed_pair_and_a_drained_same_surface_commit(self):
        first = "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=0 protocol=0\n"
        row = "usb-strokes: pid=3 events=2 delivered=2"
        suffix = " previous=3 focused=1 committed=1\r\n"
        self.assertEqual(page.progress("", first + row + suffix, JOB)[0]["previous"],
                         dict(state="drained", focused=True, committed=True))
        for code, expected in [(1, "queued"), (2, "sent"), (3, "drained")]:
            line = f"{row} previous={code} focused=0 committed=0\n"
            self.assertEqual(page.progress("", first + line, JOB)[0]["previous"],
                             dict(state=expected, focused=False, committed=False))
        unknown = row + " previous=0 focused=0 committed=0\n"
        self.assertIsNone(page.progress("", first + unknown, JOB)[0]["previous"])
        later = row.replace("=2", "=4")
        for bad in (row + suffix.replace("=3", "=2"), row + suffix.replace("=3", "=4"),
                    row + suffix.replace("=3", "=03"), unknown.replace("focused=0", "focused=1"),
                    row + suffix.replace("committed=1", "committed=2"),
                    row + suffix.strip() + "\n", row.replace("delivered=2", "delivered=1") + suffix,
                    row + suffix + later + "\n", row + "\n" + later + suffix,
                    row + suffix + later.replace("delivered=4", "delivered=3") + suffix):
            with self.subTest(line=bad), self.assertRaises(ValueError):
                page.progress("", first + bad, JOB)

    def allow_fixture(self):
        for name, digest, sample in (
            ("ADDRESS_SHA256", page._address_digest, frame()),
            ("CENTER_SHA256", page._center_digest, frame()),
            ("BADGE_SHA256", page._address_digest, frame("badge")),
            ("BADGE_CENTER_SHA256", page._center_digest, frame("badge")),
        ):
            signature = patch.object(page, name, digest(sample))
            signature.start()
            self.addCleanup(signature.stop)

    def test_both_known_texts_are_required_before_the_center_click(self):
        self.allow_fixture()
        self.assertTrue(page.original(frame()))
        self.assertFalse(page.original(frame("no_center")))
        self.assertTrue(page.browser(frame("no_center")))
        self.assertFalse(page.original(frame("badge")))
        self.assertFalse(page.original(frame("still_titled")))
        self.assertEqual(page._center_digest(frame("still_titled")), page.CENTER_SHA256)
        self.assertNotEqual(page._address_digest(frame("still_titled")), page.ADDRESS_SHA256)

    def test_badge_and_static_title_are_never_evidence_of_editing(self):
        self.allow_fixture()
        self.assertEqual(page._address_after_click(frame("badge")), "badge")
        self.assertEqual(page._address_after_click(frame("focused")), "selected")
        for stage in ("blank", "badge", "still_titled", "short"):
            sample = frame(stage)
            self.assertFalse(page.focused(sample))
            self.assertFalse(page._typed(sample))
        self.assertIsNone(page._address_after_click(frame("badge", title=False)))
        self.assertFalse(page._typed(frame("focused")))
        self.assertTrue(page._typed(frame("typed")))

    def test_a_steady_badge_allows_only_one_location_shortcut_and_no_typing(self):
        self.allow_fixture()
        probe, qmp = page.Page(0), Mock()
        initial, badge = frame(), frame("badge")
        with patch.object(page.time, "monotonic_ns", side_effect=(5, 16)), patch.object(page.time, "sleep"):
            self.assertIsNone(probe.observe(JOB, initial, Sample(1, 2)))
            self.assertEqual(probe.observe(JOB, initial, Sample(3, 4)), "address")
            probe.press(qmp, "address", Mock(return_value=(badge, Sample(6, 7))))
            for t, shot in ((8, badge), (10, initial), (12, badge)):
                self.assertIsNone(probe.observe(JOB, shot, Sample(t, t+1)))
            self.assertEqual(probe.observe(JOB, badge, Sample(14, 15)), "focus")
            probe.press(qmp, "focus", Mock(return_value=(badge, Sample(17, 18))))
        self.assertEqual(probe.report["focus_shortcut"], "Ctrl+L")
        self.assertEqual(qmp.call.call_count, 6)
        self.assertEqual(self.chords(qmp.call.call_args_list[4:]), [("ctrl", "l")])
        for t in (19, 21, 23):
            self.assertIsNone(probe.observe(JOB, badge, Sample(t, t+1)))
        with self.assertRaises(ValueError):
            probe.press(qmp, "navigate", Mock())
        self.assertNotIn("enter_ns", probe.report)

    def chords(self, calls):
        chords = []
        for press, release in zip(calls[::2], calls[1::2], strict=True):
            codes = tuple(e["data"]["key"]["data"] for e in press.kwargs["events"])
            for action, down in ((press, True), (release, False)):
                self.assertEqual(action.args, ("input-send-event",))
                self.assertEqual(action.kwargs["events"], [
                    dict(type="key", data=dict(down=down, key=dict(type="qcode", data=c)))
                    for c in (codes if down else reversed(codes))])
            chords.append(codes)
        return chords

    def test_interrupted_chord_still_releases_key_and_modifier(self):
        qmp = Mock()
        with patch.object(page.time, "sleep", side_effect=OSError), self.assertRaises(OSError):
            page._key(qmp, "shift", "a")
        self.assertEqual(self.chords(qmp.call.call_args_list), [("shift", "a")])

    def test_two_edited_frames_do_not_authorize_enter_without_complete_live_delivery(self):
        self.allow_fixture()
        typed = frame("typed")
        for ready in (None, Mock(return_value=False), Mock(side_effect=[True, False])):
            probe, qmp = page.Page(0, ready=ready), Mock()
            probe.pending = "navigate"
            probe.owner = JOB["pid"]
            probe.report["presses"] = [{"action": "address"}, {"action": "focus"}]
            captures = Mock(side_effect=[(typed, Sample(t, t+1)) for t in (14, 18, 21, 28, 32)])
            with patch.object(page.time, "monotonic_ns", return_value=12), patch.object(page.time, "sleep"):
                probe.press(qmp, "navigate", captures)
            self.assertEqual(captures.call_count, 5)
            self.assertEqual(len(self.chords(qmp.call.call_args_list)), len(page.URL))
            self.assertFalse(probe.report["delivery_confirmed"])
            self.assertEqual(probe.result(JOB), "address_input_unconfirmed")
            self.assertNotIn("enter_ns", probe.report)

    def test_a_second_fresh_edited_frame_is_required_before_enter(self):
        self.allow_fixture()
        typed, badge = frame("typed"), frame("badge")
        for last, stale in ((badge, False), (typed, True)):
            probe, qmp = page.Page(0, ready=Mock(return_value=True)), Mock()
            probe.pending = "navigate"
            probe.owner = JOB["pid"]
            probe.report["presses"] = [{"action": "address"}, {"action": "focus"}]
            captures = Mock(side_effect=[(typed, Sample(t, t+1)) for t in (14, 18, 21, 28)]
                            + [(last, Sample(28 if stale else 31, 32))])
            with patch.object(page.time, "monotonic_ns", return_value=12), patch.object(page.time, "sleep"):
                if stale:
                    with self.assertRaises(ValueError):
                        probe.press(qmp, "navigate", captures)
                else:
                    probe.press(qmp, "navigate", captures)
                    self.assertTrue(probe.report["input_blocked"])
            self.assertNotIn("enter_ns", probe.report)
            self.assertEqual(qmp.call.call_count, 2*len(page.URL))
            self.assertEqual(captures.call_count, 5)

    def test_keyboard_handoff_is_optional_unique_bounded_and_owned(self):
        job = dict(pid=3, mount_ms=1)
        row = "usb-key: pid=3 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=0 protocol=0\r\n"
        self.assertIsNone(page.keyboard("boot\n", "boot\nfoo\n", job))
        for shown, receivers, delivered in ((0, 0, 0), (1, 0, 0), (1, 1, 0), (1, 1, 1)):
            changed = row.replace("shown=1 receivers=1 delivered=1",
                                  f"shown={shown} receivers={receivers} delivered={delivered}")
            result = page.keyboard("boot\n", "boot\n" + changed + "end", job)
            self.assertEqual(tuple(result), page.KEY_NAMES)
            self.assertEqual(result["delivered"], delivered)
        for bad in (row+row, row.strip(), "x"+row, row.replace("queued=1", "queued=32"),
                    row.replace("queued=1", "queued=0"), row.replace("shown=1", "shown=0"),
                    row.replace("receivers=1", "receivers=0"), row.replace("frames=7", "frames=0"),
                    row.replace("pid=3", "pid=03"), row.replace("pid=3", "pid=4"),
                    row.replace("parked=0", "parked=2"), row.replace("protocol=0", "protocol=-1"),
                    row.replace("frames=7", f"frames={1<<64}"), row.replace("pid=", "text=a pid=")):
            with self.assertRaises(ValueError):
                page.keyboard("", bad, job)
        for before, after, owner in ((row, row, job), ("a", row, job), ("", row, {"pid": 3})):
            with self.assertRaises(ValueError):
                page.keyboard(before, after, owner)

    def test_an_unchanged_field_retains_diagnostics_and_never_receives_enter(self):
        initial, qmp = frame(), Mock()
        self.allow_fixture()
        probe = page.Page(0)
        probe.pending = "navigate"
        probe.owner = JOB["pid"]
        probe.report["presses"] = [{"action": "address"}, {"action": "focus"}]
        captures = Mock(side_effect=[(initial, Sample(t, t+1)) for t in (14, 18, 21, 28)])
        with patch.object(page.time, "monotonic_ns", return_value=12), patch.object(page.time, "sleep"):
            probe.press(qmp, "navigate", captures)
        self.assertTrue(probe.report["input_blocked"])
        self.assertNotIn("enter_ns", probe.report)
        self.assertEqual(qmp.call.call_count, 2*len(page.URL))
        self.assertEqual(probe.result(JOB), "address_input_unconfirmed")
        with self.assertRaises(ValueError):
            probe.press(qmp, "navigate", captures)

    def test_wrong_address_never_receives_a_click(self):
        probe, qmp = page.Page(0), Mock()
        fake = frame()
        self.assertTrue(page.browser(fake))
        self.assertFalse(page.original(fake))
        for t in range(1, 12, 2):
            self.assertIsNone(probe.observe(JOB, fake, Sample(t, t+1)))
        with self.assertRaises(ValueError):
            probe.press(qmp, "address", Mock())
        qmp.call.assert_not_called()

    def test_one_click_one_location_shortcut_and_no_url_without_visible_selection(self):
        self.allow_fixture()
        probe, qmp = page.Page(0), Mock()
        initial = frame()
        def see(t, shot=initial):
            return probe.observe(JOB, shot, Sample(t, t+1))
        self.assertIsNone(see(1))
        self.assertEqual(see(3), "address")
        with patch.object(page.time, "monotonic_ns", return_value=5), patch.object(page.time, "sleep"):
            probe.press(qmp, "address", Mock(return_value=(initial, Sample(6, 7))))
        self.assertIsNone(see(8))
        self.assertIsNone(see(10, frame("focused")))
        self.assertIsNone(see(12))
        self.assertEqual(see(14), "focus")
        with patch.object(page.time, "monotonic_ns", return_value=16), patch.object(page.time, "sleep"):
            probe.press(qmp, "focus", Mock(return_value=(initial, Sample(17, 18))))
        for t in range(19, 40, 2):
            self.assertIsNone(see(t))
        for name in page.ACTIONS:
            with self.assertRaises(ValueError):
                probe.press(qmp, name, Mock())
        self.assertEqual(len(qmp.call.call_args_list), 6)
        self.assertEqual(probe.report["focus_shortcut"], "Ctrl+L")
        self.assertEqual(probe.result(JOB), "offline_page_unconfirmed")

    def test_interrupted_click_releases_the_button_and_cannot_repeat(self):
        self.allow_fixture()
        probe, qmp = page.Page(0), Mock()
        initial = frame()
        probe.observe(JOB, initial, Sample(1, 2))
        self.assertEqual(probe.observe(JOB, initial, Sample(3, 4)), "address")
        with patch.object(page, "move_pointer"), patch.object(page.time, "sleep", side_effect=OSError):
            with self.assertRaises(OSError):
                probe.press(qmp, "address", Mock())
        self.assertEqual([c.kwargs["events"][0]["data"]["down"]
                          for c in qmp.call.call_args_list], [True, False])
        with self.assertRaises(ValueError):
            probe.observe(JOB, initial, Sample(7, 8))
        with self.assertRaises(ValueError):
            probe.press(qmp, "address", Mock())


    def test_distinct_visual_states_and_actual_glyphs(self):
        self.assertTrue(page.browser(frame()))
        for invalid in (dict(alice=False), dict(title=False)):
            self.assertFalse(page.browser(frame(**invalid)))
        self.assertTrue(page.focused(frame("focused")))
        self.assertFalse(page.focused(frame()))
        self.assertFalse(page.focused(frame("typed")))
        self.assertEqual(page.rendered(frame("rendered")), (490, 343, 336, 112))
        for kwargs in (dict(word=""), dict(word="ORBETA"), dict(word="ORBIT"),
                       dict(color=b"\xff"*3), dict(panel=page.TEAL), dict(width=286),
                       dict(edge=True), dict(title=False)):
            with self.subTest(kwargs=kwargs):
                self.assertIsNone(page.rendered(frame("rendered", **kwargs)))
        for state in ("blank", "focused", "typed"):
            self.assertIsNone(page.rendered(frame(state)))
        for detect in (page.browser, page.focused, page.rendered):
            with self.assertRaises(ValueError):
                detect((1920, 1080, b""))

    def test_no_blind_input_on_replayed_incomplete_or_foreign_controls(self):
        self.allow_fixture()
        probe = page.Page(10)
        qmp = Mock()
        initial = frame()
        self.assertIsNone(probe.observe({}, initial, Sample(12, 14)))
        self.assertIsNone(probe.observe(JOB, initial, Sample(15, 16)))
        with self.assertRaises(ValueError):
            probe.observe(JOB, initial, Sample(15, 16))
        self.assertIsNone(probe.observe(JOB, frame(alice=False), Sample(17, 18)))
        self.assertIsNone(probe.observe(JOB, initial, Sample(19, 20)))
        with self.assertRaises(ValueError):
            probe.observe(dict(JOB, pid=4), initial, Sample(21, 22))
        self.assertIsNone(probe.observe(dict(JOB, exit=1), initial, Sample(23, 24)))
        with self.assertRaises(ValueError):
            probe.press(qmp, "focus", Mock())
        qmp.call.assert_not_called()
        self.assertNotEqual(probe.result(JOB), "offline_page_rendered")

    def test_one_address_click_then_keyboard_and_two_confirmations_for_each_phase(self):
        self.allow_fixture()
        ready = Mock(return_value=True)
        probe, qmp = page.Page(100, ready=ready), Mock()
        capture = Mock(side_effect=[(frame("focused"), Sample(122, 124)),
                                    (frame("focused"), Sample(147, 149)),
                                    (frame("typed"), Sample(181, 182)),
                                    (frame("typed"), Sample(184, 185)),
                                    (frame("typed"), Sample(187, 188)),
                                    (frame("typed"), Sample(190, 195)),
                                    (frame("typed"), Sample(196, 198)),
                                    (frame(), Sample(210, 215))])
        with patch.object(page.time, "monotonic_ns", side_effect=(121, 146, 180, 200)), \
                patch.object(page.time, "sleep"):
            for t, stage, action in ((100, "blank", "address"), (125, "focused", "focus"),
                                     (150, "focused", "navigate")):
                shot = frame(stage)
                self.assertIsNone(probe.observe(JOB, shot, Sample(t+5, t+10)))
                self.assertEqual(probe.observe(JOB, shot, Sample(t+15, t+20)), action)
                with self.assertRaises(ValueError):
                    probe.observe(JOB, shot, Sample(t+21, t+22))
                probe.press(qmp, action, capture)
                with self.assertRaises(ValueError):
                    probe.press(qmp, action, capture)
        self.assertEqual([c.args[0] for c in capture.call_args_list],
                         ["address", "focus", None, None, None, "typed", None, "navigate"])
        self.assertEqual(probe.report["typed_ns"], 98)
        self.assertEqual(probe.report["address_target"], "center")
        self.assertEqual(probe.report["focus_shortcut"], "Ctrl+A")
        self.assertEqual(probe.report["progress_ns"], [82, 85, 88])
        self.assertTrue(probe.report["delivery_confirmed"])
        self.assertEqual([c.args for c in ready.call_args_list], [(3, 125)]*2)
        pointer = qmp.call.call_args_list[:4]
        self.assertTrue(all(c.args == ("input-send-event",) for c in pointer))
        self.assertEqual(pointer[0].kwargs["events"],
                         [dict(type="abs", data=dict(axis=axis, value=round(v*32767/limit)))
                          for axis, v, limit in (("x", 907, 1920), ("y", 313, 1080))])
        for c, down in zip(pointer[1:3], [True, False], strict=True):
            self.assertEqual(c.kwargs["events"], [dict(type="btn", data=dict(button="left", down=down))])
        chords = self.chords(qmp.call.call_args_list[4:])
        self.assertEqual((chords[0], chords[-1]), (("ctrl", "a"), ("ret",)))
        punctuation = {("shift", "semicolon"): ":", ("shift", "5"): "%", ("equal",): "=",
                       ("slash",): "/", ("comma",): ",", ("minus",): "-", ("semicolon",): ";"}
        decoded = "".join(punctuation.get(c, c[-1].upper() if len(c) == 2 else c[0])
                          for c in chords[1:-1])
        self.assertEqual(unquote(decoded), "data:text/html,<body bgcolor=teal><pre "
                         "style=background:gold;width:6em;height:2em;margin:0;font-size:56px>ORBITA")
        final = frame("rendered")
        probe.observe(JOB, final, Sample(220, 225))
        self.assertFalse(probe.report["rendered"])
        probe.observe(JOB, frame(), Sample(230, 235))
        probe.observe(JOB, final, Sample(240, 245))
        self.assertFalse(probe.report["rendered"])
        probe.observe(JOB, final, Sample(250, 255))
        self.assertEqual(probe.result(JOB), "offline_page_rendered")
        self.assertEqual(probe.report["page"]["upper_ns"], 145)
        self.assertEqual(probe.report["confirmed_ns"], 155)
        self.assertEqual(probe.result(dict(JOB, exit=0)), "browser_exited")
        self.assertEqual(probe.result(dict(JOB, failure={})), "browser_exited")
        json.dumps(probe.report)
