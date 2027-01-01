import hashlib
import io
import json
from pathlib import Path
from types import SimpleNamespace
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch

import desktop_release as release


TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
LOAD = "desktop: load wayland pid=2 mapping+image=17ms sdk_pages=0\n"
WINDOW = "desktop: native window opened wayland pid=2 mount_ms=23\n"
EXIT = "desktop job wayland exit=1 slices=8 pid=2 ap_ticks=0 ap_calls=0\n"


class VendorProgram(unittest.TestCase):
    def test_client_mode_requires_the_preselected_private_pair(self):
        validate = TRIAL["page_requirements"]
        flags = dict(widget=False, widget_file=False, widget_map=False, first_run=False,
                     offline_page=False, jitless=True, origin_root=Path("pinned"),
                     app=release.bundle.PROFILE, resources=True)
        self.assertIsNone(validate(SimpleNamespace(**flags)))
        for key, value in (("app", "discord"), ("app", "yandex"), ("origin_root", None), ("resources", False)):
            with self.subTest(option=key):
                self.assertIsNotNone(validate(SimpleNamespace(**{**flags, key: value})))

    def test_origin_watch_requires_private_media_and_never_accepts_a_late_window(self):
        validate = TRIAL["page_requirements"]
        flags = dict(widget=False, widget_file=False, widget_map=False, first_run=False,
                     offline_page=False, jitless=False, origin_root=Path("pinned"),
                     app=release.bundle.PROFILE, resources=True, origin_watch=True)
        self.assertIsNone(validate(SimpleNamespace(**flags)))
        for key, value in (("app", "yandex"), ("origin_root", None), ("resources", False)):
            with self.subTest(option=key):
                self.assertIn("--origin-watch", validate(SimpleNamespace(**{**flags, key: value})))
        trial = TRIAL["trial"]
        with self.assertRaisesRegex(ValueError, "offline pinned origin"):
            trial(None, None, None, None, app=release.bundle.PROFILE, program=None, pins={}, origin_watch=True)
        ns = trial.__globals__
        pin = (1, "a"*64)
        for watch, target, result, final in (
                (False, 62, "no_window", None),
                (True, None, "no_window", "no_window"),
                (True, 62, "no_window", "window_candidate"),
                (True, 45, "no_window", "window_candidate"),
                (True, 5, "window_candidate", "window_candidate")):
            with self.subTest(watch=watch, target=target), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                serial = root / "serial.log"
                serial.write_text("boot\n"+LOAD)
                now = 0

                def sleep(seconds):
                    nonlocal now
                    now += round(seconds * 1e9)
                    if target is not None and now >= target * 1e9:
                        serial.write_text("boot\n"+LOAD+WINDOW)

                def capture(name, **kwargs):
                    nonlocal now
                    if name == "selected":
                        return object()
                    start = now
                    (root / f"release-{name}.ppm").touch()
                    now += 10_000_000
                    return object(), SimpleNamespace(start=start, finish=now)

                def select(qmp, log, key, remember, **kwargs):
                    remember("selected")
                    return "boot\n", (1, 1)

                with (patch.dict(ns, actions=Mock(return_value=(None, None, capture, None)),
                                 time=SimpleNamespace(monotonic_ns=lambda: now, sleep=sleep),
                                 changed=Mock(return_value=.1)),
                      patch.dict(ns["USB"], select=select, press_run=Mock(return_value=(0, 1))),
                      patch.dict(ns["DISK"], media_stats=Mock(side_effect=[(0, 0), (512, 1)])),
                      patch.dict(ns["BUILD"], readback=Mock(return_value=pin)),
                      patch.object(ns["desktop_usb"], "require_protected"),
                      patch.object(ns["discord_client"], "linkage", return_value={}),
                      patch("builtins.print")):
                    def probe():
                        trial(Mock(), root, root, None, app=release.bundle.PROFILE, program=Path(release.bundle.NAME),
                              pins={release.bundle.LIBRARY_PATH: pin}, origin_watch=watch)
                    if result == "no_window":
                        with self.assertRaisesRegex(ValueError, "interaction not confirmed"):
                            probe()
                    else:
                        probe()
                data = json.loads((root / "results.json").read_text())
                self.assertEqual(data["result"], result)
                self.assertEqual(len(data["screenshots_ns"]), len(list(root.glob("release-??.ppm"))))
                self.assertLessEqual(len(data["screenshots_ns"]), 96 if watch else 60)
                if not watch:
                    self.assertNotIn("origin_watch", data)
                    self.assertTrue(45e9 <= now < 47e9)
                    continue
                observation = data["origin_watch"]
                self.assertEqual(observation["launch_result"], result)
                self.assertEqual(observation["observed_result"], final)
                self.assertEqual(observation["continued"], result == "no_window")
                self.assertEqual(observation["late_window_observed"], target in (45, 62))
                if target is None:
                    self.assertTrue(90e9 <= now < 90.1e9)
                elif target in (45, 62):
                    self.assertGreater(data["window_log_ns"], 45e9)
                    self.assertLess(now, 70e9)
                else:
                    self.assertLess(now, 11e9)

    def test_origin_watch_correlates_only_unambiguous_observations(self):
        summary = TRIAL["watch_summary"]
        rows = [dict(turns=n, activity=dict(primary={}, clock=dict(elapsed_ms=t, main_ms=25600)))
                for n, t in [(8192, 20200), (16384, 36800), (32768, 69800)]]
        marks = [dict(turns=n, lower_ns=a*10**9, upper_ns=b*10**9)
                 for n, a, b in [(8192, 18, 21), (16384, 35, 37), (32768, 67, 70)]]
        job = dict(startup=rows)
        result = summary(job, "no_window", marks, True, None)
        self.assertEqual(result["last_before_turn"], 16384)
        self.assertEqual(result["first_after_turn"], 32768)
        self.assertEqual(result["guest_elapsed_ms"], 33000)
        self.assertTrue(result["previous_main_deadline_reached"])
        marks[2]["lower_ns"] = 44_000_000_000
        overlap = summary(job, "no_window", marks, True, None)
        self.assertIsNone(overlap["first_after_turn"])
        self.assertNotIn("previous_main_deadline_reached", overlap)

    def test_client_mode_receipt_matches_only_the_queued_process_even_before_a_window(self):
        trial = TRIAL["trial"]
        ns = trial.__globals__
        mode = "usb-jitless: pid=2\n"
        pin = (1, "a"*64)
        for enabled, log, valid in ((False, "", True), (True, mode, True), (False, mode, False),
                                    (True, "", False), (True, mode*2, False), (True, mode.replace("2", "3"), False)):
            with self.subTest(enabled=enabled, log=log), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "serial.log").write_text("boot\n"+LOAD+log+EXIT)
                (root / "release-00.ppm").touch()
                capture = Mock(return_value=(None, Mock(start=198, finish=200)))
                with (patch.dict(ns, actions=Mock(return_value=(None, None, capture, None))),
                      patch.dict(ns["USB"], select=Mock(return_value=("boot\n", (1, 1))),
                                 press_run=Mock(return_value=(100, 180))),
                      patch.dict(ns["DISK"], media_stats=Mock(side_effect=[(0, 0), (512, 1)])),
                      patch.dict(ns["BUILD"], readback=Mock(return_value=pin)),
                      patch.object(ns["desktop_usb"], "require_protected"),
                      patch.object(ns["discord_client"], "linkage", return_value={}),
                      patch("builtins.print"),
                      self.assertRaisesRegex(ValueError, "interaction not confirmed" if valid else "comparison mode|mode outside queue admission")):
                    trial(Mock(), root, root, None, app=release.bundle.PROFILE, program=Path(release.bundle.NAME),
                          pins={release.bundle.LIBRARY_PATH: pin}, jitless=enabled)
                if valid:
                    report = json.loads((root / "results.json").read_text())
                    self.assertEqual(report["result"], "exited")
                    self.assertIs(report["jitless_requested"], enabled)
                    self.assertIsNone(report["window_log_ns"])

    def test_startup_receipts_use_existing_capture_bounds_without_assuming_guest_speed(self):
        sample = TRIAL["startup_observed"]
        marks, job = [], {"startup": []}
        sample(marks, job, [20], 15)
        job["startup"].append(dict(turns=0))
        sample(marks, job, [20, 41], 32)
        sample(marks, job, [20, 41, 90], 80)
        job["startup"].extend([dict(turns=1), dict(turns=2)])
        sample(marks, job, [20, 41, 90, 300], 278)
        self.assertEqual(marks, [dict(turns=0, frame=1, lower_ns=0, upper_ns=32),
                                 dict(turns=1, frame=3, lower_ns=41, upper_ns=278),
                                 dict(turns=2, frame=3, lower_ns=41, upper_ns=278)])
        with self.assertRaises(ValueError):
            sample(marks, {}, [20, 41, 90, 300], 278)
        for invalid in (40, 301):
            with self.assertRaises(ValueError):
                sample([], job, [20, 41, 90, 300], invalid)

    def test_client_timeout_records_activity_without_certifying_a_window(self):
        trial = TRIAL["trial"]
        ns = trial.__globals__
        prefix = ("usb-loading: pid=2 turns=0 calls=0 timers=0 unsupported=0 children=0 clients=0"
                  " protocol=0 commits=0 read=0 mapped=0 phase=1 free_bytes=32 free_blocks=2 used_frames=3")
        activity = (" origin=1/0/0 waits=0/0/1/0/0/0/0/0/0/0/0/0/0"
                    " seen=0 leader=0 recent=- errors=- files=-")
        pin = (1, "a"*64)
        addon = activity + " services=" + "0/" * 46 + "1"
        for app, detail, present, valid in [
            (release.bundle.PROFILE, activity, False, True),
            (release.bundle.PROFILE, "", False, False), ("yandex", activity, False, False),
            (release.bundle.PROFILE, addon, True, True),
            (release.bundle.PROFILE, addon, False, False),
            (release.bundle.PROFILE, activity, True, False),
        ]:
            inputs = {release.bundle.LIBRARY_PATH: pin}
            if present:
                inputs[release.bundle.ADDON_PATH] = pin
            with self.subTest(app=app, detail=detail), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "serial.log").write_text("boot\n" + LOAD + prefix + detail + "\ngui stats updates_per_s=2\n")
                (root / "release-00.ppm").touch()
                capture = Mock(return_value=(None, Mock(start=198, finish=200)))
                with (patch.dict(ns, actions=Mock(return_value=(None, None, capture, None))),
                      patch.dict(ns["USB"], select=Mock(return_value=("boot\n", (1, 1))),
                                 press_run=Mock(return_value=(100, 180))),
                      patch.dict(ns["DISK"], media_stats=Mock(side_effect=[(0, 0), (512, 1)])),
                      patch.dict(ns["BUILD"], readback=Mock(return_value=pin)),
                      patch.object(ns["desktop_usb"], "require_protected"),
                      patch.object(ns["discord_client"], "linkage", return_value={}),
                      patch.object(ns["desktop_vcpu"], "sample", return_value={"kvm": True}) as sample,
                      patch("builtins.print"),
                      self.assertRaisesRegex(ValueError, "interaction not confirmed" if valid else "unexpected offline")):
                    trial(Mock(), root, root, None, app=app, program=Path(release.bundle.NAME),
                          pins=inputs)
                if valid:
                    sample.assert_called_once()
                    report = json.loads((root / "results.json").read_text())
                    self.assertEqual(report["result"], "no_window")
                    self.assertEqual(report["timeout_cpu"], {"kvm": True})
                    self.assertEqual(report["gui_reports"], 1)
                    self.assertEqual(report.get("addon_on_medium", False), present)
                    self.assertFalse(report["private_executable"])
                    if present:
                        observed = report["job"]["startup"][0]["activity"]["services"]["addon"]
                        self.assertEqual(observed, dict(verified=False, rx_mapped=False))
                    self.assertEqual(report["startup_observed"],
                                     [dict(turns=0, frame=0, lower_ns=0, upper_ns=98)])
                    self.assertNotIn("failure", report["job"])
                    self.assertEqual(report["job"]["startup"][0]["activity"]["primary"]["main"], "ready")
                else:
                    sample.assert_not_called()

    def test_default_browser_arguments_still_require_the_mapped_widget_and_owner(self):
        validate = TRIAL["page_requirements"]
        flags = dict(widget=True, widget_map=True, widget_file=True, first_run=True,
                     offline_page=True, jitless=False, crashpad_root=Path("pinned"))
        self.assertIsNone(validate(SimpleNamespace(**flags)))
        for flag in ("widget", "widget_map", "widget_file", "first_run", "offline_page", "crashpad_root"):
            with self.subTest(flag=flag):
                self.assertIsNotNone(validate(SimpleNamespace(**{**flags, flag: False})))
        for file, mapped in ((False, False), (True, False), (True, True)):
            old = dict(flags, jitless=True, widget_file=file, widget_map=mapped)
            self.assertIsNone(validate(SimpleNamespace(**old)))
        ordinary = dict(flags, widget=False, widget_file=False, widget_map=False)
        self.assertIsNone(validate(SimpleNamespace(**ordinary)))

    def test_only_selected_ordinary_executable_may_be_copied(self):
        def copy(mode=0o755, kind=tarfile.REGTYPE, data=b"main", count=1, sparse=False):
            def archive(_, accept):
                for _ in range(count):
                    member = tarfile.TarInfo("program")
                    member.type, member.mode, member.size = kind, mode, 4
                    member.sparse = [(0, 4)] if sparse else None
                    with patch.object(tarfile.TarFile, "extractfile", return_value=io.BytesIO(data)):
                        accept(Path("program"), member, tarfile.TarFile)
            result = io.BytesIO()
            with patch.object(release.deb, "archive_members", archive):
                release.copy_member(None, "/program", 4, result)
            return result.getvalue()
        self.assertEqual(copy(), b"main")
        for row in (dict(mode=0o644), dict(mode=0o2755), dict(mode=0o4755), dict(sparse=True),
                    dict(kind=tarfile.SYMTYPE), dict(kind=tarfile.LNKTYPE), dict(data=b"short"),
                    dict(data=b""), dict(count=2), dict(count=0)):
            with self.subTest(case=row), self.assertRaises(ValueError):
                copy(**row)

    def test_release_digest_is_checked_before_parsing_and_output_cannot_replace_a_link(self):
        body = b"four"
        entry = "/usr/share/discord/discord"
        def downloaded(url, hosts, path, size):
            path.write_bytes(body)
        with tempfile.TemporaryDirectory() as folder, \
                patch.object(release.upstream, "download", downloaded), \
                patch.object(release.upstream, "discord_release") as reviewed, \
                patch.object(release, "copy_member") as copy:
            root = Path(folder)
            with patch.dict(release.PROGRAMS, discord=("0"*64, 4, entry, 4)):
                with self.assertRaises(ValueError):
                    release.download("discord", root)
            reviewed.assert_not_called()
            copy.assert_not_called()
            target = root / "existing"
            target.write_bytes(b"keep")
            (root / "discord").symlink_to(target)
            with patch.dict(release.PROGRAMS, discord=(hashlib.sha256(body).hexdigest(), 4, entry, 4)):
                with self.assertRaises(FileExistsError):
                    release.download("discord", root)
            self.assertEqual(target.read_bytes(), b"keep")

    def test_runtime_does_not_publish_an_unverified_module(self):
        with tempfile.TemporaryDirectory() as folder, \
                patch.dict(release.EXTRA, contents=lambda *args: None, member=lambda *args: None,
                           convert=lambda *args: b"bad"):
            output = Path(folder) / "extra"
            with self.assertRaisesRegex(ValueError, "unreviewed system module"):
                release.runtime(None, None, output)
            self.assertFalse(output.exists())


