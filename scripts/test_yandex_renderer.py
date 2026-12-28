"""Host-only checks for the separate, unprimed Yandex HTML run."""
import contextlib
from io import StringIO
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).parent))
import test_chromium_window as window

probe = window.probe
document = probe["document"]
HEADER, _, VERSION = window.BOOT.partition("native:")
TRANSFER = "packages: read on demand bytes=381020499 cluster=90\r\n"
READ = (TRANSFER + "linux: Wayland file bytes=381020499 max_bytes=524288 slices=727 "
        "read_us=46000 max_us=224\r\n")
START = window.START.replace("name=chromium", "name=yandex_browser").replace(
    "linux: Wayland mapped", READ + "linux: Wayland mapped")
VERSION = TRANSFER + "native:" + VERSION.replace("stdout=24", "stdout=20")
LOG = HEADER + START + window.FIRST + window.STOP + VERSION
PAGE = dict(initial=1.0, clicked=True, after=.99, response_ms=1024)
PROOF = dict(window.PROOF, version={"case": "yandex", "number": "26.12.1.2549"},
             window_first=True, window_bytes=381020499, browser="yandex",
             accelerator="kvm", renderer_test=True, url=document.URL, document=PAGE)


class YandexRenderer(unittest.TestCase):
    def test_requires_a_fresh_kvm_window_and_a_real_transition(self):
        check = probe["check"]
        self.assertEqual(check(LOG, PROOF)["reason"], "document_verified")
        for change in (dict(renderer_test=False), dict(window_first=False), dict(accelerator="tcg"),
                       dict(diagnostic_jitless=True), dict(url="about:blank"), dict(document=None),
                       dict(version={"case": "chromium"}), dict(record_window=True),
                       dict(recording_truncated=True), dict(launch_verified=False)):
            with self.subTest(change=change):
                self.assertFalse(check(LOG, dict(PROOF, **change))["passed"])
        for change in (dict(clicked=1), dict(initial=.94), dict(after=.94), dict(response_ms=True),
                       dict(response_ms=0), dict(response_ms=180001), dict(after=float("nan"))):
            row = check(LOG, dict(PROOF, document=dict(PAGE, **change)))
            self.assertEqual(row["reason"], "document_not_verified")
        for log in (LOG.replace("frames=4", "frames=1").replace("reused=3", "reused=1"),
                    LOG.replace("name=yandex_browser", "name=chromium"),
                    LOG.replace(START, TRANSFER + START), LOG.replace(VERSION, "")):
            self.assertFalse(check(log, PROOF)["passed"])

    def test_parent_success_and_click_do_not_hide_any_child_failure(self):
        for marker, reason in (
            ("linux: Wayland child faults stop groups=2", "child_fault"),
            ("linux: Wayland child faults stop groups=0", "invalid_child_faults"),
            ("linux: Wayland child faults", "invalid_child_faults"),
            ("linux: Wayland first child fault lookups=secret", "invalid_child_faults"),
            ("Orbita OS: user-mode fault - killing process, kernel continues", "user_fault"),
        ):
            log = LOG.replace("desktop job", marker + "\r\ndesktop job")
            row = probe["check"](log, PROOF)
            self.assertFalse(row["passed"])
            self.assertTrue(row["window_shown"])
            self.assertEqual((row["exit"], row["stage"], row["reason"]), (0, "closed", reason))
            self.assertNotIn("secret", json.dumps(row))

    def test_cli_rejects_fallback_or_v8_overrides_before_ever_starting_a_guest(self):
        for options in ([], ["--cpu-accelerator", "kvm", "--jitless"],
                        ["--yandex-no-first-run", "--jitless", "--cpu-accelerator", "tcg"]):
            args = ["probe", "--browser", "yandex", "--renderer-test", "--out", "unused", *options]
            with patch.object(sys, "argv", args), patch("gui_fixture.run") as run, \
                    contextlib.redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
                runpy.run_path(probe["__file__"], run_name="__main__")
            self.assertEqual(error.exception.code, 2)
            run.assert_not_called()

    def test_no_first_run_is_restricted_to_the_separate_yandex_document(self):
        for options in (["--browser", "yandex"], ["--renderer-test"], ["--browser", "yandex", "--renderer-test"]):
            args = ["probe", "--out", "unused", "--yandex-no-first-run", *options]
            with patch.object(sys, "argv", args), patch("gui_fixture.run") as run, \
                    contextlib.redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
                runpy.run_path(probe["__file__"], run_name="__main__")
            self.assertEqual(error.exception.code, 2)
            run.assert_not_called()
        trial = dict(PROOF, yandex_no_first_run=True)
        self.assertFalse(probe["check"](LOG, dict(trial, renderer_test=False))["passed"])
        self.assertFalse(probe["check"](LOG, dict(trial, document=None))["passed"])
        self.assertFalse(probe["check"](LOG, dict(trial, url="about:blank"))["passed"])
        self.drive(no_first_run=True)

    def test_unmodified_browser_receives_only_the_fixed_document_then_close_then_version(self):
        self.drive(no_first_run=False)

    def test_jitless_document_has_a_separate_verdict_and_full_checks(self):
        trial = dict(PROOF, diagnostic_jitless=True, yandex_no_first_run=True)
        check = probe["check"]
        self.assertEqual(check(LOG, trial)["reason"], "jitless_document_verified")
        for change in (dict(accelerator="tcg"), dict(window_first=False), dict(diagnostic_jitless=1),
                       dict(yandex_no_first_run=1), dict(document=None), dict(renderer_test=False),
                       dict(document=dict(PAGE, clicked=False)), dict(url="about:blank")):
            with self.subTest(change=change):
                self.assertFalse(check(LOG, dict(trial, **change))["passed"])
        self.drive(no_first_run=True, jitless=True)

    def drive(self, *, no_first_run, jitless=False):
        main = probe["main"]
        steps = []
        flag = "--no-first-run " if no_first_run else ""
        if jitless:
            flag = "--js-flags=--jitless " + flag
        launch = ("bg --window yandex_browser --ozone-platform=wayland --window-size=960,600 "
                  + flag + "--enable-logging=stderr " + document.URL)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            serial = root / "serial.log"
            out = root / "report"
            opts = probe["arguments"]("").parse_args(["--out", str(out), "--cpu-accelerator", "kvm"])
            opts.browser, opts.renderer_test, opts.record_window = "yandex", True, True
            opts.yandex_no_first_run = no_first_run
            opts.jitless = jitless

            def fixture(options, scenario, **settings):
                self.assertEqual(settings, dict(cpus=1, network=False, desktop_mode=(1920, 1080, 4096)))
                self.assertEqual(options.cpu_accelerator, "kvm")
                out.mkdir()
                serial.write_text(HEADER)
                scenario(None, out, root, None)
                (out / "serial.log").write_bytes(serial.read_bytes())

            def typed(line, send):
                steps.append(line)
                if line == "sh launch":
                    serial.write_text(HEADER + START + window.FIRST)
                elif line.endswith("--version > version"):
                    self.assertIn("desktop job wayland exit=0", serial.read_text())
                    serial.write_text(serial.read_text() + VERSION)

            def key(*codes):
                if codes == ("alt", "f4"):
                    steps.append("close")
                    serial.write_text(serial.read_text() + window.STOP)

            def capture(name, *, settle=True):
                self.assertEqual(settle, name not in ("window", "clicked"))
                steps.append(name)
                color = {"window": document.INITIAL, "clicked": document.CLICKED, "settled": document.CLICKED}.get(name, (0, 0, 0))
                rgb = bytearray(bytes(color) * (1920 * 1080))
                if name == "window":
                    for x in range(520, 1260, 55):
                        i = 3 * (301 * 1920 + x)
                        rgb[i:i+30] = bytes(30)
                return 1920, 1080, rgb

            def guest(path, name):
                return {"launch": launch.encode(), "version": b"Yandex 26.12.1.2549\n"}[name]

            def noop(*args, **kwargs):
                pass

            gui = dict(wait_ready=noop, wait_for_gui_cycles=noop, disk_sync_count=noop,
                       wait_for_disk_sync=noop, type_console_text=typed, read_ppm=noop)
            commands = dict(probe["commands"], inspect=lambda *args: {"yandex_browser": 381020499})
            fake = dict(gui=gui, run=fixture, redirect=guest, commands=commands,
                        actions=lambda *args: (key, None, capture, None),
                        touch=lambda _, x, y, quick: steps.append((x, y, quick)))
            with patch.dict(main.__globals__, fake), patch("shutil.which", return_value="mtools"), \
                    patch("web_recording.recording", return_value=contextlib.nullcontext(None)) as record, \
                    contextlib.redirect_stdout(StringIO()):
                self.assertEqual(main(opts), 0)
            record.assert_called_once_with(None, out, noop, limit_s=1200)
            report = json.loads((out / "results.json").read_text())
            self.assertEqual(report["reason"], "jitless_document_verified" if jitless else "document_verified")
            self.assertIs(report.get("diagnostic_jitless", False), jitless)
            self.assertTrue(report["recorded"])
            self.assertIs(report.get("yandex_no_first_run", False), no_first_run)
            self.assertTrue(document.prove(report["document"]))
            self.assertEqual(steps, ["echo " + launch + " > launch", "terminal", "sh launch", "window",
                                     (960, 590, True), "clicked", "settled", "close", "closed", "yandex_browser --version > version"])


if __name__ == "__main__":
    unittest.main()
