"""Offline acceptance and refusal cases for a small release USB application."""
from hashlib import sha256
import json
from pathlib import Path, PurePosixPath
import runpy
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, call, patch

import desktop_opening as opening
import frame_timing as ft
import gui_fixture

API = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-small.py")))
USB, BUILD, DISK = API["USB"], API["BUILD"], API["DISK"]
BOOT = """Orbita OS: UEFI entry reached
usb: protected BOT capacity=921600 partition=2048 sectors=917504 lun=0 fixed=true wp=true
desktop-volume: programs=1 deferred=true
"""
OPEN = """desktop: load wayland pid=2 mapping+image=8ms sdk_pages=0
desktop: native window opened wayland pid=2 mount_ms=4
"""
EXIT = "desktop job wayland exit=0 slices=9 pid=2 ap_ticks=0 ap_calls=0\n"


def frame(shift, cx=926, cy=550, *, rings=True):
    pixels = bytearray(1920 * 1080 * 3)
    for y in range(cy-300, cy+300):
        i = (y * 1920 + cx-480) * 3
        pixels[i:i+2880] = b"\xff" * 2880
        if abs(y-cy) < 280:
            pixels[i+60:i+2820] = bytes(2760)
        if rings and abs(y-cy) < 205:
            offset = (y * 1920 + cx) * 3
            for x in range(-205, 206):
                v = ((x*x + (y-cy)**2) // 12 + shift) % 256
                i = offset + 3 * x
                pixels[i:i+3] = bytes((v, 255-v, 20))
    return 1920, 1080, pixels


class SmallRelease(unittest.TestCase):
    def test_selects_the_literal_filename_in_programs_with_no_terminal(self):
        select = USB["select"]
        for name in API["NAMES"]:
            key, capture, wait = Mock(), Mock(), Mock()
            serial = Mock(read_text=Mock(return_value=BOOT))
            with patch.dict(select.__globals__, gui=mock_gui(), move_pointer=Mock(), wait_folder=wait,
                            run_target=Mock(return_value=(1214, 701))):
                self.assertEqual(select(Mock(), serial, key, capture, name=name, run_button=True),
                                 (BOOT, (1214, 701)))
            self.assertEqual(wait.call_args_list, [call(capture, "home"), call(capture, "programs", programs=1)])
            self.assertEqual(key.call_args_list, [
                call("ctrl", "shift", "n"), call("ctrl", "l"), call("ctrl", "a"), call("slash"),
                *(call(c) for c in "programs"), call("ret"), call("ctrl", "f"), call("ctrl", "a"),
                *(call("minus" if c == "-" else c) for c in name)])
            capture.assert_called_once_with("selected")

    def test_verified_weston_keeps_its_position_after_literal_find(self):
        select = USB["select"]
        serial = Mock(read_text=Mock(return_value=BOOT.replace("programs=1", "programs=2")))
        click, capture, wait = Mock(), Mock(), Mock()
        with patch.dict(select.__globals__, gui=mock_gui(), move_pointer=Mock(),
                        wait_folder=wait, run_target=click):
            select(Mock(), serial, Mock(), capture, name=API["NAME"], run_button=True, programs=2)
        wait.assert_called_with(capture, "programs", programs=2)
        click.assert_called_once_with(capture.return_value, second_tile=True)

    def test_release_pid_and_one_clean_exit_only_after_input(self):
        check = API["lifecycle"]
        self.assertEqual(check(BOOT, BOOT + OPEN, BOOT + OPEN + EXIT), 2)
        for boot in (BOOT + OPEN, BOOT.replace("wp=true", "wp=false"), BOOT + "shell-clock: 1\n",
                     BOOT + "desktop-volume: programs=2 deferred=true\n", BOOT + "source-window: pid=1\n"):
            with self.subTest(boot=boot), self.assertRaises(ValueError):
                check(boot, boot + OPEN, boot + OPEN + EXIT)
        for opened in (OPEN.replace("pid=2 mount", "pid=3 mount"), OPEN.replace("sdk_pages=0", "sdk_pages=1"),
                       OPEN + OPEN, OPEN + EXIT, OPEN + "native: Linux ring3\n", "", OPEN + "desktop: load elf "):
            with self.subTest(opened=opened), self.assertRaises(ValueError):
                check(BOOT, BOOT + opened, BOOT + opened + EXIT)
        for end in ("", EXIT + EXIT, EXIT.replace("pid=2", "pid=4"), EXIT.replace("exit=0", "exit=139"),
                    EXIT + "PANIC: failure", EXIT + "desktop: builtin terminal", EXIT + "UEFI entry reached"):
            with self.subTest(end=end), self.assertRaises(ValueError):
                check(BOOT, BOOT + OPEN, BOOT + OPEN + end)
        with self.assertRaises(ValueError):
            check(BOOT, BOOT + OPEN + "before input\n", BOOT + OPEN + EXIT)

    def test_counts_only_checked_read_operations_after_selection(self):
        checked = API["verify_reads"]
        self.assertEqual(checked((512, 1), (33280, 3)), (32768, 2))
        for current in ((1024, 2), (33280, 1), (33280, 66), (33281, 3)):
            with self.assertRaises(ValueError):
                checked((512, 1), current)

    def test_requires_a_stationary_rim_with_changing_concentric_rings(self):
        first = frame(0)
        center = API["window"](first)
        self.assertEqual(center, (926, 550))
        self.assertIsNone(API["window"](frame(0, rings=False)))
        self.assertGreater(API["motion"](first, frame(100), center), .12)
        self.assertEqual(API["motion"](first, frame(100, cx=990), center), 0)
        pointer = frame(0)
        pointer[2][:2048] = b"\xff" * 2048
        self.assertEqual(API["motion"](first, pointer, center), 0)
        with self.assertRaises(ValueError):
            API["window"]((1920, 1080, b""))

    def test_opening_retains_a_faded_surface_separately_from_the_strict_sample(self):
        settled = frame(0)
        # Opacity at the start of the desktop animation is 84%.
        dim = bytes(settled[2]).translate(bytes(int(c*.84) for c in range(256)))
        faded = 1920, 1080, dim
        self.assertIsNone(API["window"](faded))
        self.assertEqual(opening.disc(faded, (926, 550)), (926, 550))
        self.assertIsNone(opening.disc(frame(0, rings=False), (926, 550)))
        self.assertIsNone(opening.disc((1920, 1080, b"\xff"*len(dim)), (926, 550)))
        samples = opening.Opening()
        samples.add((1920, 1080, bytes(len(dim))), ft.Sample(15, 18))
        samples.add(faded, ft.Sample(20, 23))
        samples.add(settled, ft.Sample(26, 30))
        with TemporaryDirectory() as folder:
            result = samples.report(Path(folder), 1, 11, 30, (926, 550))
            self.assertEqual(result["strict_lag_ns"], 7)
            self.assertEqual(result["press"], dict(lower_ns=14, previous_end_ns=17,
                                                    accepted_start_ns=19, upper_ns=22))
            self.assertEqual(result["release"]["upper_ns"], 12)
            image = gui_fixture.gui["read_ppm"](Path(folder) / "small-opening.ppm")
            self.assertEqual(image, faded)

    def test_opening_never_infers_a_timestamp_from_a_discarded_frame(self):
        image = frame(120)
        samples = opening.Opening()
        for i in range(20):
            samples.add(image, ft.Sample(10+i*2, 11+i*2))
        self.assertEqual(len(samples.saved), 8)
        with TemporaryDirectory() as folder:
            result = samples.report(Path(folder), 1, 2, 49, (926, 550))
            self.assertEqual(result["discarded"], 12)
            self.assertEqual(result["press"]["lower_ns"], 0)
            self.assertIsNone(result["press"]["previous_end_ns"])
            self.assertEqual(result["press"]["upper_ns"], 34)
            with self.assertRaises(ValueError):
                samples.report(Path(folder), 1, 2, 28, (926, 550))

    def test_opening_motion_is_not_client_motion(self):
        measure = API["stationary_motion"]
        first = frame(1, cy=552)
        stable = frame(2)
        moving = frame(102)
        # The first pair moves by the two pixels observed on the USB boot.
        # A resized window alone must not pass. Save two complete later frames.
        capture = Mock(side_effect=[first, stable, stable, moving])
        center, ratio = measure(capture)
        self.assertEqual(center, (926, 550))
        self.assertGreater(ratio, .12)
        self.assertEqual(capture.call_args_list, [call("stable"), call("moving")] * 2)
        for pair in ((first, stable), (stable, stable)):
            with self.assertRaisesRegex(ValueError, "stationary"):
                measure(Mock(side_effect=list(pair) * 5))

    def test_published_demo_rejects_mixed_runs_and_alternate_names(self):
        prepare = API["boot_trial"]
        for overrides in [dict(system=Path("desktop.tar")), dict(usb_profile=True),
                          dict(fat_sample="first-compact"), dict(reader_sample="first"),
                          dict(program=Path("shm"))]:
            args = dict(program=Path(API["NAME"]), system=None, verify_image=("demo", "0" * 64))
            with self.assertRaisesRegex(ValueError, "image verification"):
                prepare(SimpleNamespace(**(args | overrides)))

    def test_published_telegram_disk_requires_both_files_before_boot(self):
        args = SimpleNamespace(program=Path(API["NAME"]), system=None, verify_telegram=True)
        with self.assertRaisesRegex(ValueError, "--verify-image"):
            API["boot_trial"](args)
        with TemporaryDirectory() as temp:
            root = Path(temp)
            args.efi = root / "boot.efi"
            args.efi.write_bytes(b"efi")
            args.program = root / API["NAME"]
            args.program.write_bytes(b"client")
            args.verify_image = ("image", "0" * 64)
            stage = Mock(return_value={})
            with (patch.dict(API["boot_trial"].__globals__, stage_delivery=stage),
                  patch.dict(DISK, validate=Mock())):
                API["boot_trial"](args)
                args.pkg(root / "copy")
                pins = stage.call_args.args[2]
            self.assertEqual(pins, {
                BUILD["LOADER"]: (3, sha256(b"efi").hexdigest()),
                "/programs/" + API["NAME"]: API["PROGRAM"],
                DISK["MAIN"]: DISK["PROGRAM"], BUILD["VOLUME"]: DISK["SYSTEM"],
            })

    def test_telegram_launch_requires_pinned_two_file_delivery_and_the_real_button(self):
        args = SimpleNamespace(program=Path(API["NAME"]), system=None, run_telegram=True,
                               cpu_accelerator="tcg")
        with self.assertRaisesRegex(ValueError, "--verify-image"):
            API["boot_trial"](args)
        with TemporaryDirectory() as temp:
            root = Path(temp)
            args.efi = root / "boot.efi"
            args.efi.write_bytes(b"efi")
            args.program = root / API["NAME"]
            args.program.write_bytes(b"client")
            args.verify_image = ("image", "0" * 64)
            delivery = dict(fat32=dict(sectors=917504), image_sha256="a"*64)
            stage, opened = Mock(return_value=delivery), Mock()
            with (patch.dict(API["boot_trial"].__globals__, stage_delivery=stage),
                  patch.dict(DISK, validate=Mock()), patch.dict(USB, exercise=opened)):
                trial = API["boot_trial"](args)
                args.pkg(root / "copy")
                self.assertEqual(stage.call_args.args[2][DISK["MAIN"]], DISK["PROGRAM"])
                opened.assert_not_called()
                trial("gui")
                opened.assert_called_once_with("gui", run_button=True, full_system=True,
                                               delivery=delivery, emulated_cpu=True)
                with self.assertRaisesRegex(ValueError, "fresh USB"):
                    args.pkg(root / "second")

    def test_published_program_count_is_exact_before_open_and_after_exit(self):
        check = API["lifecycle"]
        boot = BOOT.replace("programs=1", "programs=2")
        self.assertEqual(check(boot, boot+OPEN, boot+OPEN+EXIT, programs=2), 2)
        for text in (BOOT, boot.replace("programs=2", "programs=3"),
                     boot + "desktop-volume: programs=1 deferred=true\n"):
            with self.assertRaises(ValueError):
                check(text, text+OPEN, text+OPEN+EXIT, programs=2)
        with self.assertRaises(ValueError):
            check(boot, boot+OPEN, boot+OPEN+EXIT)

    def test_published_demo_checks_copied_bytes_and_files_before_boot(self):
        stage = API["stage_delivery"]
        pin = (3, sha256(b"efi").hexdigest())
        pins = {BUILD["LOADER"]: pin, "/programs/"+API["NAME"]: API["PROGRAM"]}
        layout = dict(sectors=135168)
        with TemporaryDirectory() as temp, \
             patch.object(API["desktop_usb"], "compact_sectors", return_value=2), \
             patch.object(API["fat"], "read_layout", return_value=layout) as checked, \
             patch.dict(BUILD, require_archive_only=Mock(), readback=Mock(side_effect=lambda _, k: pins[k])):
            root = Path(temp)
            source = root / "image"
            content = bytes((2 * API["desktop_usb"].START + 2) * 512)
            source.write_bytes(content)
            digest = sha256(content).hexdigest()
            with self.assertRaisesRegex(ValueError, "syntax"):
                stage(root / "bad", (source, " "+digest), pins)
            with self.assertRaisesRegex(ValueError, "wrong delivery digest"):
                stage(root / "bad", (source, "0"*64), pins)
            checked.assert_not_called()
            with self.assertRaises(FileExistsError):
                stage(source, (source, digest), pins)
            staged = root / "copy"
            result = stage(staged, (source, digest), pins)
            checked.assert_called_once_with(staged, 2)
            self.assertEqual(result, dict(image_sha256=digest, image_bytes=len(content), fat32=layout))
            self.assertEqual(staged.read_bytes(), content)
            with patch.dict(BUILD, readback=Mock(return_value=pin)):
                with self.assertRaisesRegex(ValueError, "wrong file"):
                    stage(root / "other", (source, digest), pins)
            source.write_bytes(content[:-1])
            with self.assertRaisesRegex(ValueError, "size"):
                stage(root / "short", (source, digest), pins)

    def test_only_the_original_payload_or_its_alias_on_the_boot_medium(self):
        prepare = API["boot_trial"]
        with TemporaryDirectory() as temp:
            root = Path(temp)
            loader = root / "boot.efi"
            loader.write_bytes(b"efi")
            payload = b"unchanged fixture"
            pin = (len(payload), sha256(payload).hexdigest())
            for name in API["NAMES"]:
                program = root / name
                program.write_bytes(payload)
                args = SimpleNamespace(program=program, efi=loader, system=None)
                with self.assertRaises(ValueError):
                    prepare(args)
                with patch.dict(prepare.__globals__, PROGRAM=pin):
                    for system in (None, root / "desktop.tar"):
                        args.system = system
                        expected = {BUILD["LOADER"]: (3, sha256(b"efi").hexdigest()), "/programs/"+name: pin}
                        if system:
                            expected[BUILD["VOLUME"]] = DISK["SYSTEM"]
                        files = {path: dict(bytes=n, sha256=sha) for path, (n, sha) in expected.items()}
                        build = Mock(return_value=dict(files=files))
                        with patch.dict(BUILD, build=build):
                            prepare(args)
                            args.pkg(root / "disk")
                            build.assert_called_once_with(root / "disk", loader, system, None, [program])
                            with self.assertRaises(ValueError):
                                args.pkg(root / "again")
                            files["/programs/"+name]["sha256"] = "changed"
                            prepare(args)
                            with self.assertRaises(ValueError):
                                args.pkg(root / "disk")
                    loader.write_bytes(b"efi" + payload)
                    prepare(args)
                    with self.assertRaisesRegex(ValueError, "embedded"):
                        args.pkg(root / "disk")
                    loader.write_bytes(b"efi")

    def test_close_requires_files_to_reappear_through_the_animated_region(self):
        restored = API["restored"]
        center = (926, 550)
        reference = (1920, 1080, bytes(1920 * 1080 * 3))
        self.assertTrue(restored(reference, reference, center))
        for closing in (frame(40), frame(40, rings=False)):
            self.assertFalse(restored(reference, closing, center))
        overlay = bytearray(reference[2])
        overlay[(550 * 1920 + 926) * 3] = 1
        self.assertFalse(restored(reference, (1920, 1080, overlay), center))
        overlay[(550 * 1920 + 926) * 3] = 0
        overlay[0] = 255
        self.assertTrue(restored(reference, (1920, 1080, overlay), center))
        with self.assertRaises(ValueError):
            restored((1920, 1080, b""), reference, center)
        with self.assertRaises(ValueError):
            restored(reference, reference, (5, 5))

    def test_capture_stops_host_clock_before_decode_size_check_and_print(self):
        qmp, folder = Mock(), Path("folder")
        _, _, capture, _ = gui_fixture.actions(qmp, folder, folder, None, "small")
        now = [10]

        def advance(n):
            now[0] += n

        def decode(path):
            advance(1_000_000)
            return 1920, 1080, b"pixels"

        qmp.call.side_effect = lambda *args, **kwargs: advance(12)
        with patch("time.monotonic_ns", side_effect=lambda: now[0]) as clock, \
                patch.dict(gui_fixture.gui, read_ppm=decode), \
                patch("builtins.print", side_effect=lambda *args, **kwargs: advance(7_000)):
            frame, stamp = capture("first", settle=False, timed=True)
            self.assertEqual(stamp, ft.Sample(10, 22))
            self.assertEqual(now[0], 1_007_022)
            qmp.call.assert_called_once_with("screendump", filename=str(folder / "small-first.ppm"))
            self.assertEqual(capture("ordinary", settle=False), frame)
            self.assertEqual(clock.call_count, 2)

    def test_one_run_and_one_escape_with_a_fresh_readback(self):
        exercise = API["exercise"]
        with TemporaryDirectory() as temp:
            root = Path(temp)
            serial = root / "serial.log"
            serial.write_text(BOOT)
            qmp = Mock()

            def press(*args):
                serial.write_text(BOOT + OPEN)
                return 1, 2

            def esc(command, **args):
                self.assertEqual(command, "send-key")
                self.assertEqual(args, {"keys": [dict(type="qcode", data="esc")], "hold-time": 55})
                serial.write_text(BOOT + OPEN + EXIT)

            qmp.call.side_effect = esc
            key = Mock(side_effect=AssertionError("ordinary key helper adds 160 ms"))
            press_run = Mock(side_effect=press)
            def select(qmp, serial, key, observe, **kw):
                observe("selected")
                return BOOT, (1214, 701)

            capture = Mock(side_effect=["files", ("first", ft.Sample(20, 25)), "stable", "moving",
                                        ("closing", ft.Sample(120, 125)), ("closed", ft.Sample(130, 135))])
            restored = Mock(side_effect=[False, True])
            run = Mock(return_value=(key, None, capture, None))
            path = PurePosixPath("/programs/shm")
            pins = {str(path): API["PROGRAM"], BUILD["LOADER"]: (3, "efi")}
            readback = Mock(side_effect=lambda _, name: pins[name])
            with patch.dict(exercise.__globals__, actions=run, print=Mock(), window=Mock(side_effect=[(930, 553), (930, 551)]),
                            restored=restored, time=Mock(monotonic=Mock(return_value=1),
                                                        monotonic_ns=Mock(side_effect=[10, 100, 110])),
                            motion=Mock(return_value=.85)), patch.dict(
                    USB, press_run=press_run, select=select), patch.dict(
                    DISK, media_stats=Mock(side_effect=[(0, 0), (32768, 4), (65536, 5)])), patch.dict(
                    BUILD, readback=readback, require_archive_only=Mock()):
                exercise(qmp, root, root, None, path=path, pins=pins)
            press_run.assert_called_once_with(qmp, (1214, 701), serial, BOOT)
            key.assert_not_called()
            self.assertEqual(qmp.call.call_count, 1)
            self.assertEqual(capture.call_args_list,
                             [call("selected"), call("first", settle=False, timed=True), call("stable"), call("moving"),
                              call("closed", settle=False, timed=True), call("closed", settle=False, timed=True)])
            self.assertEqual(restored.call_args_list,
                             [call("files", name, (930, 551)) for name in ("closing", "closed")])
            self.assertEqual([e.args[1] for e in readback.call_args_list], list(pins))
            report = json.loads((root / "results.json").read_text())
            self.assertEqual(report["program"], str(path))
            self.assertEqual(report["first_center"], [930, 553])
            self.assertEqual(report["center"], [930, 551])
            self.assertEqual(report["device_reads_through_first_frame_bytes"], 32768)
            self.assertEqual(report["device_reads_after_selection_bytes"], 65536)
            self.assertEqual(report["device_read_operations_through_first_frame"], 4)
            self.assertEqual(report["device_read_operations_after_selection"], 5)
            times = report["host_observed_ns"]
            self.assertEqual(times["press_to_first_frame"], 24)
            self.assertEqual(times["release_to_first_frame"], 23)
            self.assertEqual(times["escape_to_exit_log"], 10)
            self.assertEqual(times["escape_to_closed"], 35)
            frames = report["host_frame_bounds"]["events"]
            self.assertEqual(frames["press_to_first_frame"], dict(lower_ns=0, previous_end_ns=None,
                                                                  accepted_start_ns=19, upper_ns=24))
            self.assertEqual(frames["escape_to_closed"], dict(lower_ns=20, previous_end_ns=25,
                                                              accepted_start_ns=30, upper_ns=35))


def mock_gui():
    return dict(wait_ready=Mock(), wait_for_gui_cycles=Mock())


if __name__ == "__main__":
    unittest.main()
