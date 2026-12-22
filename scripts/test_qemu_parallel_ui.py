"""Host checks for the timing parser and optional 60 Hz acceptance test."""
from pathlib import Path
import runpy
import sys
import unittest

qmp = runpy.run_path(str(Path(__file__).with_name("qemu-parallel-ui.py")))
reports, check = qmp["reports"], qmp["check_deadlines"]

BUDGET = "Orbita OS: gui budget presented=316 per_s=63.2 over_60hz=0 max_ms=15.44\r\n"
TIMING = ("Orbita OS: gui timings backend=gop frame_samples=256 frame_p95_ms=4.66 "
          "input_samples=249 input_p95_ms=5.32\r\n")


class TimingReports(unittest.TestCase):
    def test_only_finish_after_the_complete_timing_line(self):
        for end in range(len(TIMING)):
            self.assertEqual(reports(BUDGET + TIMING[:end]), [])
        result, = reports(BUDGET + "Orbita OS: gui fps=65\r\n" + TIMING)
        self.assertEqual(result["frame_samples"], 256)
        self.assertEqual(result["presented"], 316)
        self.assertEqual(result["input_p95_ms"], 5.32)

    def test_does_not_pair_a_dropped_sample_with_another_budget(self):
        log = TIMING + BUDGET + TIMING[:42] + "\r\n" + BUDGET.replace("=316", "=27") + TIMING
        result, = reports(log)
        self.assertEqual(result["presented"], 27)
        self.assertEqual(reports(BUDGET + TIMING.replace("gop", "virgl-submit")), [])

    def test_motion_continues_across_the_reporting_boundary(self):
        steps = []
        current = lambda: len(steps) * .01
        number, count = qmp["prime_motion"](3, steps.append,
                                            lambda: 3 + int(len(steps) >= 10), current)
        self.assertEqual(number, 4)
        self.assertGreaterEqual(count, 10)
        self.assertEqual(steps, list(range(count)))
        with self.assertRaises(TimeoutError):
            qmp["prime_motion"](3, steps.append, lambda: 3, lambda: len(steps))

    def test_wallpaper_roundtrips_require_distinct_and_reproducible_pixels(self):
        route = qmp["wallpaper_route"]
        verify = qmp["check_wallpaper_switch"]
        self.assertEqual(route("dawn", 0), ["dawn"])
        self.assertEqual(route("lagoon", 2), ["lagoon", "orbit", "lagoon", "orbit", "lagoon"])
        self.assertEqual(route("orbit", 1), ["orbit", "lagoon", "orbit"])
        choices = {}
        a, b = [0] * 80, [1] * 80
        verify(choices, "lagoon", a, b)
        verify(choices, "orbit", b, a)
        verify(choices, "lagoon", a, b)
        with self.assertRaises(AssertionError):
            verify(choices, "lagoon", a, [2] + b[1:])
        with self.assertRaises(AssertionError):
            verify(choices, "dawn", a, [2] * 40 + a[40:])

    def test_panel_verification_rejects_stale_or_minimal_visual_changes(self):
        verify = qmp["check_theme_panels"]
        dark, light = bytes([39] * 123), bytes([211] * 123)
        verify({"dark": dark, "light": light})
        for unchanged in [dark, light[:9] + dark[9:], dark[:-2]]:
            with self.assertRaises(AssertionError):
                verify({"dark": dark, "light": unchanged})

    def test_photo_samples_check_the_edge_rows_with_two_rounding_steps(self):
        class Original:
            def __getitem__(self, xy):
                x, y = xy
                assert 0 <= x < 1280 and 0 <= y < 720
                return (x % 2, y % 2, (x + y) % 2)
        class Screen:
            def __getitem__(self, span):
                y, x = divmod(span.start // 3, 1920)
                assert 1200 <= x < 1840 and 114 <= y < 474
                return b"\x01\x01\x01" if span.stop == span.start + 3 else b""
        self.assertEqual(qmp["photo_samples"](Screen(), Original(), (1200, 68)), 97)
        with self.assertRaises(AssertionError):
            qmp["photo_samples"](Screen(), Original(), (1200, 69))

    def test_background_probe_uses_unobstructed_coordinates(self):
        class Surface:
            def __getitem__(self, region):
                assert region.stop == region.start + 3 and region.start % 3 == 0
                y, x = divmod(region.start // 3, 1920)
                assert 150 < x < 250 and 100 < y < 960
                return x, y
        samples = qmp["visible_wallpaper"](Surface())
        self.assertEqual(len(set(samples)), 80)

    def test_detailed_reports_do_not_reuse_a_previous_raster_or_partial_phase(self):
        raster = "gui raster frames=316 parallel=44 cursor_only=270\n"
        p95 = "gui phases p95 ui_ms=2.44 raster_ms=5.21 gop_ms=1.75\n"
        worst = "gui phases slowest ui_ms=4.58 raster_ms=8.32 gop_ms=2.34\n"
        first = BUDGET + TIMING + raster + p95
        for end in range(len(worst)):
            self.assertEqual(reports(first + worst[:end], details=True), [])
        result, = reports(first + worst + BUDGET + TIMING + p95 + worst, details=True)
        self.assertEqual(result["raster"]["cursor_only"], 270)
        self.assertEqual(result["p95"]["raster_ms"], 5.21)
        self.assertEqual(result["slowest"]["gop_ms"], 2.34)

    def test_display_marker_requires_a_completed_transfer_and_includes_preparation(self):
        line = ("Orbita OS: gui change kind=wallpaper value=lagoon changed=true "
                "prepare_ms=119.55 display_ms=41.72 total_ms=161.27\r\n")
        prefix = "Orbita OS: wallpaper saved=lagoon\n"
        for i in range(len(line)):
            self.assertEqual(qmp["displayed_changes"](prefix + line[:i]), [])
        event, = qmp["displayed_changes"](prefix + line)
        self.assertEqual((event["value"], event["total_ms"], event["changed"]),
                         ("lagoon", 161.27, True))
        report, = reports(BUDGET + TIMING)
        samples = [dict(report, scenario="drag"), dict(report, scenario="theme")]
        check(samples, [event])
        with self.assertRaises(AssertionError):
            check(samples, [dict(event, kind="theme")])

    def test_appearance_logging_keeps_order_and_all_revisions_including_wrap(self):
        log = ("Orbita OS: appearance theme=light lang=ru revision=4294967295\n"
               "desktop: label updated uptime 10\r\n"
               "Orbita OS: appearance theme=dark lang=ru revision=0\r\n"
               "Orbita OS: appearance theme=light lang=en revision=1")
        changes = qmp["appearance_changes"](log)
        requested = ["light", "dark"]
        qmp["check_appearance"](changes, requested)
        for invalid in [changes[::-1], changes[:1], changes + changes[1:],
                        [changes[0], ("dark", 1)]]:
            with self.assertRaises(AssertionError):
                qmp["check_appearance"](invalid, requested)

    def test_smoke_markers_must_arrive_without_gaps_and_before_their_snapshots(self):
        start = "desktop: label updated updates count 0\r\n"
        tick = "desktop: label updated updates count 1\n"
        pref = "desktop: preference theme light\n"
        snap = "Orbita OS: appearance theme=light lang=ru revision=1\n"
        valid = start + pref + tick + snap
        check_markers = qmp["check_markers"]
        self.assertEqual(check_markers(valid, ["light"]), 2)
        self.assertEqual(check_markers(snap + valid, ["light"]), 2)
        for invalid in [valid.replace(tick, tick.replace("1", "2")), start + tick + snap + pref,
                        valid + tick, valid[:-1], valid.replace(pref, ""), valid + snap]:
            with self.assertRaises(AssertionError):
                check_markers(invalid, ["light"])

    def test_qmp_stdio_and_loopback_have_identical_framing(self):
        guest = """
import json, socket, sys
assert sys.argv[1] == "-qmp"
if sys.argv[2] == "stdio":
    reader, writer = sys.stdin.buffer, sys.stdout.buffer
else:
    proto, host, port = sys.argv[2].split(":")
    assert host == "127.0.0.1" and port.endswith(",server=off")
    sock = socket.create_connection((host, int(port.split(",")[0])), timeout=10)
    reader, writer = sock.makefile("rb"), sock.makefile("wb")
writer.write(b'{"QMP": {}}\\n')
writer.flush()
for line in reader:
    call = json.loads(line)
    answer = {"id": call["id"], "return": call["execute"]}
    writer.write(json.dumps(answer).encode() + b"\\n")
    writer.flush()
"""
        for loopback in [False, True]:
            with qmp["guest_qmp"]([sys.executable, "-u", "-c", guest], loopback) as channel:
                self.assertEqual(channel.call("query-status"), "query-status")

    def test_qmp_dispatch_records_actual_delay_without_empty_percentiles(self):
        times = [0, .001, .004, .006, .018]
        self.assertEqual(qmp["dispatch_durations"](times),
                         {"dispatch_p50_ms": 2., "dispatch_p95_ms": 12., "dispatch_max_ms": 12.})
        self.assertEqual(qmp["dispatch_durations"](times[:1]), {})

    def test_slow_drag_and_any_single_miss_fail_even_if_p95_is_low(self):
        result, = reports(BUDGET + TIMING)
        drag = dict(result, scenario="drag")
        theme = dict(result, scenario="theme", per_s=5)
        check([drag, theme])
        check([drag, theme, dict(drag, scenario="pointer")])
        for rows in ([drag], [dict(drag, per_s=59.9), theme],
                     [drag, theme, dict(theme, over_60hz=1)],
                     [drag, theme, dict(drag, scenario="pointer", per_s=59.9)],
                     [dict(drag, gap_samples=256, gaps_over_60hz=1), theme],
                     [drag, dict(theme, input_samples=0)]):
            with self.assertRaises(AssertionError):
                check(rows)


if __name__ == "__main__":
    unittest.main()
