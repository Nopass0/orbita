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
        log = "\n".join((initial, override, "appearance theme=light lang=ru revision=1",
                         "appearance theme=light lang=en revision=2",
                         "Orbita OS: appearance saved", current))
        args = mock.Mock()
        # The old override is insufficient. Supply the later one on the next poll.
        args.serial.read_text.side_effect = [log] * 5 + [log + "\n" + override] * 2
        capture, send = mock.Mock(), mock.Mock()
        observe = mock.Mock(return_value=(.42, 1.0))
        actions = []
        send.side_effect = lambda name, **_: actions.append(name)
        with mock.patch.object(gui_smoke.time, "sleep"), \
                mock.patch.object(gui_smoke, "wait_for_gui_cycles",
                                  side_effect=lambda *a, **k: actions.append("frame")):
            self.assertTrue(gui_smoke.appearance_flow(args, capture, send, observe))
        self.assertEqual(args.serial.read_text.call_count, 7)
        tail = [part for key in "open settings language"
                for part in ("spc" if key == " " else key, "frame")]
        tail += ["frame", "ret", "frame"]
        self.assertEqual(actions[-len(tail):], tail)
        before, predicate, name = observe.call_args.args
        self.assertIs(before, capture.return_value)
        self.assertEqual(name, "appearance-settings-en")
        self.assertFalse(predicate(.019))
        self.assertTrue(predicate(.02))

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
