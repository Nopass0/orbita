"""Host checks for the timing parser and optional 60 Hz acceptance test."""
from contextlib import redirect_stdout
import io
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
    def test_cold_virgl_change_waits_for_a_complete_post_selection_sample(self):
        wall = qmp["virgl_first_wall"]
        marker = "Orbita OS: appearance theme=light lang=ru revision=1\r\n"
        upload = "Orbita OS: virgl queue wall_uploads=1 wall_reuses=0\r\n"
        idle = "Orbita OS: virgl queue wall_uploads=0 wall_reuses=0\r\n"
        reuse = "Orbita OS: virgl queue wall_uploads=0 wall_reuses=3\r\n"
        self.assertIsNone(wall(upload + marker + idle))
        self.assertIsNone(wall(marker + upload.rstrip()))
        self.assertEqual(wall(marker + idle + upload), upload.strip())
        self.assertEqual(wall(upload + marker + reuse), reuse.strip())

    def test_diagonal_motion_reverses_and_returns_to_the_captured_title(self):
        trajectory = qmp["drag_offset"]
        self.assertEqual([trajectory(i, True) for i in range(0, 121, 30)],
                         [(0, 0), (60, 60), (120, 0), (60, 60), (0, 0)])
        for i in range(120):
            x, y = trajectory(i, True)
            self.assertEqual(trajectory(i), (x, 0))
            self.assertEqual(trajectory(i + 120, True), (x, y))
            nx, ny = trajectory(i + 1, True)
            self.assertEqual((abs(nx - x), abs(ny - y)), (2, 2))

    def test_switches_while_dragging_require_complete_presentation_and_revision_order(self):
        def transition(i):
            mode = "light" if i % 2 else "dark"
            return (f"Orbita OS: appearance theme={mode} lang=ru revision={i}\r\n"
                    f"gui change kind=theme value={mode} changed=true "
                    "prepare_ms=0.1 display_ms=2.0 total_ms=2.1\r\n")
        timed = qmp["mixed_changes"]
        log = "".join(transition(i) for i in range(1, 9))
        changes = timed(log, 2)
        self.assertEqual([e["phase"] for e in changes], ["drag"] * 8)
        for bad in [log[:-1], log.replace("changed=true", "changed=false", 1),
                    log.replace("revision=4", "revision=5"), log + transition(9),
                    log.replace("value=light", "value=dark", 1)]:
            with self.assertRaises(AssertionError):
                timed(bad, 2)

    def test_a_late_input_before_the_p95_ring_still_fails_the_strict_gate(self):
        counters = (" frames_over_two=0 frames_over_three=0 gaps_over_two=0 input_batches=300"
                    " inputs_over_one=1 inputs_over_two=1 max_input_ms=48.52 coalesced=72")
        row, = reports(BUDGET.rstrip() + counters + "\r\n" + TIMING)
        self.assertEqual(row["max_input_ms"], 48.52)
        self.assertEqual(row["coalesced"], 72)
        with self.assertRaises(AssertionError):
            check([dict(row, scenario=label) for label in ("drag", "theme")])
        check([dict(row, scenario=label, inputs_over_one=0, inputs_over_two=0, max_input_ms=11.)
               for label in ("drag", "theme")])

    def test_runner_preserves_timeouts_and_prints_delays_before_a_first_sample(self):
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(TimeoutError, "QMP"):
            with qmp["runner_clock"](True):
                raise TimeoutError("QMP")
        self.assertIn("runner wake-up delays on failure", log.getvalue())

    def test_virgl_uses_the_scanout_size_and_a_complete_guest_queue_row(self):
        backend = "virgl-submit"
        boot = ("Orbita OS: framebuffer 1920x1080 stride=1920 bpp=32\n"
                "Orbita OS: gui renderer = virgl GPU 3440x1440\n")
        viewport = qmp["Viewport"]
        self.assertEqual(viewport.from_log(boot, "3440x1440", backend), viewport(3440, 1440, 1.5))
        self.assertEqual(viewport.from_log(boot, "1920x1080"), viewport())
        with self.assertRaises(AssertionError):
            viewport.from_log(boot, "1920x1080", backend)
        queue = ("Orbita OS: virgl queue guest_encode_ms=0.15 guest_submit_ms=1.25 "
                 "guest_finish_ms=6.00 instances=420 captures=2 frame_drains=48 "
                 "vertex_bytes=832 command_words=1024 capture_pixels=430080 blur_pixels=168000\r\n")
        timing = TIMING.replace("gop", backend)
        log = BUDGET + timing + queue
        self.assertEqual(reports(log), [])
        self.assertEqual(reports(log[:-1], details=True, backend=backend), [])
        self.assertEqual(reports(BUDGET + timing + queue.replace("frame_drains=48", ""),
                                 details=True, backend=backend), [])
        row, = reports(log, details=True, backend=backend)
        self.assertEqual(row["queue"]["frame_drains"], 48)
        self.assertEqual(row["queue"]["guest_submit_ms"], 1.25)
        self.assertEqual(row["queue"]["vertex_bytes"], 832)
        self.assertEqual(row["queue"]["command_words"], 1024)
        self.assertEqual(row["queue"]["capture_pixels"], 430080)
        self.assertEqual(row["queue"]["blur_pixels"], 168000)
        self.assertNotIn("raster", row)

    def test_runner_delay_keeps_crossing_stalls_without_adjusting_guest_frames(self):
        delays = qmp["runner_delays"]
        self.assertEqual(delays([], 0, 10), {})
        wakeups = [1, 1.05, 1.10, 2.20, 2.25, 2.30]
        # A scheduler pause that starts before the selected boundary is still relevant.
        self.assertEqual(delays(wakeups, 1.8, 2.24), {"samples": 2, "p95_ms": 1050., "max_ms": 1050.})
        self.assertEqual(delays(wakeups, 2.20, 2.30)["max_ms"], 0.)

    def test_workspace_placement_reaches_terminal_and_keeps_the_viewer_clear(self):
        for screen in [qmp["Viewport"](), qmp["Viewport"](3440, 1440, 1.5)]:
            positions = {}
            for i, (name, (w, h)) in enumerate(qmp["WORKSPACES"].items()):
                initial, target, anchor = screen.workspace(i + int(name == "terminal"), name)
                x, y = target
                positions[name] = target
                self.assertLessEqual(screen.physical(x + w), screen.width)
                self.assertLessEqual(screen.physical(y + h), screen.height)
                self.assertLessEqual(screen.physical(initial[0] - anchor + w), screen.width)
                self.assertLessEqual(screen.physical(initial[1] - 22 + h), screen.height)
                if name != "terminal":
                    tx, ty = positions["terminal"]
                    self.assertFalse(x <= tx + 560 <= x + w and y <= ty + 22 <= y + h)
            self.assertGreater(positions["images"][0], positions["preferences"][0] + 900 + 91)

    def test_workspace_identities_require_remote_windows_and_living_processes(self):
        instances = []
        for pid, name in enumerate(qmp["WORKSPACES"], 1):
            if name in ("calculator", "images"):
                instances.append(f"desktop: native window opened {name} pid={pid} mount_ms=12")
            else:
                instances.append(f"desktop: workspace {name} pid={pid} window=Some({8 + pid})")
        log = "\n".join(instances)
        identities = {name: qmp["workspace_identity"](log, name) for name in qmp["WORKSPACES"]}
        qmp["check_workspaces"](log, identities)
        for demo in ("monitor", "files", "about", "settings"):
            with self.assertRaisesRegex(AssertionError, "SDK demo"):
                qmp["check_workspaces"](log + f"\ndesktop: native window opened {demo} pid=22", identities)
        self.assertIsNone(qmp["workspace_identity"]("desktop: workspace editor pid=3 window=None", "editor"))
        for invalid in [log + "\ndesktop job editor exit=0", log.replace("window=Some(9)", "window=None"),
                        log.replace("calculator pid=4", "calculator pid=2")]:
            with self.assertRaises(AssertionError):
                qmp["check_workspaces"](invalid, identities)

    def test_firmware_resolution_must_match_requested_mode(self):
        viewport = qmp["Viewport"]
        mode = "Orbita OS: framebuffer 3440x1440 stride=3440 bpp=32"
        self.assertEqual(viewport.from_log(mode, "3440x1440"), viewport(3440, 1440, 1.5))
        with self.assertRaisesRegex(AssertionError, "selected 3440"):
            viewport.from_log(mode, "1920x1080")
        with self.assertRaisesRegex(AssertionError, "missing firmware"):
            viewport.from_log("3440x1440 stride=3440 format=bgr", "3440x1440")

    def test_tablet_and_cascade_use_logical_coordinates(self):
        screen = qmp["Viewport"]()
        self.assertEqual(screen.cascade(0, False), (820, 312))
        self.assertEqual(screen.cascade(5, True), (940, 440))
        wide = qmp["Viewport"](3440, 1440, 1.5)
        x, y = wide.cascade(0, False)
        self.assertEqual((wide.physical(x), wide.physical(y)), (1510, 378))
        events = wide.pointer(x, y)
        self.assertEqual([e["data"]["value"] for e in events],
                         [round(1510 * 32767 / 3440), round(378 * 32767 / 1440)])

    def test_ultrawide_samples_use_physical_rows_and_fractional_source_coordinates(self):
        class Source:
            def __getitem__(self, pos):
                x, y = pos
                assert 0 <= x < 1280 and 0 <= y < 720
                return (x % 2 * 255, y % 2 * 255, 0)

        class Photo:
            def __getitem__(self, region):
                y, x = divmod(region.start // 3, 3440)
                x, y = x - 1800, y - 171
                assert 0 <= x < 960 and 0 <= y < 540
                # A 3/4 reduction of alternating values repeats every three pixels.
                component = [42, 128, 212]
                return bytes((component[x % 3], component[y % 3], 0))

        screen = qmp["Viewport"](3440, 1440, 1.5)
        count = qmp["photo_samples"](Photo(), Source(), (1200, 68), screen=screen)
        self.assertEqual(count, 97)
        with self.assertRaises(AssertionError):
            screen.patch(b"", (2200, 60))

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
                     [dict(drag, boundary_ms=48.12, boundary_late=1), theme],
                     [drag, dict(theme, input_samples=0)]):
            with self.assertRaises(AssertionError):
                check(rows)


if __name__ == "__main__":
    unittest.main()
