"""Offline tests for the protected USB release check."""
import hashlib
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, Mock, patch

import frame_timing as ft


API = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-usb.py")))
BOOT = """Orbita OS: UEFI entry reached
usb: protected BOT capacity=921600 partition=2048 sectors=917504 lun=0 fixed=true wp=true
desktop-volume: programs=1 deferred=true
"""
OPEN = """desktop: load wayland pid=2 mapping+image=2ms sdk_pages=0
desktop: native window opened wayland pid=2 mount_ms=4
"""


class ReleaseLaunchTests(unittest.TestCase):
    def test_two_program_proof_preserves_the_cold_boot_and_count_through_login(self):
        two = BOOT.replace("programs=1", "programs=2")
        show = API["result"]
        report = show(two, two+OPEN, .32, 512, run_button=True, full_system=True, programs=2)
        self.assertEqual(report["pid"], 2)
        for before, after in ((BOOT, BOOT+OPEN), (two, BOOT+OPEN), (two+OPEN, two+OPEN)):
            with self.assertRaises(ValueError):
                show(before, after, .32, 512, run_button=True, full_system=True, programs=2)
        with self.assertRaises(ValueError):
            show(two, two+OPEN, .32, 512, run_button=True, full_system=True)
        for flags in (dict(), dict(run_button=True), dict(run_button=True, full_system=True, usb_pair=True)):
            with self.assertRaises(ValueError):
                API["exercise"](None, None, None, None, delivery={}, **flags)

    def test_input_waits_for_each_folder_to_be_drawn(self):
        frame = bytearray(b"\x1f" * (1920 * 1080 * 3))
        shot = (1920, 1080, frame)
        ready = API["folder_ready"]
        self.assertFalse(ready(shot, "home"))
        self.assertFalse(ready(shot, "programs"))

        def fill(x, rgb):
            for y in range(311, 346):
                i = (1920 * y + x - 16) * 3
                frame[i:i+96] = bytes(rgb) * 32

        fill(760, (49, 58, 77))
        self.assertTrue(ready(shot, "programs"))
        self.assertFalse(ready(shot, "home"))
        self.assertFalse(ready(shot, "programs", programs=2))
        fill(889, (49, 58, 77))
        self.assertTrue(ready(shot, "programs", programs=2))
        self.assertFalse(ready(shot, "programs"))
        fill(1018, (49, 58, 77))
        self.assertFalse(ready(shot, "programs", programs=2))
        fill(1018, (31, 31, 31))
        for invalid in (0, 3, True, 2.0):
            with self.assertRaises(ValueError):
                ready(shot, "programs", programs=invalid)
        for x in (760, 889):
            fill(x, (32, 144, 242))
        self.assertFalse(ready(shot, "programs"))
        self.assertTrue(ready(shot, "home"))
        self.assertFalse(ready(shot, "programs", programs=2))
        with self.assertRaises(ValueError):
            ready(shot, "other")
        with self.assertRaises(ValueError):
            ready((1920, 1080, b""), "home")
        capture = Mock(side_effect=[(1920, 1080, bytes(len(frame))), shot])
        API["wait_folder"](capture, "home")
        self.assertEqual(capture.call_count, 2)

    def test_folder_timeout_cannot_activate_a_stale_desktop(self):
        wait = API["wait_folder"]
        with patch.dict(wait.__globals__, folder_ready=Mock(return_value=False),
                        time=Mock(monotonic=Mock(side_effect=[1, 47]))):
            with self.assertRaises(TimeoutError):
                wait(Mock(), "programs")

    def test_one_real_job_and_screen_change(self):
        data = API["result"](BOOT, BOOT + OPEN, .23, 4048)
        self.assertEqual(data["pid"], 2)
        self.assertEqual(data["device_writes"], 0)
        self.assertEqual(data["device_reads_after_selection_bytes"], 4048)
        self.assertEqual(data["program"], "/programs/Telegram")
        self.assertFalse(data["network"])

    def test_rejects_early_launch_test_shell_and_unprotected_device(self):
        for bad in (BOOT.replace("wp=true", "wp=false"), BOOT.replace("fixed=true", "fixed=false"),
                    BOOT.replace("programs=1", "programs=2"), BOOT + BOOT, BOOT + OPEN,
                    BOOT + "desktop: builtin terminal opened window=1",
                    BOOT + "native: Linux ring3 pid=1", BOOT + "desktop-reader: pid=1"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                API["result"](bad, bad + OPEN, .23, 4048)

    def test_rejects_wrong_order_pid_second_job_exit_and_missing_evidence(self):
        for change in (OPEN.replace("pid=2 mount", "pid=3 mount"),
                       OPEN.replace("sdk_pages=0", "sdk_pages=9"), OPEN + OPEN, "",
                       OPEN + "desktop job wayland exit=0", OPEN + "PANIC: aborted",
                       OPEN + "desktop: load telegram", "\n".join(reversed(OPEN.splitlines()))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                API["result"](BOOT, BOOT + change, .23, 4048)
        for changed, reads in ((.04, 4048), (.5, 0), (float("nan"), 4048), (1.02, 4048)):
            with self.assertRaises(ValueError):
                API["result"](BOOT, BOOT + OPEN, changed, reads)

    def test_requires_no_writes_to_program_disk(self):
        stats = dict(wr_bytes=0, wr_operations=0, rd_bytes=100)
        for field in ("wr_bytes", "wr_operations"):
            qmp = Mock()
            qmp.call.return_value = [dict(device="pkg", stats={**stats, field: 1})]
            with self.assertRaises(ValueError):
                API["CLIENT"]["media_stats"](qmp)


class ReleasePairTests(unittest.TestCase):
    def test_run_requires_selected_first_tile_primary_shape_play_glyph_and_label(self):
        frame = bytearray(1920*1080*3)
        def paint(x, y, color):
            i = 3 * (1920*y + x)
            frame[i:i+3] = color
        blue, white = bytes((35, 98, 229)), bytes([255])*3
        shot = 1920, 1080, frame
        for y in range(290, 397):
            for x in (715, 805):
                paint(x, y, bytes((32, 48, 81)))
        target = API["run_target"]
        with self.assertRaises(ValueError):
            target(shot)
        for y in range(682, 720):
            for x in range(1114, 1314):
                paint(x, y, blue)
        for y in range(695, 707):
            for x in range(1171, 1171 + 2*min(y-694, 707-y) - 1):
                paint(x, y, white)
        with self.assertRaises(ValueError):
            target(shot)
        for x in range(1200, 1250):
            paint(x, 702, white)
        self.assertEqual(target(shot), (1214, 701))
        with self.assertRaises(ValueError):
            target(shot, second_tile=True)
        with patch.dict(API["FILES"], selected_tile=Mock(return_value=(889, 340))):
            self.assertEqual(target(shot, second_tile=True), (1214, 701))
            with self.assertRaises(ValueError):
                target(shot)
        with patch.dict(API["FILES"], selected_tile=Mock(return_value=(1018, 589))):
            with self.assertRaises(ValueError):
                target(shot)
        # A normal blue Open button with text but no Play icon is ineligible.
        for y in range(695, 707):
            for x in range(1171, 1184):
                paint(x, y, blue)
        with self.assertRaises(ValueError):
            target(shot)

    def test_single_run_press_and_host_interval_include_the_hold(self):
        qmp, serial = Mock(), Mock()
        serial.read_text.return_value = BOOT
        clock = Mock(monotonic_ns=Mock(side_effect=[10, 17]))
        press = API["press_run"]
        with patch.dict(press.__globals__, move_pointer=Mock(), time=clock):
            self.assertEqual(press(qmp, (1214, 701), serial, BOOT), (10, 17))
        clock.sleep.assert_called_once_with(.18)
        self.assertEqual([c.kwargs["events"][0]["data"]["down"] for c in qmp.call.call_args_list],
                         [True, False])
        row = API["observed"](10, 20, 30, 40, 50, 60, 70, released=17)
        self.assertEqual(row["run_hold"], 7)
        self.assertEqual(row["press_to_welcome"], 20)
        self.assertEqual(row["run_release_to_welcome"], 13)
        with self.assertRaises(ValueError):
            API["observed"](10, 20, 30, 40, 50, 60, 70, released=21)

    def test_activation_begins_before_first_press_and_rechecks_after_hover(self):
        qmp, serial, events = Mock(), Mock(), []
        serial.read_text.return_value = BOOT
        def send(cmd, **kwargs):
            self.assertEqual(cmd, "input-send-event")
            events.append(kwargs["events"][0]["data"]["down"])
        qmp.call.side_effect = send
        def stamp():
            self.assertEqual(events, [])
            return 80
        function = API["activate"]
        with patch.dict(function.__globals__, move_pointer=Mock(), time=Mock(monotonic_ns=stamp)):
            self.assertEqual(function(qmp, (8, 9), serial, BOOT), 80)
            self.assertEqual(events, [True, False, True, False])
            serial.read_text.return_value += OPEN
            with self.assertRaises(ValueError):
                function(qmp, (8, 9), serial, BOOT)
            self.assertEqual(len(events), 4)

    def test_clock_order_and_distinct_input_intervals(self):
        points = [30, 50, 90, 120, 150, 500, 590]
        self.assertEqual(API["observed"](*points), dict(press_to_window_log=20,
                         press_to_welcome=60, press_to_stable_welcome=90,
                         button_press_to_login=440, button_release_to_login=90))
        for idx in range(len(points)):
            bad = points.copy()
            bad[idx] = points[idx-1] if idx else 0
            with self.assertRaises(ValueError):
                API["observed"](*bad)

    def test_reads_back_the_kernel_and_original_program_once(self):
        build, client = API["BUILD"], API["CLIENT"]
        args = SimpleNamespace(efi="kernel", system="volume", index="index",
                               program="Telegram", sample="first-gdtr", run_button=False, usb_pair=False)
        disk = {build["LOADER"]: dict(sha256="a"*64), build["DIRECTORY"]: {},
                client["MAIN"]: dict(bytes=client["PROGRAM"][0], sha256=client["PROGRAM"][1])}
        with patch.dict(build, build=Mock(return_value=dict(files=disk))), \
                patch.dict(API["boot_trial"].__globals__, exercise=Mock()) as env:
            scenario = API["boot_trial"](args)
            args.pkg("disk")
            scenario(1, 2, 3, 4)
            env["exercise"].assert_called_once_with(1, 2, 3, 4, sample=("first-gdtr", "a"*64),
                                                     run_button=False, full_system=False, usb_pair=False)
            with self.assertRaises(ValueError):
                args.pkg("disk")
            args.index = None
            scenario = API["boot_trial"](args)
            with self.assertRaisesRegex(ValueError, "system profile"):
                args.pkg("disk")
            del disk[build["DIRECTORY"]]
            args.pkg("disk")
            scenario(1, 2, 3, 4)
            env["exercise"].assert_called_with(1, 2, 3, 4, sample=("first-gdtr", "a"*64),
                                                run_button=False, full_system=True, usb_pair=False)
            disk[client["MAIN"]]["sha256"] = "1"*64
            API["boot_trial"](args)
            with self.assertRaises(ValueError):
                args.pkg("disk")

    def test_first_pair_discards_different_buttons_and_stops_on_one_click(self):
        exercise = API["exercise"]
        button = (900, 620, 231)
        logfile = Mock()
        logfile.read_text.return_value = BOOT + OPEN
        root = MagicMock()
        root.__truediv__.return_value = logfile
        # Model one transient button before the two matching samples.
        captures = Mock(side_effect=[(1, ft.Sample(21, 25)), (2, ft.Sample(26, 30)),
                                     (3, ft.Sample(31, 40)), (4, ft.Sample(45, 50)),
                                     (5, ft.Sample(55, 60)), 6, (7, ft.Sample(115, 120)),
                                     (8, ft.Sample(126, 130))])
        telegram = Mock()
        telegram.welcome_button.side_effect = [None, button, (850, 610, 221), button, button]
        telegram.transition.side_effect = [.02, .31]
        telegram.past_header.side_effect = [False, True]
        def click(qmp, x, y, *, before_release):
            before_release()
            return 100, 110
        telegram.click_edges.side_effect = click
        with TemporaryDirectory() as temp, patch.dict(exercise.__globals__,
                actions=Mock(return_value=(None, None, captures, None)),
                select=Mock(return_value=(BOOT, (700, 800))), activate=Mock(return_value=10),
                tg=telegram, desktop_usb=Mock(), time=Mock(monotonic=Mock(return_value=1),
                monotonic_ns=Mock(side_effect=[20])),
                CLIENT={**API["CLIENT"], "media_stats": Mock(side_effect=[20, 220]), "check_media": Mock()}):
            with patch("builtins.print"):
                exercise(None, Path(temp), root, None, sample=("first-base", "a"*64))
            record = json.loads((Path(temp) / "results.json").read_text())
        self.assertEqual(record["host_observed_ns"]["press_to_welcome"], 40)
        self.assertEqual(record["host_observed_ns"]["press_to_stable_welcome"], 50)
        self.assertEqual(record["host_observed_ns"]["button_release_to_login"], 20)
        frames = record["host_frame_bounds"]["events"]
        self.assertEqual(frames["press_to_welcome"], dict(lower_ns=11, previous_end_ns=15,
                                                         accepted_start_ns=35, upper_ns=40))
        self.assertEqual(frames["press_to_stable_welcome"], dict(lower_ns=35, previous_end_ns=40,
                                                                accepted_start_ns=45, upper_ns=50))
        self.assertEqual(frames["button_release_to_login"], dict(lower_ns=5, previous_end_ns=10,
                                                                 accepted_start_ns=16, upper_ns=20))
        self.assertEqual([call.args[0] for call in captures.call_args_list],
                         ["first", "first", "welcome", "first", "welcome", "pressed", "after-click", "after-click"])
        self.assertTrue(all(c.kwargs["settle"] is False for c in captures.call_args_list))
        telegram.click_edges.assert_called_once()

    def test_review_requires_real_selection_welcome_and_transition(self):
        function = API["review_frames"]
        frames = {f"desktop-{s}.ppm": (1920, 1080, s) for s in ("selected", "first", "welcome", "pressed", "after-click")}
        reader = lambda p: frames[p.name]
        button = (900, 620, 231)
        with patch.dict(function.__globals__, FILES=dict(selected_tile=Mock()),
                        gui=dict(read_ppm=reader), tg=Mock()) as env:
            tg = env["tg"]
            tg.welcome_button.return_value = button
            tg.transition.return_value = .331
            tg.past_header.side_effect = lambda frame, button: frame[2] == "after-click"
            function(Path("."), .331)
            with self.assertRaises(ValueError):
                function(Path("."), .332)
            tg.welcome_button.side_effect = [button, None]
            with self.assertRaises(ValueError):
                function(Path("."), .331)
            tg.welcome_button.side_effect = None
            frames["desktop-pressed.ppm"] = frames["desktop-after-click.ppm"]
            with self.assertRaises(ValueError):
                function(Path("."), .331)

    def test_compare_rejects_reuse_unmatched_launches_and_bad_timings(self):
        compare = API["compare"]
        with TemporaryDirectory() as temp, patch.dict(compare.__globals__, review_frames=Mock()):
            root = Path(temp)
            for policy, elapsed in (("base", 100), ("gdtr-cow", 70)):
                (root / policy).write_bytes(policy.encode())
                for rank in API["RANKS"]:
                    record = API["result"](BOOT, BOOT + OPEN, .31, 100)
                    folder = root / f"{rank}-{policy}"
                    folder.mkdir()
                    record.update(sample=folder.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                                  host_observed_ns=API["observed"](1, 20, elapsed, 120, 150, 500, 590))
                    path = folder / "results.json"
                    path.write_text(json.dumps(record))
            args = root, "gdtr-cow", root / "base", root / "gdtr-cow"
            summary = compare(*args)
            self.assertEqual(summary["paired_median_ns"]["press_to_welcome"], -30)
            with self.assertRaises(ValueError):
                compare(*args, run_button=True)
            with self.assertRaises(ValueError):
                compare(*args[:3], root / "base")
            for changes in (dict(sample="first-gdtr-cow"), dict(efi_sha256="b"*64), dict(device_writes=1),
                            dict(network=True), dict(sha256="c"*64), dict(welcome_clicks=2),
                            dict(host_observed_ns={**record["host_observed_ns"], "button_release_to_login":0})):
                path.write_text(json.dumps({**record, **changes}))
                with self.subTest(changes=changes), self.assertRaises(ValueError):
                    compare(*args)


    def test_usb_pair_uses_read_only_backend_operations_without_guest_diagnostics(self):
        stats = API["CLIENT"]["media_stats"]
        values = dict(wr_bytes=0, wr_operations=0, rd_bytes=65536, rd_operations=7)
        qmp = Mock()
        qmp.call.return_value = [dict(device="pkg", stats=values)]
        self.assertEqual(stats(qmp), 65536)
        self.assertEqual(stats(qmp, operations=True), (65536, 7))
        for key, value in (("rd_operations", -1), ("rd_operations", True),
                           ("rd_bytes", None), ("wr_bytes", 1), ("wr_operations", 1)):
            qmp.call.return_value = [dict(device="pkg", stats={**values, key: value})]
            with self.assertRaises(ValueError):
                stats(qmp, operations=True)
        with self.assertRaises(ValueError):
            API["boot_state"](BOOT + "packages: usb observed commands=392 pairs=392 sectors=100320\n")

    def test_usb_pair_matches_three_fresh_full_system_device_samples(self):
        compare = API["compare"]
        size = API["CLIENT"]["SYSTEM"][0]
        field = "device_read_operations_after_selection"
        with TemporaryDirectory() as temp, patch.dict(compare.__globals__, review_frames=Mock()):
            root = Path(temp)
            for policy, operations in (("base", 980), ("usb-pair", 588)):
                (root / policy).write_bytes(policy.encode())
                for rank in API["RANKS"]:
                    folder = root / f"{rank}-{policy}"
                    folder.mkdir()
                    record = API["result"](BOOT, BOOT + OPEN, .31, size, run_button=True, full_system=True)
                    record.update(sample=folder.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                                  host_observed_ns=API["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    record[field] = operations
                    path = folder / "results.json"
                    path.write_text(json.dumps(record))
            args = root, "usb-pair", root / "base", root / "usb-pair"
            with self.assertRaises(ValueError):
                compare(*args, run_button=True)
            summary = compare(*args, run_button=True, full_system=True)
            data = summary["device_after_selection"]
            self.assertEqual(data["base"], [dict(bytes=size, operations=980)] * 3)
            self.assertEqual(data["usb-pair"], [dict(bytes=size, operations=588)] * 3)
            for invalid in (0, True, -1, size, None):
                path.write_text(json.dumps({**record, field: invalid}))
                with self.assertRaises(ValueError):
                    compare(*args, run_button=True, full_system=True)
            del record[field]
            path.write_text(json.dumps(record))
            with self.assertRaises(ValueError):
                compare(*args, run_button=True, full_system=True)

    def test_media_identity_changes_only_one_policy_and_requires_full_archive_run(self):
        compare = API["compare"]
        size = API["CLIENT"]["SYSTEM"][0] + 512
        for control, trial in (("base", "media-gdtr"), ("gdtr-cow", "gdtr-cow-media")):
            with self.subTest(trial=trial), TemporaryDirectory() as temp, patch.dict(
                    compare.__globals__, review_frames=Mock()):
                root = Path(temp)
                for policy, first in ((control, 85), (trial, 70)):
                    (root / policy).write_bytes(policy.encode())
                    for rank in API["RANKS"]:
                        folder = root / f"{rank}-{policy}"
                        folder.mkdir()
                        record = API["result"](BOOT, BOOT + OPEN, .31, size, run_button=True, full_system=True)
                        record.update(sample=folder.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                                      host_observed_ns=API["observed"](1, 20, first, 120, 150, 500, 590, released=11))
                        path = folder / "results.json"
                        path.write_text(json.dumps(record))
                args = root, trial, root / control, root / trial
                with self.assertRaises(ValueError):
                    compare(*args, run_button=True)
                with self.assertRaises(ValueError):
                    compare(*args, full_system=True)
                with self.assertRaises(ValueError):
                    compare(root, trial, root / trial, root / control, run_button=True, full_system=True)
                summary = compare(*args, run_button=True, full_system=True)
                self.assertEqual(summary["control"], control)
                self.assertEqual(summary["paired_median_ns"]["press_to_welcome"], -15)
                self.assertEqual(summary["device_reads_after_selection_bytes"], {control: [size]*3, trial: [size]*3})
                for invalid in (dict(sample=f"third-{control}"), dict(device_read_operations_after_selection=1),
                                dict(system_index=True), dict(device_reads_after_selection_bytes=size-1024),
                                dict(device_reads_after_selection_bytes=size+1), dict(device_writes=1)):
                    path.write_text(json.dumps({**record, **invalid}))
                    with self.assertRaises(ValueError):
                        compare(*args, run_button=True, full_system=True)

    def test_compare_run_buttons_rejects_a_hidden_hold_or_a_mixed_gesture(self):
        compare = API["compare"]
        with TemporaryDirectory() as temp, patch.dict(compare.__globals__, review_frames=Mock()):
            root = Path(temp)
            for policy in ("base", "cow"):
                (root / policy).write_bytes(policy.encode())
                for rank in API["RANKS"]:
                    record = API["result"](BOOT, BOOT + OPEN, .31, 100, run_button=True, full_system=True)
                    folder = root / f"{rank}-{policy}"
                    folder.mkdir()
                    record.update(sample=folder.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                                  host_observed_ns=API["observed"](1, 20, 70, 120, 150, 500, 590, released=11))
                    first, prior = ft.Sample(60, 70), ft.Sample(40, 50)
                    login = ft.Sample(570, 590)
                    ft.add(record, dict(press_to_welcome=ft.bounds(1, prior, first),
                                        run_release_to_welcome=ft.bounds(11, prior, first),
                                        press_to_stable_welcome=ft.bounds(1, first, ft.Sample(100, 120)),
                                        button_press_to_login=ft.bounds(150, None, login),
                                        button_release_to_login=ft.bounds(500, None, login)))
                    path = folder / "results.json"
                    path.write_text(json.dumps(record))
            args = root, "cow", root / "base", root / "cow"
            with self.assertRaises(ValueError):
                compare(*args, run_button=True)
            summary = compare(*args, run_button=True, full_system=True)
            self.assertIs(summary["system_index"], False)
            self.assertEqual(summary["gesture"], "run")
            self.assertEqual(summary["host_median_ns"]["base"]["run_hold"], 10)
            self.assertEqual(summary["host_median_ns"]["base"]["run_release_to_welcome"], 59)
            block = summary["host_frame_bounds"]
            self.assertEqual(len(block["samples"]), 6)
            self.assertEqual(block["samples"]["third-cow"]["run_release_to_welcome"]["lower_ns"], 29)
            legacy = dict(record)
            del legacy["host_frame_bounds"]
            path.write_text(json.dumps(legacy))
            with self.assertRaisesRegex(ValueError, "cannot pair"):
                compare(*args, run_button=True, full_system=True)
            for key, field in (("press_to_stable_welcome", "lower_ns"), ("run_release_to_welcome", "previous_end_ns"),
                               ("button_press_to_login", "accepted_start_ns")):
                forged = json.loads(json.dumps(record))
                forged["host_frame_bounds"]["events"][key][field] -= 1
                path.write_text(json.dumps(forged))
                with self.subTest(key=key), self.assertRaises(ValueError):
                    compare(*args, run_button=True, full_system=True)
            for changes in (dict(double_clicks=1), dict(run_clicks=0), dict(system_index=True),
                            dict(host_observed_ns={**record["host_observed_ns"], "run_hold": 3})):
                path.write_text(json.dumps({**record, **changes}))
                with self.assertRaises(ValueError):
                    compare(*args, run_button=True, full_system=True)


if __name__ == "__main__":
    unittest.main()
