"""Offline dispatch, video cadence and artifact tests. No QEMU or real user data."""
from copy import deepcopy
import json
from pathlib import Path
import shutil
import socket
import sys
from tempfile import TemporaryDirectory
import threading
import unittest
from unittest.mock import Mock, patch

import desktop_usb_index as index
import desktop_usb_pairs as pairs
import gui_fixture
import telegram_short_input as short
import telegram_short_public as public
import telegram_short_record as video
from test_telegram_short import API, BOOT, OPEN, OPTIONS, Fixture, scene


class Frames:
    """Synthetic controls on a virtual clock, including one late capture."""
    def __init__(self, lag=0):
        self.lag = lag
        self.now = self.n = 0

    def capture(self):
        if self.n == 2:
            self.now += self.lag
        label = ("slide", "welcome", "form", "sheet")[self.n]
        self.n += 1
        return scene(label)

    def sleep(self, n):
        self.now += round(n * video.SECOND)

    def is_set(self):
        return self.n == 3

    def run(self, write, ready):
        return video.stream(self.capture, write, ready, self, clock=lambda: self.now, sleep=self.sleep)


class Recording(unittest.TestCase):
    def test_video_monitor_reads_the_disposable_guest_only(self):
        with TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as listener:
            root = Path(tmp)
            listener.bind(str(root / "video.qmp"))
            listener.listen(1)
            listener.settimeout(4)
            requests = []

            def server():
                client, _ = listener.accept()
                with client, client.makefile("rb") as reader:
                    client.sendall(b'{"QMP": {}}\n')
                    for _ in range(2):
                        req = json.loads(reader.readline())
                        requests.append((req["execute"], req["arguments"]))
                        reply = json.dumps({"return": {}, "id": req["id"]})
                        client.sendall((reply+"\n").encode())

            (root / "record.ppm").write_bytes(b"P6\n1 1\n255\nabc")
            thread = threading.Thread(target=server)
            thread.start()
            with patch.object(video, "stream", lambda capture, *args: capture()):
                self.assertEqual(video.monitor(root, None, None, None), (1, 1, b"abc"))
            thread.join(5)
            self.assertFalse(thread.is_alive())
            self.assertEqual(requests, [("qmp_capabilities", {}),
                                        ("screendump", {"filename": str(root / "record.ppm")})])

    def test_bounded_input_queue_cannot_mask_a_sampling_gap(self):
        args = video.encoder(Path("unused"))
        pos = args.index("-thread_queue_size")
        self.assertLess(pos, args.index("-i"))
        self.assertEqual(args[pos + 1], str(video.FPS))
        self.assertEqual(args[args.index("-filter_threads") + 1], "1")
        with self.assertRaisesRegex(ValueError, "after 2 samples, gap [0-9]+ ns"):
            Frames(video.MAX_GAP).run(lambda _: None, threading.Event())

    def test_wall_time_and_actual_samples_stay_distinct(self):
        writer = Mock()
        report = Frames(video.SECOND // 6).run(writer, threading.Event())
        self.assertEqual(len(report["capture_ns"]), 4)
        self.assertEqual(report["frames"], 6)
        self.assertEqual(writer.call_count, 6)
        self.assertIs(writer.call_args_list[1].args[0], writer.call_args_list[3].args[0])
        self.assertIsNot(writer.call_args_list[1].args[0], writer.call_args_list[4].args[0])
        for change in (dict(welcome=0), dict(form=report["sheet"]), dict(frames=4),
                       dict(capture_ns=[0, 1, 2, 3]), dict(fps=30), dict(extra="not public")):
            with self.assertRaises(ValueError):
                video.check({**report, **change})
        with self.assertRaises(ValueError):
            Frames(video.SECOND).run(lambda _: None, threading.Event())

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "ffmpeg required")
    def test_actual_silent_video_from_synthetic_frames(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch.object(video, "monitor",
                              lambda root, write, ready, stop: Frames().run(write, ready)):
                with video.record(root, root):
                    pass
            video.verify(root)
            self.assertTrue((root / "capture.mp4").is_file())
            self.assertFalse((root / "telegram.mp4").exists())

    def test_extra_recording_never_changes_the_three_boot_aggregate(self):
        for record in (True, False):
            with TemporaryDirectory() as tmp:
                target = Path(tmp) / "evidence"
                seen = []

                def trial(args, settings, *, record=False):
                    seen.append((args.out.name, settings, record))
                    if record:
                        args.out.mkdir()
                        (args.out / "capture.mp4").touch()
                    return dict(efi_sha256="a"*64, sha256="b"*64, system_files={}, common_fat={})

                argv = ["test", "--out", str(target), "--program", "Telegram", "--system", "desktop.tar",
                        "--cpu-accelerator", "kvm", "--runs", "3"]
                if record:
                    argv.append("--record")
                total = Mock(return_value={"runs": 3})
                main = API["main"]
                with patch.object(sys, "argv", argv), patch.dict(API["CLIENT"], validate=Mock()), \
                        patch.dict(main.__globals__, trial=trial, summary=total), \
                        patch.object(video, "verify") as checked, patch("builtins.print"):
                    main()
                self.assertEqual(len(total.call_args.args[0]), 3)
                self.assertEqual(seen[:3], [(f"run-{i}", OPTIONS, False) for i in range(1, 4)])
                self.assertEqual(seen[3:], [("video", dict(OPTIONS, stable_ms=250), True)] if record else [])
                self.assertEqual(checked.call_count, int(record))
                self.assertEqual((target/"video/telegram.mp4").exists(), record)

    def test_dispatch_reuses_the_release_gate_and_skips_double_build_and_pair(self):
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/source-desktop.yml"
        text = workflow.read_text()
        parts = text.split("      - name: ")

        def step(name):
            part, = [p for p in parts if p.startswith(name)]
            return part

        self.assertIn("fast-short, fast-short-video]", text)
        gate = step("Install test tools")
        self.assertIn("|fast-short|fast-short-video)", gate)
        for name in ("DISK", "USB", "OWNER", "VERIFIED", "RESPONSE", "SCHEDULER_PAIR",
                     "INDEX_PAIR", "ARCHIVE_PAIR", "FORK_PAIR"):
            self.assertIn(f'"${name}"', gate.split("fast-short-video)", 1)[1].split("fi", 1)[0])
        build = step("Build one production")
        self.assertEqual(build.count("cargo kernel"), 1)
        self.assertIn("desktop-usb-fast", build)
        self.assertNotIn("test-kit", build)
        for name in ("Build ordinary desktop", "Compare six fresh", "Collect paired", "Save only public"):
            for variant in ("fast-short", "fast-short-video", "fast-short-response"):
                self.assertIn(f"inputs.release_pair != '{variant}'", step(name).splitlines()[1])
        launch = step("Measure three short")
        self.assertIn("--runs 3", launch)
        self.assertIn("target/Telegram", launch)
        self.assertIn("QEMU_BIN: ${{ github.workspace }}/scripts/qemu-ci-kvm.sh", launch)
        self.assertIn("== fast-short-response ]]", build)
        self.assertIn("features+=,desktop-usb-input", build)
        self.assertIn("== fast-short-response ]]; then options+=(--input-profile)", launch)
        self.assertIn("== fast-short-video ]]; then options+=(--record)", launch)
        uploaded = step("Save offline short-click")
        self.assertIn("always()", uploaded)
        for item in ("short-proof", "serial", ".ppm", ".log", ".efi", "capture.mp4", "packages.img"):
            self.assertNotIn(item, uploaded)
        self.assertIn("target/short-public/video/telegram.mp4", uploaded)
        with self.assertRaises(ValueError):
            gui_fixture.run(None, None, record_usb=True)


class Public(unittest.TestCase):
    def test_failure_preserves_verified_frames_without_unchecked_logs_or_images(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, target = root / "short-proof", root / "public"
            folder = source / "run-1"
            folder.mkdir(parents=True)
            fixture = Fixture(folder, ["welcome"]*3 + ["form"]*3 + ["animate"])
            with self.assertRaises(TimeoutError):
                fixture.run()
            report = fixture.probe.report()
            report["unexpected"] = "unused"
            API["write"](folder, "short-failure.json", report)
            for file in ("serial.log", "failure.ppm", "short-unchecked.ppm", "secret.json"):
                (folder / file).write_text("unused")

            def convert(args, **kw):
                Path(args[-1]).touch()

            with patch.dict(public.gui, read_ppm=lambda p: scene(p.read_text())), \
                    patch.object(public.subprocess, "run", convert):
                public.publish(source, target)
            self.assertTrue((target/"failed.json").is_file())
            names = {f.name for f in (target/"run-1").iterdir()}
            self.assertEqual(names, {"short-failure.json",
                                     *(name+".png" for name in report["host_frame_bounds"]["events"])})
            self.assertNotIn("unused", (target/"run-1/short-failure.json").read_text())
            self.assertFalse((target/"summary.json").exists())

    def test_complete_report_has_a_closed_public_schema(self):
        with TemporaryDirectory() as tmp:
            fixture = Fixture(Path(tmp), ["welcome"]*3 + ["form"]*3 + ["cursor"] + ["sheet"]*3)
            fixture.run()
            row = fixture.probe.report()
        client = API["CLIENT"]
        end = 7 + (client["SYSTEM"][0] - 1) // 4096
        fat = dict(first_data_lba=3872, sectors_per_cluster=8, archive=[7, end],
                   program=[end+1, end+1 + (client["PROGRAM"][0] - 1) // 4096])
        row.update(API["USB"]["result"](BOOT, BOOT+OPEN, .25, 512, run_button=True, full_system=True),
                   settings_clicks=1, common_fat=fat, topology=pairs.topology(1), extra="unused",
                   efi_sha256="a"*64, system_files=index.metadata(client, False))
        result = public.public(row, done=True)
        self.assertNotIn("unused", json.dumps(result))
        self.assertEqual(result["network"], False)
        self.assertEqual(set(result["host_frame_bounds"]["events"]), set(short.EVENTS))
        for name in ("pid", "efi_sha256", "stage"):
            with self.assertRaises(ValueError):
                public.public(dict(row, **{name: "unused"}), done=True)
        bad = deepcopy(row)
        bad["host_observed_ns"]["extra"] = "unused"
        with self.assertRaises(ValueError):
            public.public(bad, done=True)


if __name__ == "__main__":
    unittest.main()