class Lifecycle(unittest.TestCase):
    def test_enter_requires_complete_delivery_to_the_current_live_window(self):
        ready = TRIAL["keyboard_ready"]
        serial = Mock()
        first = "usb-key: pid=2 queued=1 shown=1 receivers=1 delivered=1 frames=7 parked=1 protocol=0\n"
        def row(n):
            return f"usb-strokes: pid=2 events={n} delivered={n} previous=3 focused=1 committed=0\n"
        before = "boot\n"
        prefix = before + LOAD + WINDOW + first
        early = prefix + "".join(map(row, (2, 4, 8, 16, 32, 64, 124)))
        full = early + row(125)
        with patch.object(TRIAL["time"], "sleep") as pause:
            serial.read_text.side_effect = (early, full[:-1], full)
            self.assertTrue(ready(before, serial, 2, 125))
            self.assertEqual(pause.call_count, 2)
            serial.read_text.side_effect = None
            serial.read_text.return_value = full
            self.assertFalse(ready(before, serial, 3, 125))
            for current in (before, before + LOAD + WINDOW, prefix, early, full[:-1], full + EXIT,
                            full + row(126), full + "Orbita OS panic: test\n", full.replace(WINDOW, ""),
                            full.replace("protocol=0", "protocol=1"), full.replace("boot", "new boot"),
                            full.replace("delivered=125 previous=3 focused=1", "delivered=124 previous=0 focused=0"),
                            full.replace("pid=2 events=125", "pid=3 events=125")):
                with self.subTest(tail=current[-80:]):
                    serial.read_text.reset_mock()
                    serial.read_text.return_value = current
                    self.assertFalse(ready(before, serial, 2, 125))
                    self.assertLessEqual(serial.read_text.call_count, 6)

    def test_movie_uses_observed_intervals_and_only_known_frame_names(self):
        timeline = TRIAL["timeline"]
        self.assertEqual(timeline([350_000_000, 610_000_000]).splitlines(), [
            "ffconcat version 1.0", "file release-selected.ppm", "duration 0.350000000",
            "file release-00.ppm", "duration 0.260000000", "file release-01.ppm"])
        self.assertTrue(timeline(list(range(1, 97)), navigation=True).endswith("file release-95.ppm\n"))
        with self.assertRaises(ValueError):
            timeline(list(range(1, 98)), navigation=True)
        for frames in ([], [0], [2, 1], [1, 1], [True], list(range(1, 62))):
            with self.assertRaises(ValueError):
                timeline(frames)

    def test_exit_or_job_receipt_alone_is_not_a_window(self):
        observe = TRIAL["observe"]
        status = TRIAL["status"]
        for log, samples, expected in (
                ("", [], "not_admitted"), (LOAD, [], "no_window"), (LOAD + EXIT, [], "exited"),
                (LOAD + WINDOW, [.2], "unconfirmed_frame"),
                (LOAD + WINDOW, [.2, .01], "unconfirmed_frame"),
                (LOAD + WINDOW, [.2, .2], "window_candidate"),
                (LOAD + WINDOW + EXIT, [.2, .2], "exited")):
            self.assertEqual(status(observe("boot", "boot"+log), samples), expected)
        self.assertEqual(observe("", LOAD+WINDOW[:-1]), dict(mapping_ms=17, pid=2))
        self.assertNotIn("private", str(observe("", LOAD+"private\n"+WINDOW)))
        self.assertEqual(observe("", LOAD+EXIT)["exit"], 1)

    def test_fixed_pre_window_receipt_is_accepted_only_for_its_failed_owner(self):
        receipt = ("usb-failure: pid=2 error=1 calls=22 unsupported=1 children=0 clients=0 "
                   "protocol=0 commits=0 opened=2 used=1 opens=3 read=60 mapped=0 "
                   "terminal=2 recent=1/257/2/1,2/512/255/255 "
                   "errors=1/257/2/1 files=1/7/1,2/3/3\n")
        fault = EXIT.replace("exit=1 ", "exit=139 ")
        observe = TRIAL["observe"]
        self.assertEqual(observe("", LOAD + receipt[:-1]), {"pid": 2, "mapping_ms": 17})
        job = observe("", LOAD + receipt + fault)
        self.assertEqual(job["failure"]["recent"], [[1, 257, 2, 1], [2, 512, 255, 255]])
        self.assertEqual(job["failure"]["files"], [[1, 7, 1], [2, 3, 3]])
        # A real exit_group(139) must not be diagnosed as a processor fault.
        normal = receipt.replace("error=1", "error=0").replace("terminal=2", "terminal=0")
        self.assertEqual(observe("", LOAD + normal + fault)["failure"]["error"], 0)
        for bad in (receipt, LOAD+receipt+receipt, LOAD+WINDOW+receipt, LOAD+receipt+WINDOW,
                    LOAD+fault+receipt, LOAD+receipt+EXIT, LOAD+normal+EXIT.replace("exit=1", "exit=0")):
            with self.subTest(row=bad), self.assertRaises(ValueError):
                observe("", bad)
        for a, b in (("pid=2", "pid=3"), ("files=1/7/1", "files=/tmp/file"),
                     ("clients=0", "clients=0 text=secret"), ("error=1", "error=0"),
                     ("calls=22", "calls=0"), ("commits=0", "commits=" + str(1 << 64)),
                     ("1/7/1", "1/7/11"), ("2/512", "2/513"), ("255/255", "254/255"),
                     ("2/3/3", "0/3/3"), ("errors=1/257/2", "errors=1/257/0"),
                     ("files=1/7/1", "files=" + ",".join(["1/7/1"]*8)),
                     ("terminal=2", "terminal=1"), ("calls=22", "calls=02"),
                     ("opens=3", "opens=1"), ("used=1", "used=3"), ("used=1", "used=0"),
                     ("read=60", "read=0"), ("opened=2", "opened=33")):
            with self.subTest(field=b), self.assertRaises(ValueError):
                observe("", LOAD + receipt.replace(a, b) + fault)

    def test_browser_mode_must_follow_queueing_before_any_frame_or_stop(self):
        observe = TRIAL["observe"]
        mode = "usb-jitless: pid=2\r\n"
        for end in ("", WINDOW, EXIT):
            self.assertEqual(observe("", LOAD+mode+end), observe("", LOAD+end))
        for bad in (mode, mode+LOAD, LOAD+mode+mode, LOAD+WINDOW+mode, LOAD+EXIT+mode,
                    LOAD+mode.replace("pid=2", "pid=3"), LOAD+"extra "+mode):
            with self.subTest(row=bad), self.assertRaises(ValueError):
                observe("", bad)

    def test_pre_window_progress_belongs_only_to_the_mapped_job(self):
        observe = TRIAL["observe"]
        mode = "usb-jitless: pid=2\n"
        first = ("usb-loading: pid=2 turns=0 calls=0 timers=0 unsupported=0 children=0 "
                 "clients=0 protocol=0 commits=0 read=0 mapped=0\r\n")
        def mark(n):
            return first.replace("turns=0", f"turns={n}").replace("calls=0", f"calls={n * 13}")
        batch = first + "".join(mark(1 << i) for i in range(13))
        start = LOAD+mode
        job = observe("", start+batch+WINDOW, final=True)
        self.assertEqual(len(job["startup"]), 14)
        self.assertEqual(job["startup"][-1]["calls"], 4096*13)
        self.assertEqual(observe("", start+first[:-2]), observe("", start))
        self.assertEqual(observe("", start+first+mark(1)+EXIT)["exit"], 1)
        for bad in (first+start, start+first[:-2], start+WINDOW+first, start+EXIT+first,
                    LOAD+first+mode, start+first+first, start+mark(1), start+batch+mark(8192),
                    start+first+mark(1)+mark(2).replace("calls=26", "calls=8"),
                    start+first+mark(2), start+first.replace("pid=2", "pid=3"),
                    start+first.replace("timers=0", "timers=00"),
                    start+first.replace("mapped=0", f"mapped={1 << 64}"),
                    start+first.replace("unsupported=0", "unsupported=1"),
                    start+first.replace("clients=0", "clients=0 payload=text")):
            with self.subTest(data=bad), self.assertRaises(ValueError):
                observe("", bad, final=True)
        with self.assertRaises(ValueError):
            observe(first, first+start, final=True)

    def test_pre_window_memory_is_a_snapshot_and_display_progress_is_cumulative(self):
        observe = TRIAL["observe"]
        def sample(n, phase, extra):
            return (f"usb-loading: pid=2 turns={n} calls={n} timers=0 unsupported=0 children=0 "
                    f"clients={int(phase >= 2)} protocol=0 commits={int(phase == 4)} read=0 mapped=0"
                    f" phase={phase} free_bytes={32+extra*8} free_blocks={1+extra} used_frames={8-extra}\n")
        turns = (0, 1, 2, 4, 8, 16, 32, 64, 128, *range(256, 513, 32), 1024, 2048, 4096)
        rows = [sample(n, min(4, i), i % 3) for i, n in enumerate(turns)]
        job = observe("", LOAD + "".join(rows) + WINDOW, final=True)
        self.assertEqual([item["turns"] for item in job["startup"]], list(turns))
        self.assertEqual([item["phase"] for item in job["startup"][:5]], list(range(5)))
        self.assertEqual(job["startup"][-1]["used_frames"], 6)
        for index in range(len(rows)-1):
            with self.assertRaises(ValueError):
                observe("", LOAD + "".join(rows[:index] + rows[index+1:]))
        old = rows[0].split(" phase=")[0] + "\n"
        second = rows[1].split(" phase=")[0] + "\n"
        for bad in (old+rows[1], rows[0]+second, sample(0, 3, 0)+sample(1, 2, 0),
                    sample(0, 5, 0), rows[2].replace("turns=2", "turns=0").replace("clients=1", "clients=0"),
                    sample(0, 4, 0).replace("commits=1", "commits=0"),
                    rows[0].replace("free_bytes=32", "free_bytes=0"),
                    rows[0].replace("free_bytes=32", "free_bytes=33"),
                    rows[0].replace("free_blocks=1", "free_blocks=3"),
                    rows[0].replace("free_blocks=1", "free_blocks=0"),
                    rows[0].replace("used_frames=8", f"used_frames={1<<52}"),
                    rows[0].replace("used_frames=8", "used_frames=8 data=test")):
            with self.subTest(row=bad), self.assertRaises(ValueError):
                observe("", LOAD+bad, final=True)

    def test_missing_browser_window_saves_public_evidence_and_fails(self):
        trial = TRIAL["trial"]
        ns = trial.__globals__
        mode = "usb-jitless: pid=2\n"
        failure = ("usb-failure: pid=2 error=1 calls=2 unsupported=0 children=0 clients=0 "
                   "protocol=0 commits=0 opened=0 used=0 opens=0 read=0 mapped=0 "
                   "terminal=2 recent=- errors=- files=-\n")
        trap = ("Orbita OS FAULT: #PF page fault rip=0xcafe cr2=0x0 err=0x2 cs=0x8 "
                "rsp=0xabc code=private details\r\n")
        progress = ("usb-loading: pid=2 turns=0 calls=0 timers=0 unsupported=0 children=0 "
                    "clients=0 protocol=0 commits=0 read=0 mapped=0\n")
        for rows, result in (("", "not_admitted"), (LOAD+mode, "no_window"),
                             (LOAD+mode+progress, "no_window"),
                             (LOAD+mode+failure, "failed_before_window"),
                             (LOAD+mode+failure+EXIT.replace("exit=1 ", "exit=139 "), "exited"),
                             (LOAD+"Orbita OS: allocation failure size=524288 align=16\n", "kernel_stopped"),
                             (LOAD+mode+trap, "kernel_stopped"),
                             (LOAD+mode+WINDOW+"Orbita OS panic: private details\n", "kernel_stopped")):
            with self.subTest(result=result), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                activity = "Orbita OS: gui stats updates_per_s=3\n"
                (root / "serial.log").write_text("boot\n"+rows+activity+"private details\n"
                                                + "gui stats updates_per_s=1")
                program = Path("yandex_browser")
                trace = root / "usb-reads.trace"
                trace.write_bytes(b"before selection\n")
                pin = (1, "a"*64)
                pins = {release.private.WIDGET_PATH: pin}
                qmp = Mock()

                def capture(label, **kw):
                    (root / f"release-{label}.ppm").touch()
                    if label != "selected":
                        with trace.open("ab") as f:
                            f.write(b"scsi_disk_dma_command_READ Read (sector 4064, count 1)\n")
                    return None, Mock(start=198, finish=200)

                def select(*args, **kwargs):
                    args[3]("selected")
                    return "boot\n", (1, 1)

                with (patch.dict(ns, actions=Mock(return_value=(None, None, capture, None))),
                      patch.dict(ns["USB"], select=select, press_run=Mock(return_value=(100, 180))),
                      patch.dict(ns["DISK"], media_stats=Mock(side_effect=[(0, 0), (512, 1)])),
                      patch.dict(ns["BUILD"], readback=Mock(return_value=pin)),
                      patch.object(ns["desktop_usb"], "require_protected"),
                      patch.object(ns["desktop_vcpu"], "sample", return_value={"kvm": True}) as cpu,
                      patch.object(ns["desktop_usb_reads"].placement, "allocation_for",
                                   return_value={"first_data_lba": 4000, "sectors_per_cluster": 8,
                                                 release.private.WIDGET_PATH: [10, 10]}),
                      patch.object(ns["time"], "monotonic_ns", return_value=66_000_000_000),
                      patch("builtins.print"),
                      self.assertRaisesRegex(ValueError, "kernel stopped" if result == "kernel_stopped"
                                             else "upstream browser launch unconfirmed")):
                    trial(qmp, root, root, None, app="yandex", program=program, pins=pins,
                          first_run=True, offline_page=True, jitless=True, widget_file=True, widget_map=True)
                report = json.loads((root / "results.json").read_text())
                self.assertEqual(report["result"], result)
                if progress in rows:
                    cpu.assert_called_once_with(qmp)
                    self.assertEqual(report["timeout_cpu"], {"kvm": True})
                else:
                    cpu.assert_not_called()
                    self.assertNotIn("timeout_cpu", report)
                if result == "kernel_stopped":
                    self.assertFalse(report["interaction_confirmed"] or report["navigation_confirmed"])
                    expected = dict(kind="cpu", vector=14) if trap in rows else (
                        dict(kind="panic") if WINDOW in rows else dict(kind="allocation", size=524288, align=16))
                    self.assertEqual(report["kernel_stop"], expected)
                    self.assertNotIn("0xcafe", str(report))
                    self.assertEqual(report["job"]["pid"], 2)
                    self.assertEqual(report["usb_reads"]["tail"], [] if WINDOW in rows else [[1, 0, 1]])
                    self.assertNotIn("private details", str(report))
                    self.assertTrue((root / "capture.ffconcat").is_file())
                    qmp.call.assert_not_called()
                    continue
                self.assertIs(report["jitless_requested"], True if rows else None)
                self.assertIsNone(report["private_widget"]["payload_verified"])
                self.assertIsNone(report["window_log_ns"])
                self.assertEqual(report["gui_reports"], 1)
                self.assertEqual(report["usb_reads"]["tail"], [[1, 0, 1]])
                self.assertFalse(report["usb_reads"]["window_observed"])
                self.assertTrue(report["usb_reads"]["matches_device_bytes"])
                self.assertFalse(report["navigation_confirmed"])
                self.assertFalse(report["interaction_confirmed"])
                self.assertEqual(report["first_run"]["presses"], [])
                self.assertEqual(report["page"]["presses"], [])
                self.assertNotIn("private details", str(report))
                self.assertEqual((root / "capture.ffconcat").read_text(), TRIAL["timeline"]([100]))
                qmp.call.assert_not_called()

    def test_reject_replays_foreign_owners_and_other_launch_paths(self):
        for row in (LOAD+LOAD, WINDOW, LOAD+EXIT+WINDOW, LOAD+WINDOW+WINDOW,
                    LOAD+WINDOW.replace("pid=2", "pid=1"), LOAD+EXIT.replace("pid=2", "pid=1"),
                    LOAD.replace("sdk_pages=0", "sdk_pages=1"), "desktop: load telegram\n",
                    "desktop: load elf \n", "PANIC:\n", "desktop: builtin terminal\n"):
            with self.subTest(row=row), self.assertRaises(ValueError):
                TRIAL["observe"]("", row)
        with self.assertRaises(ValueError):
            TRIAL["observe"]("first", "second")


if __name__ == "__main__":
    unittest.main()
