"""No QEMU, guest binary, disk tools, or reference screenshots required."""
from copy import deepcopy
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import desktop_usb_index as index
import desktop_usb_pairs as pairs
import elf_telegram as tg
import frame_timing as timing
import telegram_short_input as short
import telegram_short_view as view
from test_qemu_desktop_usb import BOOT, OPEN


API = runpy.run_path(str(Path(__file__).with_name("qemu-telegram-short.py")))
OPTIONS = short.config(65, 25, 80)
BOX = view.Box(927, 660, 461, 1392, 259)


def scene(kind):
    x, y, left, right, top = BOX
    rgb = bytearray(1920 * 1080 * 3)
    white, blue, grey, black = ((255, 255, 255), (39, 139, 227), (140,)*3, (33,)*3)

    def rect(x, y, w, h, color):
        line = bytes(color) * w
        for r in range(y, y+h):
            i = (1920*r+x)*3
            rgb[i:i+len(line)] = line

    rect(left, top, right-left+1, 571, white)
    if kind == "welcome":
        rect(left, top, right-left+1, 175, blue)
        rect(x-144, y-20, 288, 41, blue)
    elif kind == "sheet":
        rect(left, top, right-left+1, 571, grey)
        rect(x-205, top+10, 410, 540, white)
        rect(x-141, top+49, 110, 6, black)
        for offset in (94, 145):
            rect(x+67, top+offset, 85, 7, blue)
    else:
        row, col = top + (77 if kind == "slide" else 25), right - 56
        rect(col-28, row-3, 57, 7, blue)
        rect(left+20, row, 13, 1, grey)
        for n in range(7):
            for sign in (-1, 1):
                rect(left+20+n, row+sign*n, 1, 1, grey)
        rect(x-126, y-110, 252, 10, black)
        for offset in (-71, -47, -2):
            rect(x-115, y+offset, 230, 8, black)
        if kind != "incomplete":
            rect(x-86, y+44, 172, 9, blue)
        if kind == "old":
            rect(x-144, y-20, 288, 41, blue)
        if kind == "animate":
            rect(x-30, y-240, 66, 66, black)
        if kind == "pulse":
            rect(col-1, row, 9, 17, black)
        if kind in ("cursor", "form", "animate", "duplicate"):
            targets = [(col, row)] if kind == "cursor" else [(x, y)]
            if kind == "duplicate":
                targets.append((col, row))
            for cx, cy in targets:
                rect(cx-1, cy, 2, 19, black)
                rect(cx+1, cy+7, 5, 7, white)
                for n in range(17):
                    rect(cx+n, cy+n, 1, 2, black)
                rect(cx+7, cy+17, 2, 4, black)
    return 1920, 1080, rgb


class Fixture:
    def __init__(self, out, scenes):
        self.out, self.scenes = out, iter(scenes)
        self.time, self.events, self.held = short.MS, [], False
        self.probe = short.Probe(self, out, self.capture, self.current, OPTIONS)

    def current(self):
        self.time += 1000
        return "window"

    def monotonic_ns(self):
        return self.time

    def sleep(self, delay):
        self.time += round(delay * 1e9)

    def call(self, name, *, events):
        assert name == "input-send-event"
        for item in events:
            if item["type"] == "btn":
                assert item["data"]["button"] == "left"
                self.held = item["data"]["down"]
                self.events.append(self.held)
        self.time += short.MS

    def capture(self, name, *, timed, settle):
        assert not self.held and timed and not settle
        label = next(self.scenes, None)
        if not label:
            self.time += 13_000 * short.MS
            label = "animate"
        (self.out / f"short-{name}.ppm").write_text(label)
        start = self.time
        self.time += 46 * short.MS
        return scene(label), timing.Sample(start, start + 4*short.MS)

    def run(self):
        with patch.object(short, "time", self):
            return self.probe.run((10, 10), lambda _: None, "window")


