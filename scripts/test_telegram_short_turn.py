"""Offline paired boot dispatch, proof validation and publication limits."""
import argparse
from copy import deepcopy
from hashlib import sha256
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import telegram_short_public as public
import telegram_short_response as response
import telegram_short_turn as turn
from test_desktop_usb_profile import BIG
from test_qemu_desktop_usb import BOOT
from test_telegram_short import Fixture, scene
from test_telegram_short_response import BASE, FIRST, SECOND, completed


PRESS = "button-turn: pid=2 down=1 to_poll_us=23 poll_us=87\r\n"
RELEASE = "button-turn: pid=2 down=0 to_poll_us=19 poll_us=71\n"
A, B = turn.CONTROL, turn.TURN


def row(template, name):
    started = BASE + BIG
    events = (PRESS + RELEASE) if name == B else ""
    middle = started + events + FIRST
    after = middle + SECOND + events
    value = deepcopy(template)
    value.update(public.API["USB"]["result"](BOOT, after, .25, 512, run_button=True, full_system=True,
                                             usb_profile=True, usb_input=True))
    value.update(efi_sha256=sha256(name.encode()).hexdigest(), private="unused",
                 button_turn=response.turns(started, middle, after, 2))
    return value


class Turn(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.source = Path(temp.name)
        cls.template = completed(cls.source)

    def test_markers_are_bound_to_pid_order_and_the_correct_gesture(self):
        result = row(self.template, B)["button_turn"]
        self.assertEqual(result["start"]["release"], dict(to_poll_us=19, poll_us=71))
        self.assertEqual(result["settings"]["press"], dict(to_poll_us=23, poll_us=87))
        self.assertEqual(response.turns(BASE, BASE+FIRST, BASE+FIRST+SECOND+RELEASE, 2)["start"], {})
        for bad in (PRESS*2, RELEASE+PRESS, RELEASE[:-1], RELEASE.replace("pid=2", "pid=3"),
                    PRESS.replace("23", str(2**64)), PRESS.replace("87", "087"), PRESS.replace("1 ", "2 ")):
            with self.assertRaises(ValueError):
                response.turns(BASE, BASE+FIRST, BASE+FIRST+SECOND+bad, 2)
        with self.assertRaises(ValueError):
            response.turns(BASE+PRESS, BASE+PRESS+FIRST, BASE+PRESS+FIRST+SECOND, 2)
        with self.assertRaises(ValueError):
            turn.check_turns(result, A)
        result["start"]["press"]["to_poll_us"] = True
        with self.assertRaises(ValueError):
            turn.check_turns(result, B)

    def test_combined_observers_share_the_actual_gesture_sequence(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            serial = root/"serial.log"
            serial.write_text(BOOT)

            class Session(Fixture):
                def call(self, name, *, events):
                    super().call(name, events=events)
                    count = len(self.events)
                    if count >= 2:
                        serial.write_text(BASE + BIG + (PRESS + RELEASE + FIRST)*(count >= 4)
                                          + (PRESS + RELEASE + SECOND)*(count >= 6))

            qmp = Session(root, ["welcome"]*4 + ["slide"] + ["form"]*3 + ["cursor"]*2 + ["sheet"]*3)
            exercise = turn.API["exercise"]
            env = exercise.__globals__
            stats = iter([(0, 0), (64 << 20, 100)])
            with patch.dict(env, actions=lambda *args: (None, None, qmp.capture, None)), \
                    patch.dict(env["USB"], select=lambda *a, **kw: (BOOT, (10, 10))), \
                    patch.dict(env["CLIENT"], media_stats=lambda *a, **kw: next(stats),
                               check_media=lambda *a, **kw: None), \
                    patch.dict(env["BUILD"], require_archive_only=lambda _: None), \
                    patch.object(env["short"], "time", qmp), patch.object(env["desktop_usb"], "partition"), \
                    patch.object(env["index"], "allocation", return_value=self.template["common_fat"]), \
                    patch.object(env["pairs"], "confirm", return_value=self.template["topology"]):
                exercise(qmp, root, root, None, public.SETTINGS, "a"*64, True, input_profile=True)
            self.assertEqual(qmp.events, [True, False]*3)
            recorded = public.read(root/"short.json")
            self.assertEqual(recorded["button_turn"], row(self.template, B)["button_turn"])
            self.assertEqual(recorded["guest_start"]["submitted_us"], 145)
            self.assertEqual(recorded[response.KEY]["guest"]["settings"]["release_read_ns"], 95)
            with self.assertRaises(ValueError):
                public.public(recorded, done=True)

    def test_signed_paired_deltas_have_no_trimming_and_no_clock_conversion(self):
        rows = {name: [row(self.template, name) for _ in range(3)] for name in (A, B)}
        for item, change in zip(rows[B], (-4, 10, -3), strict=True):
            item["guest_start"]["handoff_us"] += change
            item["guest_start"]["submitted_us"] += change
            item[response.KEY]["guest"]["start"]["release_read_ns"] -= change
        report = turn.compare(rows)
        delta = report["turn_minus_control"]
        self.assertEqual(delta["guest_start_us"]["submitted_us"]["samples"], [-4, 10, -3])
        self.assertEqual(delta["start_guest_ns"]["release_read_ns"]["median"], 3)
        self.assertTrue(report["all_releases_routed"])
        del rows[B][1]["button_turn"]["settings"]["release"]
        report = turn.compare(rows)
        self.assertEqual(report["release_polls"], dict(start=3, settings=2))
        self.assertFalse(report["all_releases_routed"])
        for key, replacement in [("efi_sha256", rows[A][0]["efi_sha256"]), ("device_writes", 1),
                                 ("button_turn", {"private": "unused"}), ("guest_start", {})]:
            bad = deepcopy(rows)
            for value in bad[B]:
                value[key] = replacement
            with self.assertRaises(ValueError):
                turn.compare(bad)
        for value in rows[B]:
            value["common_fat"]["first_data_lba"] += 8
        with self.assertRaises(ValueError):
            turn.compare(rows)
        rows[B].pop()
        with self.assertRaises(ValueError):
            turn.compare(rows)

    def test_frame_handoff_keeps_input_polling_out_of_the_comparison(self):
        control, trial = turn.FRAME
        rows = {name: [row(self.template, name) for _ in range(3)] for name in turn.FRAME}
        report = turn.compare(rows, turn.FRAME)
        self.assertEqual(report["order"][1], (trial, control))
        self.assertEqual(report["frame_minus_control"]["settings_guest_ns"]["commit_accepted_ns"]["median"], 0)
        self.assertNotIn("release_polls", report)
        rows[trial][1]["button_turn"] = row(self.template, B)["button_turn"]
        with self.assertRaises(ValueError):
            turn.compare(rows, turn.FRAME)
        with self.assertRaises(ValueError):
            turn.run(argparse.Namespace(usb_profile=False, frame_turn=True))

    def test_production_pair_has_no_guest_measurements_or_injected_early_launch(self):
        control, candidate = turn.PRODUCTION
        self.assertEqual([n for _, n, _ in turn.boots(turn.PRODUCTION)],
                         [control, candidate, candidate, control, control, candidate])
        with self.assertRaises(ValueError):
            turn.order((A, candidate))
        rows = {}
        for name in (control, candidate):
            sample = deepcopy(self.template)
            sample.pop(response.KEY)
            sample.update(efi_sha256=sha256(name.encode()).hexdigest(),
                          device_reads_after_selection_bytes=160 << 20,
                          device_read_operations_after_selection=410 if name == control else 370)
            rows[name] = [deepcopy(sample) for _ in range(3)]
        result = turn.compare(rows, turn.PRODUCTION)
        changes = result["combined_minus_control"]
        self.assertEqual(changes["device"]["operations"]["samples"], [-40] * 3)
        self.assertEqual(changes["host_observed_ns"]["run_release_to_welcome"]["median"], 0)
        self.assertNotIn("guest_start", result["variants"][control])
        self.assertNotIn("release_polls", result)
        with self.assertRaises(ValueError):
            turn.compare(rows)
        for change in ({"button_turn": {}}, {response.KEY: {}}, {"guest_start": {}},
                       {"device_reads_after_selection_bytes": 1}, {"device_writes": 1},
                       {"device_read_operations_after_selection": True}, {"network": True},
                       {"efi_sha256": rows[control][0]["efi_sha256"]}):
            bad = deepcopy(rows)
            bad[candidate][1].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                turn.compare(bad, turn.PRODUCTION)

    def test_combined_build_does_not_enable_profiling_or_preparation(self):
        import tomllib
        root = Path(__file__).resolve().parents[1]
        config = tomllib.loads((root / "crates/orbita-kernel/Cargo.toml").read_text())["features"]
        self.assertEqual(config["desktop-usb-combined"],
                         ["desktop-usb-fast", "desktop-r128-seq", "desktop-worker-series", "desktop-input-turn"])
        steps = (root / ".github/workflows/source-desktop.yml").read_text().split("      - name: ")
        build, = [s for s in steps if s.startswith("Build ordinary and combined short-click")]
        for key in ("desktop-usb-fast", "desktop-usb-combined", "fast-short-combined"):
            self.assertIn(key, build)
        for key in ("desktop-usb-profile", "desktop-usb-input", "test-kit", "test-source"):
            self.assertNotIn(key, build)
        launch, = [s for s in steps if s.startswith("Measure ordinary and combined kernels")]
        self.assertIn("--production", launch)
        self.assertNotIn("--record", launch)
        for step in steps:
            if step.startswith(("Build ordinary desktop", "Compare six fresh", "Collect paired", "Save only public")):
                self.assertIn("inputs.release_pair != 'fast-short-combined'", step.splitlines()[1])

    def test_order_first_pair_only_and_partial_failure(self):
        reader = public.gui["read_ppm"]

        def read(path):
            if path.stat().st_size > 30:
                return reader(path)
            frame = scene(path.read_text())
            if path.parent.name.endswith(candidate) and path.read_text() == "welcome":
                frame[2][0] ^= 1
            return frame

        for limit, pair in ((6, turn.PROFILED), (3, turn.PROFILED), (6, turn.PRODUCTION),
                            (3, turn.PRODUCTION), (6, turn.FRAME), (3, turn.FRAME)):
            control, candidate = pair
            measured = pair != turn.PRODUCTION
            with self.subTest(limit=limit, pair=pair), TemporaryDirectory() as tmp:
                root = Path(tmp)
                args = argparse.Namespace(efi=root/control, turn_efi=root/candidate, usb_profile=measured,
                                          frame_turn=pair == turn.FRAME,
                                          out=root/"raw", public=root/"public")
                for path in (args.efi, args.turn_efi):
                    path.write_text(path.name)
                calls, exports = [], []

                def trial(sample, settings):
                    self.assertIs(sample.usb_profile, measured)
                    self.assertIs(sample.input_profile, measured)
                    self.assertEqual(settings, public.SETTINGS)
                    self.assertFalse(sample.out.exists())
                    self.assertFalse(exports)
                    if len(calls) == limit:
                        raise TimeoutError("private failure")
                    name = sample.efi.name
                    calls.append(name)
                    sample.out.mkdir()
                    for path in self.source.glob("short-*.ppm"):
                        os.link(path, sample.out/path.name)
                    (sample.out/"serial.log").write_text("private")
                    if measured:
                        value = row(self.template, name)
                    else:
                        value = deepcopy(self.template)
                        value.pop(response.KEY)
                        value.update(efi_sha256=sha256(name.encode()).hexdigest(),
                                     device_reads_after_selection_bytes=160 << 20,
                                     device_read_operations_after_selection=400)
                    public.API["write"](sample.out, "short.json", value)
                    return value

                def encode(argv, **kwargs):
                    output = Path(argv[-1])
                    exports.append(output)
                    output.touch()

                with patch.dict(turn.API, trial=trial), patch.object(turn, "verify_loader"), \
                        patch.dict(public.gui, read_ppm=read), patch.object(public.subprocess, "run", encode):
                    if limit == 6:
                        self.assertEqual(turn.run(args)["pairs"], 3)
                    else:
                        with self.assertRaises(TimeoutError):
                            turn.run(args)
                self.assertEqual(calls, [control, candidate, candidate, control, control, candidate][:limit])
                self.assertEqual(len(list(args.public.glob("pair-*.json"))), limit)
                frames = public.read(args.public/"frames.json")
                self.assertEqual(len(frames), len(exports))
                self.assertTrue(0 < len(frames) < 8)
                self.assertEqual(set(args.public.rglob("*.png")), set(exports))
                self.assertEqual({p.parent.name for p in exports}, {"first-" + control, "first-" + candidate})
                self.assertFalse(list(args.public.rglob("*.log")))
                self.assertFalse(list(args.public.rglob("*.ppm")))
                self.assertEqual((args.public/"failed.json").exists(), limit != 6)
                self.assertEqual((args.public/"summary.json").exists(), limit == 6)
                for path in args.public.glob("*.json"):
                    self.assertNotIn("unused", json.dumps(public.read(path)))

    def test_workflow_keeps_old_single_build_and_limits_uploads(self):
        path = Path(__file__).resolve().parents[1]/".github/workflows/source-desktop.yml"
        text = path.read_text()
        steps = text.split("      - name: ")

        def step(name):
            match, = [s for s in steps if s.startswith(name)]
            return match

        self.assertIn("fast-short-input-turn, fast-short-response,", text)
        self.assertIn("|fast-short-input-turn|fast-short-response|", step("Install test tools"))
        build = step("Build matched short-click")
        self.assertIn('for variant in fast-short-response "$RELEASE_PAIR"', build)
        self.assertIn("== fast-short-frame-turn ]]; then features+=,desktop-frame-turn", build)
        self.assertIn("desktop-usb-fast,desktop-usb-input,desktop-usb-profile", build)
        self.assertIn("== fast-short-input-turn ]]; then features+=,desktop-input-turn", build)
        self.assertNotIn("test-kit", build)
        launch = step("Measure three pairs of short")
        self.assertIn("QEMU_BIN: ${{ github.workspace }}/scripts/qemu-ci-kvm.sh", launch)
        self.assertIn("--usb-profile", launch)
        self.assertNotIn("--record", launch)
        for name in ("Build ordinary desktop", "Compare six fresh", "Collect paired", "Save only public"):
            self.assertIn("inputs.release_pair != 'fast-short-input-turn'", step(name).splitlines()[1])
            self.assertIn("inputs.release_pair != 'fast-short-frame-turn'", step(name).splitlines()[1])
        for name in ("Build one production", "Measure three short", "Save offline short-click"):
            self.assertNotIn("fast-short-input-turn", step(name))
            self.assertNotIn("fast-short-frame-turn", step(name))
        upload = step("Save verified short-click")
        paths = upload.split("path: |", 1)[1].split()
        self.assertEqual(paths, ["target/turn-public/*.json",
                                 *(f"target/turn-public/first-{name}/*.png" for name in (A, B, turn.FRAME[1]))])


if __name__ == "__main__":
    unittest.main()
