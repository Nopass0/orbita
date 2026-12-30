"""Offline gesture timing and proof separation. No guest binary or live session."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import desktop_usb_index as index
import desktop_usb_pairs as pairs
import frame_timing as timing
import telegram_short_public as public
import telegram_short_response as proof
from test_telegram_short import API, BOX, Fixture, OPTIONS, scene
from test_qemu_desktop_usb import BOOT, OPEN


BASE = BOOT + OPEN
FIRST = ("usb-input: pid=2 release=1 at_press=9 at_release=10 first_commit=11 accepted_commit=12 "
         "release_read_ns=60 release_commit_ns=270 release_accepted_ns=280 possible_animation=1\r\n")
SECOND = ("usb-input: pid=2 release=2 at_press=24 at_release=26 first_commit=27 accepted_commit=27 "
          "release_read_ns=95 release_commit_ns=317 release_accepted_ns=398 possible_animation=1\n")


class Trial(Fixture):
    def current(self):
        self.time += 1000
        return BASE + FIRST * (len(self.events) >= 4) + SECOND * (len(self.events) >= 6)

    def complete(self):
        self.probe = proof.Probe(self, self.out, self.capture, self.current, OPTIONS)
        self.run()
        assert self.events == [True, False]*3
        row = self.probe.report()
        client = API["CLIENT"]
        end = 7 + (client["SYSTEM"][0] - 1) // 4096
        fat = dict(first_data_lba=3872, sectors_per_cluster=8, archive=[7, end],
                   program=[end+1, end+1 + (client["PROGRAM"][0] - 1) // 4096])
        row.update(API["USB"]["result"](BOOT, self.current(), .25, 512,
                                        run_button=True, full_system=True, usb_input=True),
                   settings_clicks=1, common_fat=fat, topology=pairs.topology(1),
                   efi_sha256="a"*64, system_files=index.metadata(client, False))
        row[proof.KEY] = self.probe.response(self.current(), 2)
        return row


def completed(path):
    return Trial(path, ["welcome"]*4 + ["slide"] + ["form"]*3 + ["cursor"]*2 + ["sheet"]*3).complete()


class Response(unittest.TestCase):
    def test_two_events_must_follow_their_gestures_and_share_the_original_owner(self):
        parse = proof.guests
        samples = parse(BASE, BASE+FIRST, BASE+FIRST+SECOND, 2)
        self.assertEqual(samples["start"]["release_read_ns"], 60)
        self.assertEqual(samples["settings"]["accepted_commit"], 27)
        for a, b in [("", SECOND), (FIRST, ""), (FIRST, FIRST), (SECOND, FIRST),
                     (FIRST+SECOND, ""), (FIRST*2, SECOND),
                     (FIRST, SECOND.replace("pid=2", "pid=4")),
                     (FIRST, SECOND.replace("at_press=24", "at_press=11")),
                     (FIRST, SECOND.replace("commit=27", "commit=23")),
                     (FIRST, SECOND.replace("ns=95", "ns=350")),
                     (FIRST, SECOND.replace("possible_animation=1", "possible_animation=0")),
                     (FIRST, SECOND[:-1]), (FIRST, SECOND.replace("ns=95", "ns=095"))]:
            with self.assertRaises(ValueError):
                parse(BASE, BASE+a, BASE+a+b, 2)
        with self.assertRaises(ValueError):
            parse(BASE+FIRST, BASE+FIRST*2, BASE+FIRST*2+SECOND, 2)
        with self.assertRaises(ValueError):
            API["USB"]["result"](BOOT, BASE+FIRST, .25, 512, run_button=True, full_system=True)

    def test_no_animation_cursor_or_single_side_can_replace_both_flanks(self):
        welcome, cursor, sheet = scene("welcome"), scene("cursor"), scene("sheet")
        self.assertTrue(proof.changed("start", welcome, scene("slide"), BOX))
        self.assertTrue(proof.changed("settings", cursor, sheet, BOX))
        for kind in ("pulse", "animate", "form", "duplicate", "cursor"):
            self.assertFalse(proof.changed("settings", cursor, scene(kind), BOX))
        self.assertFalse(proof.changed("start", welcome, welcome, BOX))
        for name, old, new in [("start", welcome, scene("slide")), ("settings", cursor, sheet)]:
            for y in range(BOX.top, BOX.top+350):
                left = y*1920*3
                right = left + BOX.x*3
                new[2][left:right] = old[2][left:right]
            self.assertFalse(proof.changed(name, old, new, BOX))

    def test_full_run_keeps_real_controls_and_clock_domains_distinct(self):
        with TemporaryDirectory() as root:
            row = completed(Path(root))
            checked = public.public(row, done=True)
            guest, values = proof.check(checked)
            self.assertEqual(guest["start"]["first_commit"], 11)
            self.assertLess(values[proof.EARLY[0]], row["host_observed_ns"]["start_release_to_form"])
            self.assertEqual(values[proof.EARLY[1]], row["host_observed_ns"]["settings_release_to_sheet"])
            report = API["summary"]([row]*3, OPTIONS, False, input_profile=True)
            data = report[proof.KEY]
            self.assertEqual(data["guest"]["start"]["read_commit_ns"]["samples"], [210]*3)
            self.assertEqual(data["guest"]["settings"]["commit_accepted_ns"]["median"], 81)
            self.assertEqual(data["possible_animation"], 1)
            with self.assertRaises(ValueError):
                API["summary"]([row], OPTIONS, False)
            control = {k: v for k, v in row.items() if k != proof.KEY}
            with self.assertRaises(ValueError):
                API["summary"]([row, control], OPTIONS, False, input_profile=True)
            for path, value in [(("guest", "start", "extra"), "private"),
                                (("guest", "start", "release_read_ns"), True),
                                (("host_observed_ns", proof.EARLY[0]), 300),
                                ((timing.KEY, "events", proof.EARLY[0], "lower_ns"), False)]:
                bad = deepcopy(row)
                item = bad[proof.KEY]
                for field in path[:-1]:
                    item = item[field]
                item[path[-1]] = value
                with self.assertRaises(ValueError):
                    public.public(bad, done=True)

    def test_export_replays_private_region_checks_but_never_publishes_probes(self):
        with TemporaryDirectory() as root:
            source, target = Path(root)/"run-1", Path(root)/"public"
            source.mkdir()
            target.mkdir()
            row = completed(source)
            read = public.gui["read_ppm"]

            def frame(path):
                return read(path) if path.stat().st_size > 30 else scene(path.read_text())

            def convert(args, **kwargs):
                Path(args[-1]).touch()

            with patch.dict(public.gui, read_ppm=frame), patch.object(public.subprocess, "run", convert):
                events = row[timing.KEY]["events"]
                public.images(source, target, events, row[proof.KEY])
                self.assertEqual({p.stem for p in target.iterdir()}, set(events))
                path = source / f"short-{proof.EARLY[0]}.ppm"
                path.write_text("welcome")
                with self.assertRaises(ValueError):
                    public.images(source, target, events, row[proof.KEY])


if __name__ == "__main__":
    unittest.main()
