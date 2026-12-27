"""Host tests for the graphical smoke-test helpers (no QEMU required)."""

import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock


spec = importlib.util.spec_from_file_location(
    "gui_smoke", Path(__file__).with_name("gui-smoke.py")
)
gui_smoke = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gui_smoke)


class GuiSmokeTests(unittest.TestCase):
    def test_appearance_waits_for_current_probe_and_spaces_the_settings_command(self):
        initial = "[app] appearance SDK: theme=dark lang=ru revision=0"
        override = "[app] appearance SDK override: independent, inherited and reset correctly"
        current = "[app] appearance SDK: theme=light lang=en revision=2"
        log = "\n".join((initial, override, "desktop: builtin terminal opened window=1",
                         "appearance theme=light lang=ru revision=1",
                         "appearance theme=light lang=en revision=2",
                         "Orbita OS: appearance saved", current))
        args = mock.Mock()
        # The old override is insufficient. Supply the later one on the next poll.
        checked = log + "\n" + override
        exited = checked + "\nOrbita OS: app sysinfo exited with code 0"
        args.serial.read_text.side_effect = [log] * 6 + [checked] * 2 + [exited] * 2
        args.serial.stat.return_value.st_size = len(exited)
        capture, send = mock.Mock(), mock.Mock()
        capture.return_value = (1920, 1080, b"")
        observe = mock.Mock(return_value=(.42, 1.0))
        actions = []
        send.side_effect = lambda name, **_: actions.append(name)
        with mock.patch.object(gui_smoke.time, "sleep"), \
                mock.patch.object(gui_smoke, "wait_for_appearance_redraw") as redraw, \
                mock.patch.object(gui_smoke, "settled_appearance", return_value=.3) as settled, \
                mock.patch.object(gui_smoke, "wait_for_gui_cycles",
                                  side_effect=lambda *a, **k: actions.append("frame")):
            self.assertTrue(gui_smoke.appearance_flow(args, capture, send, observe))
        self.assertEqual(args.serial.read_text.call_count, 10)
        redraw.assert_called_once_with(args.serial, len(exited), (1920, 1080))
        tail = [part for key in "open settings language"
                for part in ("spc" if key == " " else key, "frame")]
        tail += ["frame", "ret", "frame"]
        self.assertEqual(actions[-len(tail):], tail)
        before, predicate, name = observe.call_args.args
        self.assertIs(before, capture.return_value)
        self.assertEqual(name, "appearance-opening-en")
        settled.assert_called_once_with(args.serial, capture.return_value, capture)
        self.assertEqual(observe.call_args.kwargs["timeout"], 30)
        self.assertFalse(predicate(.019))
        self.assertTrue(predicate(.02))

    def test_settings_screenshot_must_be_stable_across_guest_reports(self):
        terminal, faint, moving, stable = [object() for _ in range(4)]
        changes = {faint: .0271, moving: .21, stable: .29}

        def delta(a, b):
            if a is terminal:
                return changes[b]
            return 0 if a is b else .10

        capture = mock.Mock(side_effect=[faint, faint, moving, stable, faint, stable, stable])
        with mock.patch.object(gui_smoke, "sample_diff", side_effect=delta), \
                mock.patch.object(gui_smoke, "wait_for_gui_cycles") as cycle:
            self.assertEqual(gui_smoke.settled_appearance(None, terminal, capture), .29)
        self.assertEqual(cycle.call_count, 7)
        self.assertEqual(capture.call_args_list, [mock.call("appearance-settings-en")] * 7)

    def test_settings_screenshot_cannot_succeed_on_terminal_or_timeout(self):
        with mock.patch.object(gui_smoke.time, "monotonic", side_effect=[0, 0, 1, 21]), \
                mock.patch.object(gui_smoke, "sample_diff", return_value=0.), \
                mock.patch.object(gui_smoke, "wait_for_gui_cycles"), self.assertRaises(TimeoutError):
            gui_smoke.settled_appearance(None, None, mock.Mock(), timeout=20)

    def test_appearance_waits_for_a_fresh_language_window_and_repaint(self):
        serial = mock.Mock()
        marker = b"desktop: builtin settings opened section=language window=2\r\n"
        repaint = b"gui raster frames=1 parallel=0 pixels_max=540000 cursor_only=0\n"
        prefix = b"Orbita OS: gui first frame (software) async AP\r\n" + marker + repaint
        opened = prefix + repaint + marker
        idle = opened + b"gui budget presented=0\ngui stats updates_per_s=0\n"
        caret = idle + b"gui raster frames=2 parallel=0 pixels_max=1787 cursor_only=0\n"
        serial.read_bytes.side_effect = [prefix, opened, idle, caret, caret + repaint]
        with mock.patch.object(gui_smoke.time, "sleep") as pause:
            gui_smoke.wait_for_appearance_redraw(serial, len(prefix), (1920, 1080))
        self.assertEqual(pause.call_count, 4)

    def test_appearance_requires_the_resolved_section_even_on_sync_gop(self):
        serial = mock.Mock()
        prefix = b"gui first frame (software)\n"
        marker = b"desktop: builtin settings opened section=language window=2\n"
        for invalid in (marker.replace(b"language", b"appearance"), marker.replace(b"2", b"0")):
            serial.read_bytes.return_value = prefix + invalid
            with self.assertRaisesRegex(AssertionError, "unexpected Settings window"):
                gui_smoke.wait_for_appearance_redraw(serial, len(prefix), (1920, 1080))
        serial.read_bytes.return_value = prefix + marker
        gui_smoke.wait_for_appearance_redraw(serial, len(prefix), (1920, 1080))

    def test_appearance_reports_missing_window_idle_display_and_guest_failure_separately(self):
        serial = mock.Mock()
        prefix = b"gui first frame (software) async AP\n"
        marker = b"desktop: builtin settings opened section=language window=2\n"
        for data, error in ((b"", "no new built-in Settings"), (marker, "pixels_max=0")):
            serial.read_bytes.return_value = prefix + data + b"gui stats updates_per_s=0\n"
            with mock.patch.object(gui_smoke.time, "sleep"), \
                    mock.patch.object(gui_smoke.time, "monotonic", side_effect=[0, 0, 66]):
                with self.assertRaisesRegex(TimeoutError, error):
                    gui_smoke.wait_for_appearance_redraw(serial, len(prefix), (1920, 1080))
        serial.read_bytes.return_value = prefix + b"Orbita OS: allocation failure size=4096\n"
        with self.assertRaisesRegex(RuntimeError, "stopped"):
            gui_smoke.wait_for_appearance_redraw(serial, len(prefix), (1920, 1080))

    def test_gui_waits_stop_on_guest_allocation_failure(self):
        serial = mock.Mock()
        serial.read_text.return_value = "Orbita OS: allocation failure size=4930975 align=1\n"
        with self.assertRaisesRegex(RuntimeError, "stopped"):
            gui_smoke.wait_ready(serial, "software", 1)
        with self.assertRaisesRegex(RuntimeError, "stopped"):
            gui_smoke.wait_for_gui_cycles(serial, count=1, timeout=1)

    def test_qmp_writes_one_json_command_per_line_and_skips_events(self):
        reader = io.BytesIO(b'{"QMP":{}}\r\n{"id":1,"return":{}}\r\n'
                            b'{"event":"RESUME"}\n{"id":2,"return":{"running":true}}\n')
        writer = io.BytesIO()
        session = gui_smoke.Qmp(reader, writer)
        self.assertEqual(session.call("query-status"), {"running": True})
        self.assertTrue(writer.getvalue().endswith(b"\n"))
        self.assertEqual([json.loads(line) for line in writer.getvalue().splitlines()], [
            {"execute": "qmp_capabilities", "arguments": {}, "id": 1},
            {"execute": "query-status", "arguments": {}, "id": 2},
        ])

    def test_ppm_preserves_a_whitespace_first_pixel(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "frame.ppm"
            rgb = b"\n \t"
            path.write_bytes(b"P6\n# QEMU\n1 1\n255\n" + rgb)
            self.assertEqual(gui_smoke.read_ppm(path), (1, 1, rgb))

    def test_crlf_after_ppm_header_does_not_consume_the_first_rgb_triplet(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "frame.ppm"
            rgb = b"\r\n "
            path.write_bytes(b"P6\r\n# QEMU\r\n1 1\r\n255\r\n" + rgb)
            self.assertEqual(gui_smoke.read_ppm(path), (1, 1, rgb))

    def test_ppm_rejects_a_truncated_frame(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "frame.ppm"
            path.write_bytes(b"P6\n1 1\n255\n\x00")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                gui_smoke.read_ppm(path)

    def test_difference_rejects_a_resolution_change(self):
        with self.assertRaisesRegex(ValueError, "resized"):
            gui_smoke.sample_diff((100, 100, b""), (50, 50, b""))

    def test_difference_distinguishes_blank_and_bright(self):
        dark = (100, 100, bytes(30_000))
        bright = (100, 100, b"\xff" * 30_000)
        self.assertEqual(gui_smoke.sample_diff(dark, dark), 0.0)
        self.assertEqual(gui_smoke.sample_diff(dark, bright), 1.0)

    def test_baseline_skips_repeated_splash_and_fade_on_both_desktops(self):
        dark = bytes(3)
        lit = b"\xff" * 3
        # Only the centre is lit during the splash, as on the GOP scanout.
        logo = (100, 100, dark * 4900 + lit * 200 + dark * 4900)
        fade = (100, 100, (dark * 50 + b"\x20" * 150) * 100)
        ready = (100, 100, (dark * 50 + lit * 50) * 100)
        for label in ("desktop", "workspace-desktop"):
            with self.subTest(label=label), mock.patch.object(gui_smoke.time, "sleep"):
                capture = mock.Mock(side_effect=[logo, logo, fade, ready, ready])
                self.assertEqual(gui_smoke.desktop_baseline(capture, label), ready)
                self.assertEqual(capture.call_args_list, [mock.call(label)] * 5)

    def test_baseline_fails_when_the_display_remains_flat(self):
        with self.assertRaisesRegex(TimeoutError, "did not appear"):
            gui_smoke.desktop_baseline(lambda _: (100, 100, bytes(30000)), "desktop", timeout=0)


if __name__ == "__main__":
    unittest.main()