class Short(unittest.TestCase):
    def test_visual_milestones(self):
        welcome = scene("welcome")
        self.assertEqual(view.surface(welcome, tg.welcome_button(welcome)), BOX)
        self.assertFalse(view.navigation(welcome, BOX))
        self.assertTrue(view.navigation(scene("slide"), BOX))
        for kind in ("welcome", "slide", "old", "incomplete", "sheet"):
            self.assertFalse(view.form(scene(kind), BOX))
        form = scene("form")
        anchor = view.form(form, BOX)
        self.assertTrue(anchor)
        for kind in ("animate", "pulse", "duplicate"):
            self.assertFalse(view.cursor(form, scene(kind), BOX, anchor))
        self.assertTrue(view.cursor(form, scene("cursor"), BOX, anchor))
        self.assertFalse(view.panel(form, BOX))
        self.assertTrue(view.panel(scene("sheet"), BOX))

    def test_short_gestures_and_distinct_observations(self):
        stages = ["welcome"]*3 + ["slide", "form", "incomplete"] + ["form"]*3
        with TemporaryDirectory() as tmp:
            fixture = Fixture(Path(tmp), stages + ["animate", "cursor"] + ["sheet"]*3)
            self.assertGreater(fixture.run(), .04)
            report = fixture.probe.report()
            scalar = short.check(report)
            self.assertEqual(fixture.events, [True, False]*3)
            self.assertEqual(scalar["start_hold"], 66 * short.MS)
            self.assertLess(scalar["start_release_to_navigation"], scalar["start_release_to_form"])
            self.assertEqual(scalar["start_release_to_form"], 143 * short.MS + 4000)
            self.assertEqual(scalar["move_to_settings_cursor"], 51 * short.MS + 2000)
            for action in short.EVENTS:
                self.assertTrue(fixture.probe.path(action).exists())
            for key in ("start_hold", "start_release_to_navigation", "move_to_settings_cursor"):
                bad = deepcopy(report)
                bad["host_observed_ns"][key] = 900 * short.MS
                with self.assertRaises(ValueError):
                    short.check(bad)

    def test_animation_cannot_trigger_settings_if_pointer_never_arrives(self):
        with TemporaryDirectory() as tmp:
            fixture = Fixture(Path(tmp), ["welcome"]*3 + ["form"]*3 + ["animate"])
            with self.assertRaises(TimeoutError):
                fixture.run()
            self.assertEqual(fixture.events, [True, False]*2)
            self.assertEqual(fixture.probe.stage, "move_to_settings_cursor")
            self.assertEqual(fixture.probe.path("start_release_to_form").read_text(), "form")
            self.assertEqual(fixture.probe.path("start_release_to_navigation").read_text(), "form")
            for slot in ("probe-0", "probe-1"):
                self.assertEqual(fixture.probe.path(slot).read_text(), "animate")

    def test_limits_and_stretched_gesture(self):
        for args in ((39, 25, 80), (101, 25, 80), (65, 0, 80), (65, 25, 0), (True, 25, 80)):
            with self.assertRaises(ValueError):
                short.config(*args)
        fixture = Fixture(None, [])
        with patch.object(fixture, "sleep", lambda _: setattr(fixture, "time", 999 * short.MS)):
            with self.assertRaises(TimeoutError):
                fixture.run()
        self.assertEqual(fixture.events, [True, False])

    def test_aggregate_requires_identical_launch_and_proof_mode(self):
        with TemporaryDirectory() as tmp:
            fixture = Fixture(Path(tmp), ["welcome"]*3 + ["form"]*3 + ["cursor"] + ["sheet"]*3)
            fixture.run()
            row = fixture.probe.report()
        client = API["CLIENT"]
        end = 7 + (client["SYSTEM"][0] - 1) // 4096
        fat = dict(first_data_lba=3872, sectors_per_cluster=8, archive=[7, end],
                   program=[end+1, end+1 + (client["PROGRAM"][0] - 1) // 4096])
        row.update(API["USB"]["result"](BOOT, BOOT+OPEN, .25, 512, run_button=True, full_system=True),
                   settings_clicks=1, common_fat=fat, topology=pairs.topology(1),
                   efi_sha256="a"*64, system_files=index.metadata(client, False))
        summary = API["summary"]
        aggregate = summary([row, row], OPTIONS, False)
        self.assertEqual(aggregate["host_observed_ns"]["start_hold"]["mad"], 0)
        for change in (dict(guest_start={}), dict(efi_sha256="b"*64), dict(settings_clicks=2),
                       dict(settings=short.config(55, 25, 80)), dict(network=True)):
            with self.assertRaises(ValueError):
                summary([row, {**row, **change}], OPTIONS, False)


if __name__ == "__main__":
    unittest.main()
