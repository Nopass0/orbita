"""Synthetic cold-launch reports. No QEMU instance or Telegram installation needed."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

if __package__:
    from . import telegram_pair as pair
else:
    import telegram_pair as pair


def fixture(visible, leader, handoffs=None, *, mode=None, request_log=600, load_log=1092):
    keys = ("load", "first_read", "first_transfer", "open", "volume", "mapped", "frame")
    host = {"launch_to_" + key: i for i, key in enumerate(keys, 1)}
    host.update(launch_to_visible=visible, launch_to_stable_controls=visible + 2,
                launch_to_input_repaint=visible + 4, launch_to_login=visible + 6,
                press_to_repaint=2, release_to_repaint=1, release_to_login=3, release_to_settings=4,
                settings_to_panel=5, release_to_returned=4, dismiss_to_login=5, release_to_closed=2,
                close_to_desktop=3)
    ahci = dict(commands=678, paired=676, bytes=354918400)
    medium = dict(device="p", before_menu=100, before_enter=100, after_read=355050596,
                  first_bytes=43520, file_bytes=354961776, read_bytes=355050496,
                  metadata_bytes=88576, header_before_open=True, ahci=ahci.copy())
    cfg = dict(enter_us=1200, main_us=900, worker_wait_us=dict(queued=200, futex=25, poll=0),
               queued_full_us=150, main_with_ready_peer_us=300, timers=15, syscalls=250, local=9600)
    stop = dict(leader_turns=leader, calls=12000, frames=7, releases=4, timers=24, elapsed_ms=40,
                enosys=0, protocol_errors=0)
    guest = dict(admission_ns=dict(request=12345), leader_turns=leader, calls=10000, timers=20, frames=1,
                 first_frame_ms=12, phases_ms=dict(run_until_frame=8),
                 native_launch_us=dict(turns=3),
                 runtime_us=dict(by_wayland=dict(configure=cfg, snapshot=dict(enter_us=75)),
                                 by_stop=dict(syscall=dict(worker=dict(full=150)))),
                 stop=stop, ahci=ahci,
                 enosys=0, protocol_errors=0)
    if handoffs is not None:
        guest["batch_handoffs"] = stop["batch_handoffs"] = handoffs
    if mode is not None:
        parts = dict(identity=10, request_log=request_log, session=100, root=300,
                     job=150, load_log=load_log, publish=48, grant_log=0)
        guest.update(serial_mode=mode, admission_parts_ns=parts,
                     admission_ns=dict(request=sum(parts.values())))
    return dict(suite="telegram-desktop", accelerator="kvm", cpus=1, memory_mib=3072,
                telegram_native=True, telegram_direct=True, telegram_settings_closed=True,
                telegram_launcher="launcher.ppm", telegram_confirm="enter", elf_stats=False,
                checks=pair.elf_telegram.native_checks(), launch_medium=medium, guest_timings=guest,
                host_timings_ms=host, cold_launch=pair.cold_observations(host, guest, medium))


class TelegramPair(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.paths = {}
        for name, visible, leader in (("measure", 15.125, 3), ("baseline1", 10, 0),
                                      ("baseline2", 16, 0), ("repeat", 14, 5)):
            path = self.root / name / "telegram-desktop-test" / "result.json"
            path.parent.mkdir(parents=True)
            path.write_text(json.dumps(fixture(visible, leader)))
            self.paths[name] = path

    def test_capture_edges_keep_full_precision_and_cannot_mix_units_or_legacy_samples(self):
        ft = pair.frame_timing
        for path in self.paths.values():
            report = json.loads(path.read_text())
            host = report["host_timings_ms"]
            host.update(launch_to_input_down=host["launch_to_stable_controls"],
                        launch_to_input_up=host["launch_to_input_repaint"] - 1)
            report["first_click"] = pair.input_observations(host, False)
            frames = {}
            for name in pair.FRAME_EVENTS:
                end = round(host[name] * 1_000_000) + 321
                frames[name] = ft.bounds(0, ft.Sample(end-3000, end-2000), ft.Sample(end-1000, end))
            pair.elf_telegram.publish_frames(report, frames)
            path.write_text(json.dumps(report))
        summary = pair.compare(self.root)
        self.assertEqual(summary["mean_enabled_minus_baseline"]["host_launch_to_visible_ms"], 1.5625)
        self.assertEqual(summary["host_frame_bounds"]["samples"]["measure"]["launch_to_visible"]["upper_ns"],
                         15_125_321)
        for kind in ("old", "fraction", "unit", "offset", "miss", "rounded", "stamp", "stable"):
            row = json.loads(json.dumps(report))
            data = row["host_frame_bounds"]
            events = data["events"]
            if kind == "old":
                del row["host_frame_bounds"]
            elif kind == "fraction":
                events["launch_to_visible"]["upper_ns"] += .0001
            elif kind == "unit":
                data["unit"] = "ms"
            elif kind == "offset":
                events["release_to_login"]["upper_ns"] += 1
            elif kind == "miss":
                events["launch_to_visible"]["lower_ns"] = 1
            elif kind == "rounded":
                events["launch_to_visible"]["upper_ns"] += 1000
            elif kind == "stamp":
                del events["settings_to_panel"]
            elif kind == "stable":
                events["launch_to_stable_controls"].update(previous_end_ns=None, lower_ns=0)
            path.write_text(json.dumps(row))
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                pair.compare(self.root)

    def test_requires_matching_click_modes_and_measured_edges(self):
        reports = {}
        for name, path in self.paths.items():
            report = json.loads(path.read_text())
            host = report["host_timings_ms"]
            host.update(launch_to_input_down=host["launch_to_stable_controls"],
                        launch_to_input_up=host["launch_to_input_repaint"] - 1)
            report["first_click"] = pair.input_observations(host, True)
            path.write_text(json.dumps(report))
            reports[name] = report
        pair.compare(self.root)
        last = reports["repeat"]
        for bad in ({"mode": "standard"}, {"hold_ms": True}, {"release_to_login_ms": 2}):
            changed = {**last, "first_click": {**last["first_click"], **bad}}
            self.paths["repeat"].write_text(json.dumps(changed))
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "click"):
                pair.compare(self.root)
        del last["first_click"]
        self.paths["repeat"].write_text(json.dumps(last))
        with self.assertRaisesRegex(ValueError, "click"):
            pair.compare(self.root)

    def cli(self, *flags):
        line = subprocess.check_output([sys.executable, "-B", pair.__file__, self.root, *flags],
                                       text=True, timeout=10)
        self.assertEqual(len(line.splitlines()), 1)
        prefix, payload = line.split(" ", 1)
        self.assertEqual(prefix, "TELEGRAM_PAIR_JSON")
        return json.loads(payload)

    def test_cli_reports_both_means_and_signed_deltas_even_for_slowdowns(self):
        result = self.cli()
        self.assertEqual(result["comparison"], "rotation")
        self.assertEqual(tuple(result["runs"]), pair.BOOTS)
        self.assertEqual(result["mean_enabled"]["guest_leader_turns"], 4)
        self.assertEqual(result["mean_baseline"]["guest_leader_turns"], 0)
        self.assertEqual(result["runs"]["repeat"]["guest_admission_ns"], 12345)
        self.assertEqual(result["runs"]["measure"]["guest_configure_worker_wait_queued_us"], 200)
        delta = result["mean_enabled_minus_baseline"]
        self.assertEqual(delta["host_launch_to_visible_ms"], 1.5625)
        self.assertEqual(delta["guest_run_until_frame_ms"], 0)

    def test_compare_requires_consistent_launcher_markers_in_all_four_boots(self):
        for name, path in self.paths.items():
            report = json.loads(path.read_text())
            report["guest_timings"]["admission_format"] = "TG1"
            with self.assertRaises(ValueError):
                pair.cold_launch(report)
            report["checks"] = pair.elf_telegram.native_checks(compact=True)
            path.write_text(json.dumps(report))
            if name == "measure":
                with self.assertRaisesRegex(ValueError, "different launcher record formats"):
                    pair.compare(self.root)
        self.assertEqual(pair.compare(self.root)["runs"]["repeat"]["guest_admission_ns"], 12345)

    def test_batch_changes_only_worker_handoffs_and_reports_where_time_moved(self):
        for name, visible, handoffs in zip(pair.BOOTS, (10, 15, 14, 11), (128, 0, 0, 92)):
            report = fixture(visible, 4, handoffs)
            if handoffs:
                phases = report["guest_timings"]["runtime_us"]["by_wayland"]
                phases["configure"]["queued_full_us"] = 80
                phases["snapshot"]["enter_us"] += 10
            self.paths[name].write_text(json.dumps(report))
        result = self.cli("--batch")
        self.assertEqual(result["comparison"], "batch")
        self.assertEqual(result["mean_enabled"]["guest_batch_handoffs"], 110)
        self.assertEqual(result["mean_baseline"]["guest_batch_handoffs"], 0)
        self.assertEqual(result["mean_baseline"]["guest_leader_turns"], 4)
        self.assertEqual(result["mean_baseline"]["guest_configure_main_us"], 900)
        self.assertEqual(result["mean_enabled"]["guest_configure_worker_wait_futex_us"], 25)
        self.assertEqual(result["mean_enabled"]["guest_configure_worker_wait_poll_us"], 0)
        delta = result["mean_enabled_minus_baseline"]
        self.assertEqual(delta["host_launch_to_login_ms"], -4)
        self.assertEqual(delta["guest_configure_queued_full_us"], -70)
        self.assertEqual(delta["guest_snapshot_enter_us"], 10)
        with self.assertRaises(ValueError):
            pair.compare(self.root)

    def test_extended_worker_budget_needs_matching_limits_and_evidence_of_extra_turns(self):
        for name, visible in zip(pair.BOOTS, (10, 15, 14, 11)):
            enabled = name in pair.ENABLED
            report = fixture(visible, 4, 150 if enabled else 128, mode="kvm-out")
            guest = report["guest_timings"]
            guest["batch_limit"] = guest["stop"]["batch_limit"] = 256 if enabled else 128
            self.paths[name].write_text(json.dumps(report))
        result = self.cli("--budget")
        self.assertEqual(result["comparison"], "worker_budget")
        self.assertEqual(result["mean_enabled"]["guest_batch_handoffs"], 150)
        self.assertEqual(result["mean_baseline"]["guest_batch_handoffs"], 128)
        with self.assertRaises(ValueError):
            pair.sample(report, True, batch=True)
        for name, key, value in (("measure", "batch_limit", 128), ("repeat", "batch_limit", None),
                                 ("measure", "batch_handoffs", 128), ("repeat", "stop.batch_limit", 128),
                                 ("baseline1", "batch_limit", 256), ("baseline1", "batch_handoffs", 127),
                                 ("baseline2", "serial_mode", "rep")):
            changed = json.loads(self.paths[name].read_text())
            guest = changed["guest_timings"]
            target = guest["stop"] if key.startswith("stop.") else guest
            if value is None:
                del target[key]
            else:
                target[key.split(".")[-1]] = value
                if key in ("batch_limit", "batch_handoffs"):
                    guest["stop"][key] = value
            original = self.paths[name].read_text()
            self.paths[name].write_text(json.dumps(changed))
            with self.subTest(name=name, key=key), self.assertRaises(ValueError):
                pair.compare(self.root, budget=True)
            self.paths[name].write_text(original)

    def test_batch_requires_the_right_control_and_a_bounded_count_of_actual_stops(self):
        for enabled, leader, handoffs in ((True, 0, 2), (False, 0, 0), (True, 1, 0),
                                          (False, 3, 1), (True, 1, 129), (False, 1, False)):
            with self.subTest(enabled=enabled, leader=leader, handoffs=handoffs), self.assertRaises(ValueError):
                pair.sample(fixture(12, leader, handoffs), enabled, batch=True)
        for key, value in (
            ("stop.batch_handoffs", 2), ("stop.batch_handoffs", True),
            ("calls", 64), ("stop.calls", 9999),
            ("runtime_us.by_stop.syscall.worker.full", 0),
            ("runtime_us.by_wayland.configure.local", 63),
            ("runtime_us.by_wayland.configure.syscalls", 0),
            ("runtime_us.by_wayland.configure.queued_full_us", 201),
            ("runtime_us.by_wayland.configure.main_us", 299),
        ):
            report = fixture(12, 2, 1)
            row = report["guest_timings"]
            parts = key.split(".")
            for part in parts[:-1]:
                row = row[part]
            row[parts[-1]] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                pair.sample(report, True, batch=True)

    def test_serial_preserves_guest_ns_and_reports_a_slower_visible_window_independently(self):
        for name, mode, visible, request, load in (
                ("measure", "kvm-out", 15.125, 10000, 80001),
                ("baseline1", "rep", 10, 300000, 2000000),
                ("baseline2", "rep", 16, 300002, 2000004),
                ("repeat", "kvm-out", 14, 10001, 80003)):
            report = fixture(visible, 4, 3, mode=mode, request_log=request, load_log=load)
            self.paths[name].write_text(json.dumps(report))
        result = self.cli("--serial")
        self.assertEqual(result["comparison"], "serial")
        self.assertEqual(result["serial_modes"], dict(measure="kvm-out", baseline1="rep",
                                                     baseline2="rep", repeat="kvm-out"))
        self.assertEqual(result["runs"]["measure"]["guest_request_load_log_ns"], 90001)
        mean = result["mean_enabled"]
        self.assertEqual(mean["guest_request_log_ns"], 10000.5)
        self.assertEqual(mean["guest_load_log_ns"], 80002)
        self.assertEqual(mean["guest_request_load_log_ns"], 90002.5)
        self.assertEqual(mean["guest_admission_ns"], 90610.5)
        self.assertEqual(mean["host_launch_to_stable_controls_ms"], 16.5625)
        self.assertEqual(mean["host_launch_to_input_repaint_ms"], 18.5625)
        self.assertEqual(result["mean_baseline"]["guest_request_load_log_ns"], 2300003)
        delta = result["mean_enabled_minus_baseline"]
        self.assertEqual(delta["guest_request_load_log_ns"], -2210000.5)
        self.assertEqual(delta["host_launch_to_visible_ms"], 1.5625)

    def test_serial_requires_the_observed_uart_mode_and_both_policies_on_each_kernel(self):
        for enabled, expected, other in ((True, "kvm-out", "rep"), (False, "rep", "kvm-out")):
            for mode, leader, handoffs in ((other, 4, 3), ("byte", 4, 3), ("?", 4, 3),
                                           (expected, 0, 3), (expected, 4, 0)):
                with self.subTest(enabled=enabled, mode=mode, leader=leader, handoffs=handoffs):
                    with self.assertRaises(ValueError):
                        pair.sample(fixture(12, leader, handoffs, mode=mode), enabled, serial=True)
        for key in ("serial_mode", "admission_parts_ns", "batch_handoffs"):
            report = fixture(12, 4, 3, mode="kvm-out")
            del report["guest_timings"][key]
            self.paths["measure"].write_text(json.dumps(report))
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "measure"):
                pair.compare(self.root, serial=True)

    def test_serial_checks_the_complete_offline_admission_partition(self):
        for edits in (dict(request_log=601), dict(load_log=1092.0), dict(grant_log=False),
                      dict(grant_log=1, publish=47), dict(session=-1, root=401), dict(extra=0), {}):
            report = fixture(12, 4, 3, mode="kvm-out")
            parts = report["guest_timings"]["admission_parts_ns"]
            if edits:
                parts.update(edits)
            else:
                del parts["grant_log"]
            with self.subTest(edits=edits), self.assertRaises(ValueError):
                pair.sample(report, True, serial=True)

    def vector_reports(self, mode="kvm-out", avx2=True):
        for name, visible, avx in (("measure", 10, True), ("baseline1", 15, False),
                                   ("baseline2", 14, False), ("repeat", 11, True)):
            report = fixture(visible, 4, 3, mode=mode)
            report["guest_timings"]["vectors"] = dict(avx=avx, avx2=avx and avx2, xcr0=7 if avx else 0)
            self.paths[name].write_text(json.dumps(report))

    def test_vectors_compare_avx_with_sse_and_keep_the_same_serial_and_scheduler_policies(self):
        for mode, avx2 in (("kvm-out", True), ("rep", False)):
            with self.subTest(mode=mode, avx2=avx2):
                self.vector_reports(mode, avx2)
                result = self.cli("--vectors")
                self.assertEqual(result["comparison"], "vectors")
                self.assertEqual(result["serial_modes"], dict.fromkeys(pair.BOOTS, mode))
                avx = dict(avx=True, avx2=avx2, xcr0=7)
                sse = dict(avx=False, avx2=False, xcr0=0)
                self.assertEqual(result["vector_modes"], dict(measure=avx, baseline1=sse,
                                                             baseline2=sse, repeat=avx))
                for key in ("mean_enabled", "mean_baseline"):
                    self.assertEqual(result[key]["guest_batch_handoffs"], 3)
                    self.assertEqual(result[key]["guest_leader_turns"], 4)
                    self.assertEqual(result[key]["guest_request_load_log_ns"], 1692)
                self.assertEqual(result["mean_enabled_minus_baseline"]["host_launch_to_visible_ms"], -4)

    def test_vectors_require_actual_avx_in_both_enabled_boots_and_sse_in_both_controls(self):
        for name in pair.BOOTS:
            self.vector_reports()
            report = json.loads(self.paths[name].read_text())
            other = name not in pair.ENABLED
            report["guest_timings"]["vectors"] = dict(avx=other, avx2=False, xcr0=7 if other else 0)
            self.paths[name].write_text(json.dumps(report))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                pair.compare(self.root, vectors=True)

    def test_vectors_reject_malformed_states_and_inconsistent_measurements(self):
        for name, field, value in (
                ("measure", "vectors.avx", 1), ("measure", "vectors.avx2", 1),
                ("measure", "vectors.xcr0", 7.0), ("measure", "vectors.xcr0", 3),
                ("baseline1", "vectors.avx", 0), ("baseline1", "vectors.avx2", True),
                ("baseline2", "vectors.xcr0", False), ("baseline2", "vectors.xcr0", 7),
                ("repeat", "vectors.avx2", False), ("baseline2", "serial_mode", "rep"),
                ("measure", "serial_mode", "byte"), ("baseline1", "admission_parts_ns.load_log", 0),
                ("baseline2", "leader_turns", 0), ("baseline1", "batch_handoffs", 0),
                ("measure", "stop.leader_turns", 2), ("repeat", "stop.batch_handoffs", 1),
                ("measure", "vectors", None), ("repeat", "vectors.avx2", None),
                ("baseline1", "serial_mode", None), ("baseline2", "batch_handoffs", None)):
            self.vector_reports()
            report = json.loads(self.paths[name].read_text())
            row = report["guest_timings"]
            parts = field.split(".")
            for part in parts[:-1]:
                row = row[part]
            if value is None:
                del row[parts[-1]]
            else:
                row[parts[-1]] = value
            self.paths[name].write_text(json.dumps(report))
            with self.subTest(name=name, field=field, value=value), self.assertRaisesRegex(ValueError, name):
                pair.compare(self.root, vectors=True)

    def test_other_comparisons_reject_a_change_in_vector_mode(self):
        for name in pair.BOOTS:
            report = json.loads(self.paths[name].read_text())
            report["guest_timings"]["vectors"] = dict(avx=False, avx2=False, xcr0=0)
            self.paths[name].write_text(json.dumps(report))
        self.assertEqual(pair.compare(self.root)["comparison"], "rotation")
        report["guest_timings"]["vectors"] = dict(avx=True, avx2=True, xcr0=7)
        self.paths["repeat"].write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "different vector modes"):
            pair.compare(self.root)

    def test_comparisons_are_mutually_exclusive(self):
        for a, b in (("batch", "serial"), ("batch", "vectors"), ("serial", "vectors")):
            with self.subTest(a=a, b=b):
                with self.assertRaisesRegex(ValueError, "one comparison"):
                    pair.compare(self.root, **{a: True, b: True})
                result = subprocess.run([sys.executable, "-B", pair.__file__, self.root, "--" + a, "--" + b],
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertIn("--" + b, result.stderr)

    def test_missing_or_mixed_handoff_counters_are_not_an_implicit_control(self):
        for missing in ("first", "stop"):
            report = fixture(12, 2, 1)
            guest = report["guest_timings"]
            row = guest if missing == "first" else guest["stop"]
            del row["batch_handoffs"]
            self.paths["measure"].write_text(json.dumps(report))
            with self.subTest(missing=missing), self.assertRaisesRegex(ValueError, "measure"):
                pair.compare(self.root, batch=True)
        self.paths["measure"].write_text(json.dumps(fixture(12, 2, 0)))
        with self.assertRaisesRegex(ValueError, "instrumentation"):
            pair.compare(self.root)
        for name, visible, leader in zip(pair.BOOTS, (10, 15, 14, 11), (3, 0, 0, 5)):
            self.paths[name].write_text(json.dumps(fixture(visible, leader, 0)))
        self.assertEqual(pair.compare(self.root)["mean_enabled"]["guest_batch_handoffs"], 0)

    def test_one_independent_result_per_boot(self):
        repeat = self.paths["repeat"]
        repeat.write_bytes(self.paths["measure"].read_bytes())
        with self.assertRaisesRegex(ValueError, "duplicate boot"):
            pair.compare(self.root)
        other = repeat.parent.with_name("telegram-desktop-extra") / "result.json"
        other.parent.mkdir()
        other.write_bytes(repeat.read_bytes())
        with self.assertRaisesRegex(ValueError, "found 2"):
            pair.compare(self.root)
        other.unlink()
        repeat.unlink()
        with self.assertRaisesRegex(ValueError, "found 0"):
            pair.compare(self.root)

    def test_wrong_mode_bad_cold_summary_or_incomplete_shutdown(self):
        for key, value in (
            ("accelerator", "tcg"), ("cpus", True), ("memory_mib", 4096),
            ("telegram_native", 1), ("telegram_launcher", ""), ("telegram_confirm", "tcp"),
            ("telegram_settings_closed", False), ("relaunch", {}), ("cold_launch", {}),
            ("cold_launch.visible_ms", 11), ("host_timings_ms.launch_to_frame", 42),
            ("host_timings_ms.settings_to_panel", float("inf")),
            ("launch_medium.before_menu", 99), ("guest_timings.stop.frames", 1),
            ("guest_timings.stop.releases", 3), ("guest_timings.stop.protocol_errors", 1),
            ("guest_timings.stop.leader_turns", 2), ("guest_timings.leader_turns", True),
        ):
            report = fixture(12, 3)
            row = report
            parts = key.split(".")
            for part in parts[:-1]:
                row = row[part]
            row[parts[-1]] = value
            self.paths["repeat"].write_text(json.dumps(report))
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "repeat"):
                pair.compare(self.root)

    def test_extensions_require_consistent_explicit_counts_for_both_policies(self):
        for enabled, count in ((True, 0), (False, 1), (False, False), (True, 16)):
            with self.subTest(count=count), self.assertRaises(ValueError):
                pair.sample(fixture(11, count), enabled)
        report = fixture(11, 0)
        del report["guest_timings"]["leader_turns"]
        self.paths["baseline1"].write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "baseline1"):
            pair.compare(self.root)

    def test_rejects_invalid_guest_metrics_and_missing_phase(self):
        for bad in (False, True, 0, -1, 0.3, "5", None, float("nan"), float("inf")):
            report = fixture(10, 1)
            cfg = report["guest_timings"]["runtime_us"]["by_wayland"]["configure"]
            cfg["worker_wait_us"]["queued"] = bad
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                pair.sample(report, True)
        report["guest_timings"]["runtime_us"] = {}
        self.paths["measure"].write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "measure"):
            pair.compare(self.root)

    @staticmethod
    def parallel_boot(enabled, visible):
        report = fixture(visible, 3, 12, mode="rep")
        report["cpus"] = 2
        guest = report["guest_timings"]
        guest["online_cpus"] = 2
        guest["submission_ns"] = dict(to_surface=6000000, wait_scene=500, scene=100, total=6000600)
        if enabled:
            guest["parallel"] = dict(
                first=dict(attempts=20, completed=14, overlap=10, peer_timers=8, peer_syscalls=6, failures=0),
                stop=dict(attempts=25, completed=17, overlap=11, peer_timers=9, peer_syscalls=8, failures=0))
        return report

    def test_paired_threads_require_equal_live_cpu_counts_and_early_overlap(self):
        for idx, (name, path) in enumerate(self.paths.items()):
            report = self.parallel_boot(name in pair.ENABLED, 15 + idx)
            path.write_text(json.dumps(report))
        stats = pair.compare(self.root, parallel=True)
        self.assertEqual((stats["comparison"], stats["cpus"]), ("parallel_quantum", 2))
        self.assertEqual(stats["mean_enabled"]["guest_pair_first_completed"], 14)
        self.assertEqual(stats["mean_baseline"]["guest_pair_stop_completed"], 0)
        self.assertEqual(stats["mean_enabled_minus_baseline"]["guest_submission_ns"], 0)
        with self.assertRaises(ValueError):
            pair.compare(self.root, parallel=True, quad=True)
        with self.assertRaises(ValueError):
            pair.compare(self.root, batch=True)

    def test_rejects_mismatched_executions_and_damaged_surface_timing(self):
        for change in (
                lambda r, g: r.update(cpus=1),
                lambda r, g: g.update(online_cpus=True),
                lambda r, g: g["submission_ns"].update(total=6000601),
                lambda r, g: g["parallel"]["first"].update(overlap=0),
                lambda r, g: g["parallel"]["first"].update(overlap=15),
                lambda r, g: g["parallel"]["first"].update(overlap=True),
                lambda r, g: g["parallel"]["stop"].update(failures=1),
                lambda r, g: g["parallel"]["stop"].update(overlap=9),
                lambda r, g: g["parallel"]["stop"].update(attempts=21),
                lambda r, g: g["parallel"]["stop"].update(peer_syscalls=7),
                lambda r, g: g["parallel"]["stop"].update(peer_syscalls=2, peer_timers=15)):
            report = self.parallel_boot(True, 15)
            change(report, report["guest_timings"])
            with self.assertRaises(ValueError):
                pair.sample(report, True, parallel=True)
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.parallel_boot(not enabled, 15), enabled, parallel=True)

    def test_pair_serial_requires_exact_rows_and_order(self):
        report = self.parallel_boot(True, 15)
        guest = report["guest_timings"]
        rows = []
        for phase, sample in guest["parallel"].items():
            fields = " ".join(f"{k}={sample[k]}" for k in pair.elf_telegram.PAIR_KEYS)
            rows.append(f"linux: Telegram parallel {phase} {fields}\r\n")
        first = "linux: Telegram first "
        stop = "linux: Telegram stop "
        end = "desktop job telegram exit=0 "
        log = first + "\n" + rows[0] + stop + "\n" + rows[1] + end
        parse = pair.elf_telegram.parallel_counts
        self.assertEqual(parse(log, 0, log.index(stop), guest, guest["stop"]), guest["parallel"])
        self.assertIsNone(parse("ordinary", 0, 1, guest, guest["stop"]))
        for invalid in (log + rows[0], log.replace(rows[0], ""), log.replace(rows[1], ""),
                        log.replace("completed=14", "completed=014"), log.replace(end, ""),
                        log.replace(rows[1], rows[0]), log.replace("failures=0", "failures=2"),
                        log.replace("peer_timers=9", "peer_timers=18446744073709551616")):
            with self.assertRaises(ValueError):
                parse(invalid, 0, invalid.index(stop), guest, guest["stop"])

    def quad_fixture(self, enabled, visible):
        report = fixture(visible, 3, 10, mode="rep")
        count = 340 if enabled else 678
        for row in (report["launch_medium"], report["guest_timings"]):
            row["ahci"].update(commands=count, paired=0 if enabled else 676, quads=338 if enabled else 0)
            row["body_us"] = dict(requests=count, work_calls=count, receive_calls=count,
                                  elapsed=100 + count, between=count, stream=100, work=70,
                                  receive=22, transport=8)
        return report

    def single_cpu_fixture(self, visible=20):
        r = self.quad_fixture(False, visible)
        g = r["guest_timings"]
        g.update(online_cpus=1, mount_ms=3, dma_verified_blocks=1353)
        g["phases_ms"].update(to_volume=2, verify_and_mount=1, open_process=1)
        return r

    def turn_fixture(self, enabled, visible=20):
        report = self.single_cpu_fixture(visible)
        guest = report["guest_timings"]
        guest["submission_ns"] = dict(to_surface=6000000, wait_scene=500, scene=100, total=6000600)
        for row in (guest, guest["stop"]):
            row.update(leader_turns=8, batch_limit=128)
            if enabled:
                row["batch_turns"] = 3
            else:
                row["batch_handoffs"] = 0
        return report

    def test_batch_turn_uses_two_exercised_boots_and_unmodified_controls(self):
        for i, (name, path) in enumerate(self.paths.items()):
            report = self.turn_fixture(name in pair.ENABLED, 24 + i)
            if name == "baseline2":
                guest = report["guest_timings"]
                guest["batch_handoffs"] = guest["stop"]["batch_handoffs"] = 4
            path.write_text(json.dumps(report))
        result = self.cli("--batch-turn")
        self.assertEqual((result["comparison"], result["cpus"]), ("batch_turn", 1))
        self.assertEqual(result["mean_enabled"]["guest_batch_turns"], 3)
        self.assertEqual(result["mean_baseline"]["guest_batch_turns"], 0)
        self.assertEqual(result["mean_baseline"]["guest_batch_handoffs"], 2)
        self.assertEqual(result["mean_baseline"]["guest_leader_turns"], 8)
        self.assertEqual(result["mean_enabled"]["guest_submission_ns"], 6000600)
        with self.assertRaisesRegex(ValueError, "select one comparison"):
            pair.compare(self.root, batch_turn=True, batch=True)
        for name in pair.BOOTS:
            path = self.paths[name]
            original = path.read_text()
            broken = json.loads(original)
            broken["guest_timings"]["stop"]["batch_turns"] = 0
            path.write_text(json.dumps(broken))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                pair.compare(self.root, batch_turn=True)
            path.write_text(original)

    def test_batch_turn_requires_distinct_handoffs_ordinary_turns_and_complete_markers(self):
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.turn_fixture(not enabled), enabled, batch_turn=True)
            with self.assertRaisesRegex(ValueError, "leader turns"):
                report = self.turn_fixture(enabled)
                guest = report["guest_timings"]
                guest["leader_turns"] = guest["stop"]["leader_turns"] = 0
                pair.sample(report, enabled, batch_turn=True)
        for key, value in (("batch_turns", 0), ("batch_turns", True), ("batch_turns", 5),
                           ("batch_handoffs", 2), ("batch_limit", 256), ("leader_turns", 5)):
            report = self.turn_fixture(True)
            guest = report["guest_timings"]
            guest[key] = guest["stop"][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                pair.sample(report, True, batch_turn=True)
        report = self.turn_fixture(True)
        with self.assertRaisesRegex(ValueError, "unexpected third"):
            pair.sample(report, True, batch=True)
        report["guest_timings"]["submission_ns"]["total"] += 1
        with self.assertRaisesRegex(ValueError, "submission"):
            pair.sample(report, True, batch_turn=True)

    def private_fixture(self, enabled, visible=20):
        r = self.single_cpu_fixture(visible)
        if enabled:
            r["guest_timings"]["private_fork"] = dict(pages=95474, user_copy=39, user_promote=77,
                                                      kernel_copy=2, kernel_promote=6125)
        return r

    def test_private_writes_with_same_io_and_different_boot_order(self):
        for i, (name, path) in enumerate(self.paths.items()):
            path.write_text(json.dumps(self.private_fixture(name in pair.ENABLED, 24 + i)))
        result = self.cli("--private-fork")
        self.assertEqual((result["comparison"], result["cpus"]), ("private_fork", 1))
        self.assertEqual(result["mean_enabled"]["guest_fork_deferred_pages"], 95474)
        self.assertEqual(result["mean_enabled"]["guest_fork_copied_pages"], 41)
        self.assertEqual(result["mean_enabled"]["guest_fork_promoted_pages"], 6202)
        self.assertEqual(result["mean_enabled"]["guest_fork_copied_bytes"], 167936)
        self.assertEqual(result["mean_baseline"]["guest_fork_deferred_pages"], 0)
        self.assertEqual(result["mean_enabled"]["guest_open_process_ms"], 1)
        self.assertEqual(result["mean_enabled"]["guest_to_mapped_ms"], 4)
        self.assertEqual(result["launch_medium"]["ahci"]["commands"], 678)
        with self.assertRaises(ValueError):
            pair.compare(self.root, private_fork=True, parallel=True)

    def test_private_fork_rejects_invalid_samples_and_accidental_control_activity(self):
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.private_fixture(not enabled), enabled, private_fork=True)
        for key, replacement in (("private_fork", None), ("private_fork", True),
                                 ("dma_verified_blocks", 1352), ("verification", {}),
                                 ("online_cpus", 2), ("first_frame_ms", 11), ("mount_ms", 4)):
            report = self.private_fixture(True)
            report["guest_timings"][key] = replacement
            with self.subTest(key=key, replacement=replacement), self.assertRaises(ValueError):
                pair.sample(report, True, private_fork=True)
        for changes in (dict(extra=1), dict(pages=6201), dict(pages=True), dict(user_copy=-1),
                        dict(kernel_copy=0, kernel_promote=0), dict(user_copy=0, user_promote=0),
                        dict(kernel_copy=95474), dict(pages=1 << 64)):
            report = self.private_fixture(True)
            report["guest_timings"]["private_fork"].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                pair.sample(report, True, private_fork=True)
        with self.assertRaisesRegex(ValueError, "unexpected private fork"):
            pair.sample(self.private_fixture(True), True, batch=True)
        report = self.private_fixture(True)
        for row in (report["guest_timings"], report["launch_medium"]):
            row["ahci"].update(commands=340, quads=338, paired=0)
        with self.assertRaisesRegex(ValueError, "paired reads"):
            pair.sample(report, True, private_fork=True)

    def test_private_record_belongs_to_teardown_of_the_same_family(self):
        read = pair.elf_telegram.fork_counters
        row = ("private fork: pages=95474 user_copy=39 user_promote=77 "
               "kernel_copy=2 kernel_promote=6125\r\n")
        exit_line = "desktop job telegram exit=0 slices=200\r\n"
        log = "stop\r\n" + row + exit_line
        self.assertEqual(read(log, 0), self.private_fixture(True)["guest_timings"]["private_fork"])
        self.assertIsNone(read(exit_line, 0))
        for bad in (log + row, row + "stop\n" + exit_line, "stop\n" + exit_line + row,
                    log.replace(exit_line, ""), log.replace("95474", "0"), log.replace("39", "039"),
                    log.replace("95474", "95474000000000000000"), log.replace("copy", "other"),
                    log.replace("6125", "6125 extra"), log.replace("77", "-1")):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                read(bad, 0)

    def library_fixture(self, enabled, cpus, visible=21):
        report = self.single_cpu_fixture(visible) if cpus == 1 else self.shared_fixture(True, visible)
        guest = report["guest_timings"]
        guest["vectors"] = dict(avx=False, avx2=False, xcr0=0)
        guest["phases_ms"].setdefault("open_process", 0)
        guest["batch_limit"] = guest["stop"]["batch_limit"] = 128
        guest["submission_ns"] = dict(to_surface=6000000, wait_scene=500, scene=100, total=6000600)
        host = report["host_timings_ms"]
        host.update(launch_to_input_down=host["launch_to_stable_controls"],
                    launch_to_input_up=host["launch_to_input_repaint"] - 1)
        report["first_click"] = pair.input_observations(host, False)
        if enabled:
            del host["launch_to_first_transfer"], host["launch_to_volume"]
            host.update(launch_to_open=2, launch_to_first_read=3, launch_to_inventory=4, launch_to_base_files=5)
            for k in ("ahci", "body_us", "mount_ms", "phases_ms", "verification", "dma_verified_blocks"):
                guest.pop(k, None)
            rows = {"inventory": dict(packages_reads=168, completed_bytes=35425280)}
            for key, reads, size in (("loading", 1206, 315895296), ("mapped", 1206, 315895296),
                                     ("first", 1293, 338701824), ("stop", 1293, 338701824)):
                rows[key] = dict(packages_reads=reads + 33, completed_bytes=size, requests=reads,
                                 requested_bytes=size)
            guest.update(library_mapped_ms=7, library_reads=rows)
            report["launch_medium"] = dict(
                device="p", mode="demand-libraries", before_menu=125952, before_enter=125952,
                after_inventory=35639808, after_loading=316109824, after_read=338916352,
                file_bytes=354961776, full_transfer_bytes=354961920, read_bytes=338790400,
                metadata_bytes=88576, phases=rows)
            report["checks"] = pair.elf_telegram.native_checks(demand=True)
        return report

    def reuse_fixture(self, cpus, visible=21):
        report = self.library_fixture(True, cpus, visible)
        medium = report["launch_medium"]
        guest = report["guest_timings"]
        medium.update(demand_primary=True, demand_readonly=True, demand_cluster=True, demand_reuse=True)
        medium.update(after_loading=53_180_416, after_read=255_046_144, read_bytes=254_920_192)
        snapshots, costs = {}, {}
        for phase, requests, size, commands in (
                ("loading", 203, 52_965_888, 241), ("mapped", 204, 53_228_544, 243),
                ("first", 972, 254_831_616, 1548), ("stop", 972, 254_831_616, 1548)):
            medium["phases"][phase] = dict(requests=requests, requested_bytes=size,
                                           packages_reads=commands, completed_bytes=size)
            live = phase in ("first", "stop")
            snapshots[phase] = dict(pages=90 if live else 2 if phase == "mapped" else 0,
                                    read_faults=8 if live else 0, fetch_faults=4 if live else 0,
                                    requested_bytes=size - 52_965_888, readonly_pages=42 if live else 0,
                                    readonly_faults=8 if live else 0)
            costs[phase] = dict(
                paging=dict(blocks=requests - 1, repeated=1, reread_bytes=262656, read_us=120,
                            verify_us=104, publish_us=20, fault_us=10 if live else 0, peak_fault_us=2 if live else 0),
                cluster=dict(batches=10 if live else 0, pages=86 if live else 0, max_pages=16 if live else 0),
                reuse=dict(faults=2 if live else 0, pages=15 if live else 0))
        medium["primary_pages"] = guest["primary_pages"] = snapshots
        medium["primary_costs"] = guest["primary_costs"] = costs
        return report

    def direct_fixture(self, cpus, visible=21):
        sample = self.reuse_fixture(cpus, visible)
        medium = sample["launch_medium"]
        medium.update(demand_window512=True, demand_borrow=True)
        for phase, cost in medium["primary_costs"].items():
            shown = phase in ("first", "stop")
            peak = {"loading": 142, "mapped": 143}.get(phase, 512)
            cost["window"] = dict(active_blocks=min(256, peak), peak_blocks=peak,
                                  released_blocks=256 * shown, trim_us=11 * shown)
            cost["borrow"] = dict(faults=8 * shown, pages=71 * shown, joined=2 * shown)
        return sample

    def build_stack_series(self, cpus=2, policy=None):
        for i, (name, path) in enumerate(self.paths.items()):
            report = self.library_fixture(False, cpus, 21 + i)
            guest = report["guest_timings"]
            guest.update(files=1019, clients=2, releases=0)
            guest["stop"].update(clients=2)
            path.write_text(json.dumps(report))
            committed, pending = (16, 2032) if policy or name in pair.ENABLED else (2048, 0)
            mapped = guest["mount_ms"] + guest["phases_ms"]["open_process"]
            lines = ["Orbita OS: UEFI entry reached",
                     f"Orbita OS: smp AP bring-up started_cpus={cpus} firmware_aps={cpus-1}",
                     f"linux: verified profile=telegram files=1019 mount_ms={guest['mount_ms']}",
                     "linux: Telegram waiting for first window",
                     f"linux: Telegram initial stack committed={committed} pending={pending} guards=2",
                     f"linux: Telegram mapped private root sdk=0 network=offline elapsed_ms={mapped}"]
            for phase in ("first", "stop"):
                info = guest if phase == "first" else guest["stop"]
                elapsed = info.get("elapsed_ms", guest["first_frame_ms"])
                lines.append(f"linux: Telegram {phase} elapsed_ms={elapsed} calls={info['calls']} "
                             f"timers={info['timers']} enosys=0 clients=2 protocol_errors=0 "
                             f"frames={info['frames']} releases={info.get('releases', 0)} notices=0 last=none")
                if phase == "first" and policy and name in pair.ENABLED:
                    if policy == "thread-stacks":
                        lines.append("linux: Telegram thread stacks first pending=32512")
                    else:
                        lines.append("linux: Telegram page gdtr first owner=1")
            lines.append(f"desktop job telegram exit=0 slices={i+1} pid=1")
            path.with_name("serial.log").write_text("\r\n".join(lines) + "\r\n")

    def build_buffer_series(self):
        self.build_stack_series()
        marker = ("linux: Telegram paired buffers transferred=676 offered=676 prefix_bytes=97344 "
                  "avoided_bytes=177112000 matched=676 busy_entry=675 busy=0")
        for name, path in self.paths.items():
            serial = path.with_name("serial.log")
            lines = [line for line in serial.read_text().splitlines() if "initial stack" not in line]
            lines[2:2] = [
                "linux: Telegram first sectors bytes=43520",
                "linux: Telegram AHCI body commands=678 paired=676 quads=0 bytes=354918400",
                *([marker] if name in pair.ENABLED else []),
                "linux: Telegram body us requests=678 work_calls=678 receive_calls=678 elapsed=778 "
                "stream=100 work=70 receive=22 transport=8",
                "linux: Telegram desktop table pinned bytes=354961776 elapsed_ms=3",
                "linux: Telegram read verification prefix=1353 blocks=1354 main=676",
                "linux: Telegram verification blocks=1354 main=677 offloaded=677 workers=1",
                "linux: Telegram verified 100%",
                "linux: ORBIMG programs=4 libraries=384 source_files=0",
            ]
            serial.write_text("\r\n".join(lines) + "\r\n")
        return marker + "\n"

    def test_paired_buffers_keep_full_checks_and_measure_both_first_frame_and_response(self):
        marker = self.build_buffer_series()
        serial = self.paths["repeat"].with_name("serial.log")
        # Reclamation can bypass the helper. Offers alone are not confirmed hashes.
        late = ("linux: Telegram paired buffers transferred=630 offered=607 prefix_bytes=87408 "
                "avoided_bytes=159034000 matched=457 busy_entry=542 busy=46\n")
        serial.write_text(serial.read_text().replace(marker, late) + "private serial bytes\n")
        result = self.cli("--paired-buffer", "--cpus", "2")
        self.assertNotIn("private serial", json.dumps(result))
        self.assertEqual((result["comparison"], result["cpus"]), ("paired_buffer", 2))
        self.assertEqual(result["initial_transfers"]["enabled"], result["initial_transfers"]["baseline"])
        self.assertEqual(result["mean_enabled"]["guest_buffer_avoided_bytes"], 168073000)
        self.assertEqual(result["mean_baseline"]["guest_buffer_avoided_bytes"], 0)
        for i, name in enumerate(pair.BOOTS):
            run = result["runs"][name]
            self.assertEqual(run["guest_file_to_first_frame_bytes"], 354961920)
            self.assertEqual(run["guest_buffer_matched"] > 0, name in pair.ENABLED)
            self.assertEqual(run["guest_body_receive_us"], 22)
            self.assertEqual(run["guest_checked_inline"] + run["guest_checked_helper"]
                             + run["guest_checked_after_read"], 1354)
            self.assertEqual(run["guest_first_frame_ms"], 12)
            self.assertEqual(run["host_launch_to_frame_ms"], 7)
            self.assertEqual(run["host_launch_to_input_repaint_ms"], 25 + i)
            self.assertEqual(run["host_press_to_repaint_ms"], 2)
            self.assertEqual(run["host_release_to_repaint_ms"], 1)
        for bad in (None, 1, True, 2.0, 3):
            with self.assertRaises(ValueError):
                pair.compare(self.root, paired_buffer=True, cpus=bad)
        for extra in ("shared_read", "demand_stack", "demand_libraries", "batch_turn"):
            with self.assertRaisesRegex(ValueError, "select one"):
                pair.compare(self.root, paired_buffer=True, cpus=2, **{extra: True})

    def test_paired_buffers_reject_missing_or_unproved_handoffs_wrong_bytes_and_crossed_logs(self):
        marker = self.build_buffer_series()
        for name, path in self.paths.items():
            serial = path.with_name("serial.log")
            original = serial.read_text()
            invalid = [original + marker, original + "linux: Telegram prepared in dock\n",
                       original.replace("verification blocks=1354", "verification blocks=1353"),
                       original.replace("bytes=43520", "bytes=43521"), original.replace("paired=676", "paired=675"),
                       original.replace("prefix=1353", "prefix=1352"), original.replace("stream=100", "stream=101"),
                       original.replace("verified 100%", "verified 95%"), original.replace("source_files=0", "source_files=1"),
                       original.replace("first elapsed_ms=12", "first elapsed_ms=13"), original + "PANIC:\n"]
            if name in pair.ENABLED:
                invalid.extend((original.replace(marker, ""), original.replace(marker, "") + marker,
                                original.replace("matched=676", "matched=0"),
                                original.replace("matched=676", "matched=0676"),
                                original.replace("matched=676", "matched=677"),
                                original.replace("offered=676", "offered=675"),
                                original.replace("transferred=676", "transferred=675"),
                                original.replace("busy_entry=675", "busy_entry=676"),
                                original.replace("busy=0", "busy=1"),
                                original.replace("97344", "97343").replace("177112000", "177112001"),
                                original.replace("177112000", "177112001")))
            for bad in invalid:
                self.assertNotEqual(original, bad)
                serial.write_text(bad)
                with self.assertRaises(ValueError):
                    pair.compare(self.root, paired_buffer=True, cpus=2)
            serial.write_text(original)
        self.paths["repeat"].with_name("serial.log").write_text(self.paths["measure"].with_name("serial.log").read_text())
        with self.assertRaisesRegex(ValueError, "duplicate paired buffer serial"):
            pair.compare(self.root, paired_buffer=True, cpus=2)

    def test_stack_uses_the_same_full_reader_and_proves_the_mapping_before_first_entry(self):
        for cpus in (1, 2):
            self.build_stack_series(cpus)
            result = self.cli("--demand-stack", "--cpus", str(cpus))
            self.assertEqual((result["comparison"], result["cpus"]), ("demand_stack", cpus))
            self.assertEqual(result["initial_transfers"]["baseline"], result["initial_transfers"]["enabled"])
            self.assertEqual(result["mean_enabled"]["guest_initial_stack_bytes"], 65536)
            self.assertEqual(result["mean_baseline"]["guest_initial_stack_bytes"], 8388608)
            self.assertEqual(result["mean_enabled_minus_baseline"]["guest_initial_stack_pages"], -2032)
            for name in pair.BOOTS:
                self.assertEqual(result["device_reads"][name]["through"], "volume")
                self.assertEqual(result["runs"][name]["guest_file_to_first_frame_bytes"], 354961920)
                self.assertIn("guest_open_process_ms", result["runs"][name])
            for bad in (None, 3-cpus, True, 3):
                with self.assertRaises(ValueError):
                    pair.compare(self.root, demand_stack=True, cpus=bad)
            for key in ("private_fork", "shared_read", "batch_turn", "demand_libraries"):
                with self.assertRaisesRegex(ValueError, "select one"):
                    pair.compare(self.root, cpus=cpus, demand_stack=True, **{key: True})
            with self.assertRaises(ValueError):
                pair.compare(self.root, cpus=cpus, demand_stack=True, paging="sparse-invlpg")

    def test_thread_stacks_and_page_gdtr_keep_identical_initial_stacks_and_visible_windows(self):
        for policy in ("thread-stacks", "page-gdtr"):
            for cpus in (1, 2):
                self.build_stack_series(cpus, policy)
                result = self.cli("--" + policy, "--cpus", str(cpus))
                self.assertEqual(result["comparison"], policy.replace("-", "_"))
                self.assertEqual(result["initial_transfers"]["baseline"], result["initial_transfers"]["enabled"])
                for name, run in result["runs"].items():
                    self.assertEqual(run["guest_initial_stack_pages"], 16)
                    self.assertEqual(run["guest_pending_stack_pages"], 2032)
                    self.assertGreater(run["host_launch_to_visible_ms"], 0)
                    if policy == "thread-stacks":
                        self.assertEqual(run["guest_worker_pending_pages"], 32512 if name in pair.ENABLED else 0)
                for extra in ("demand_stack", "paired_buffer", "private_fork", "shared_read"):
                    with self.assertRaisesRegex(ValueError, "select one"):
                        pair.compare(self.root, cpus=cpus, stack_policy=policy, **{extra: True})

    def test_cold_comparison_keeps_input_waits_separate_on_both_arms(self):
        self.build_stack_series(policy="page-gdtr")
        for name, path in self.paths.items():
            row = json.loads(path.read_text())
            factor = 2 if name in pair.ENABLED else 1
            host = row["host_timings_ms"]
            down = host["launch_to_stable_controls"] + 1
            host.update(launch_to_input_down=down, launch_to_input_up=down + 3 * factor,
                        launch_to_input_repaint=down + 5 * factor, launch_to_login=down + 16 * factor,
                        press_to_repaint=5 * factor, release_to_repaint=2 * factor,
                        release_to_login=13 * factor)
            row["first_click"] = pair.input_observations(host, False)
            row["cold_launch"] = pair.cold_observations(host, row["guest_timings"], row["launch_medium"])
            path.write_text(json.dumps(row))
        result = pair.compare(self.root, cpus=2, stack_policy="page-gdtr")
        for key, ms in (("press_to_repaint", 5), ("release_to_repaint", 2), ("release_to_login", 13)):
            metric = f"host_{key}_ms"
            self.assertEqual(result["mean_baseline"][metric], ms)
            self.assertEqual(result["mean_enabled"][metric], ms * 2)
            self.assertEqual(result["mean_enabled_minus_baseline"][metric], ms)

    def test_stack_policies_require_one_real_first_frame_marker_and_matching_cold_arms(self):
        for policy, token, invalid in (
                ("thread-stacks", "pending=32512", ("pending=0", "pending=01", "pending=4294967296")),
                ("page-gdtr", "owner=1", ("owner=0", "owner=01", "owner=2"))):
            self.build_stack_series(policy=policy)
            first = self.paths["measure"].with_name("serial.log").read_text()
            marker = next(line for line in first.splitlines(keepends=True) if token in line)
            for name, path in self.paths.items():
                serial = path.with_name("serial.log")
                original = serial.read_text()
                bad = [original.replace("committed=16 pending=2032", "committed=2048 pending=0"),
                       original + marker, original.replace("frames=1 ", "frames=0 ")]
                if name in pair.ENABLED:
                    bad += [original.replace(marker, ""), original.replace(marker, "") + marker,
                            marker + original.replace(marker, "")]
                    bad += [original.replace(token, failure) for failure in invalid]
                for log in bad:
                    serial.write_text(log)
                    with self.subTest(name=name, policy=policy, bad=log), self.assertRaisesRegex(ValueError, name):
                        pair.compare(self.root, cpus=2, stack_policy=policy)
                serial.write_text(original)
                initial = path.read_text()
                report = json.loads(initial)
                report["host_timings_ms"]["launch_to_visible"] = 0
                path.write_text(json.dumps(report))
                with self.assertRaisesRegex(ValueError, name):
                    pair.compare(self.root, cpus=2, stack_policy=policy)
                path.write_text(initial)
            for other in ("thread-stacks", "page-gdtr", "unknown"):
                if other != policy:
                    with self.assertRaises(ValueError):
                        pair.compare(self.root, cpus=2, stack_policy=other)
            with self.assertRaises(ValueError):
                pair.compare(self.root, cpus=2, demand_stack=True)

    def test_stack_rejects_crossed_arms_malformed_counts_missing_guards_and_mixed_readers(self):
        self.build_stack_series()
        for name, path in self.paths.items():
            opposite = "baseline1" if name in pair.ENABLED else "measure"
            serial = path.with_name("serial.log")
            original = serial.read_text()
            line = original.splitlines(keepends=True)[4]
            for bad in ("", self.paths[opposite].with_name("serial.log").read_text(),
                        original.replace(line, ""), original.replace(line, line + line),
                        original.replace(line, "") + line,
                        original.replace("committed=", "committed=0"),
                        original.replace("pending=", "pending=5"),
                        original.replace("files=1019", "files=1018"),
                        original.replace("clients=2", "clients=1"),
                        original.replace("guards=2", "guards=1"),
                        original.replace("network=offline", "network=tcp"),
                        original.replace("started_cpus=2", "started_cpus=1"),
                        original.replace("elapsed_ms=4\n", "elapsed_ms=5\n"),
                        original.replace("calls=10000", "calls=10001"),
                        original.replace("exit=0", "exit=1"),
                        original + "linux: Telegram demand mapped requests=12\n",
                        original + "PANIC:\n", original + "Orbita OS: UEFI entry reached\n"):
                serial.write_text(bad)
                with self.subTest(name=name, bad=bad), self.assertRaisesRegex(ValueError, name):
                    pair.compare(self.root, cpus=2, demand_stack=True)
            serial.write_text(original)
            initial = path.read_text()
            path.write_text(json.dumps(self.library_fixture(True, 2, 25)))
            with self.assertRaisesRegex(ValueError, name):
                pair.compare(self.root, cpus=2, demand_stack=True)
            path.write_text(initial)

    def test_stack_rejects_replayed_serial_and_duplicate_measurements_in_distinct_reports(self):
        self.build_stack_series()
        path = self.paths["repeat"]
        path.with_name("serial.log").write_text(self.paths["measure"].with_name("serial.log").read_text())
        with self.assertRaisesRegex(ValueError, "duplicate initial stack serial"):
            pair.compare(self.root, cpus=2, demand_stack=True)
        self.build_stack_series()
        first = json.loads(self.paths["measure"].read_text())
        path.write_text(json.dumps(dict(first, unrelated=True)))
        with self.assertRaisesRegex(ValueError, "duplicate boot measurements"):
            pair.compare(self.root, cpus=2, demand_stack=True)

    def build_sparse_series(self, cpus=2, limit=16):
        for i, (name, path) in enumerate(self.paths.items()):
            sample = self.direct_fixture(cpus, 21 + i)
            guest = sample["guest_timings"]
            path.write_text(json.dumps(sample))
            lines = ["Orbita OS: UEFI entry reached",
                     f"Orbita OS: smp AP bring-up started_cpus={cpus} firmware_aps={cpus-1}"]
            threshold = limit if name in pair.ENABLED else 0
            for j, phase in enumerate(("first", "stop")):
                info = guest if j == 0 else guest["stop"]
                elapsed = info.get("elapsed_ms", guest["first_frame_ms"])
                lines.append(f"linux: Telegram {phase} elapsed_ms={elapsed} calls={info['calls']} "
                             f"timers={info['timers']} enosys=0 clients=2 protocol_errors=0 "
                             f"frames={info['frames']} releases={info.get('releases', 0)} notices=0 last=none")
                cr3, invlpg = {0: (15, 0), 4: (10, 11), 16: (1, 115)}[threshold]
                extra = 4 if j else 0
                lines.append(f"linux: Telegram sparse tlb {phase} limit={threshold} image=8 exec=2 "
                             f"anon={5+extra} cr3={cr3+extra} invlpg={invlpg} invalid=0 "
                             f"bins=3/3/{101+i},2/8/203,5/40/350,4/64/865,{1+extra}/{32+extra*17}/{96+extra}")
            path.with_name("serial.log").write_text("\r\n".join(lines) + "\r\n")

    def test_sparse_invalidation_comparison_preserves_both_direct_boot_series(self):
        for cpus, limit, mode in [(1, 16, "sparse-invlpg"), (2, 16, "sparse-invlpg"),
                                  (1, 4, "sparse-invlpg4"), (2, 4, "sparse-invlpg4")]:
            self.build_sparse_series(cpus, limit)
            result = self.cli("--" + mode, "--cpus", str(cpus))
            self.assertEqual(result["comparison"], mode.replace("-", "_"))
            self.assertEqual(set(result["primary_costs"]), set(pair.BOOTS))
            self.assertEqual(set(result["primary_snapshots"]), set(pair.BOOTS))
            self.assertTrue(all(obs["through"] == "stop" for obs in result["device_reads"].values()))
            self.assertEqual(result["sparse_tlb"]["repeat"]["first"]["limit"], limit)
            self.assertEqual(result["mean_baseline"]["guest_tlb_invlpg"], 0)
            self.assertEqual(result["mean_enabled"]["guest_tlb_invlpg"], 115 if limit == 16 else 11)
            bins = result["first_tlb_costs"]
            self.assertEqual(bins["enabled"]["9-16"]["pages_per_call"], 16)
            self.assertEqual(bins["baseline"]["1-1"]["ns_per_call"], 34.167)
            self.assertEqual(bins["enabled"]["2-4"]["calls"], 4)

    def test_sparse_invalidation_rejects_missing_mismatched_or_spliced_serial(self):
        self.build_sparse_series()
        path = self.paths["measure"].with_name("serial.log")
        log = path.read_text()
        for before, after in [
            ("limit=16", "limit=4"), ("image=8", "image=7"), ("invlpg=115", "invlpg=114"),
            ("cr3=1 ", "cr3=2 "), ("invalid=0", "invalid=1"),
            ("5/40/350", "5/41/350"), ("4/64/865", "4/64/999999999"),
            ("3/3/101", "3/3/102"), ("3/3/101", "3/3/-1"),
            ("sparse tlb first", "sparse tlb stop"), ("sparse tlb stop", "missing"),
            ("elapsed_ms=12", "elapsed_ms=18"), ("started_cpus=2", "started_cpus=1"),
            ("UEFI entry reached", "PANIC: duplicate"),
        ]:
            self.assertIn(before, log)
            path.write_text(log.replace(before, after, 1))
            with self.subTest(before=before, after=after), self.assertRaises(ValueError):
                pair.compare(self.root, cpus=2, paging="sparse-invlpg")
        for broken in (log + log, "\n".join(reversed(log.splitlines())), ""):
            path.write_text(broken)
            with self.assertRaises(ValueError):
                pair.compare(self.root, cpus=2, paging="sparse-invlpg")

    def test_sparse_invalidation_never_accepts_a_full_load_or_mixed_threshold(self):
        self.build_sparse_series()
        with self.assertRaises(ValueError):
            pair.compare(self.root, cpus=2, paging="sparse-invlpg4")
        self.paths["baseline2"].write_text(json.dumps(self.library_fixture(False, 2, 74)))
        with self.assertRaises(ValueError):
            pair.compare(self.root, cpus=2, paging="sparse-invlpg")
        self.build_sparse_series()
        self.paths["baseline1"].write_text(self.paths["baseline2"].read_text())
        with self.assertRaises(ValueError):
            pair.compare(self.root, cpus=2, paging="sparse-invlpg")

    def test_sparse_tlb_rejects_replayed_serial_with_distinct_host_times(self):
        self.build_sparse_series()
        first = self.paths["baseline1"].with_name("serial.log")
        second = self.paths["baseline2"].with_name("serial.log")
        second.write_bytes(first.read_bytes())
        with self.assertRaisesRegex(ValueError, "duplicate sparse TLB serial"):
            pair.compare(self.root, cpus=2, paging="sparse-invlpg")

    def combined_fixture(self, combined, cpus=2, visible=21):
        sample = self.direct_fixture(cpus, visible)
        medium = sample["launch_medium"]
        if combined:
            medium.update(demand_sector=True, demand_block=True)
        for phase, count, size, extended in (("inventory", 136, 35_425_280, 32),
                                             ("loading", 203, 52_965_888, 35),
                                             ("mapped", 204, 53_228_544, 36),
                                             ("first", 798, 209_143_296, 429),
                                             ("stop", 907, 237_767_680, 528)):
            row = medium["phases"][phase]
            row.update(completed_bytes=size, packages_reads=count if combined else count + extended)
            if combined:
                row.update(extended=extended)
            if phase != "inventory":
                row.update(requested_bytes=size, requests=count)
                medium["primary_pages"][phase]["requested_bytes"] = size - 52_965_888
                if combined:
                    snapshot = medium["primary_pages"][phase]
                    snapshot["readonly_distinct"] = snapshot["readonly_pages"]
                cost = medium["primary_costs"][phase]
                cost["paging"]["blocks"] = count - 1
                if combined and phase in ("first", "stop"):
                    cost["cluster"]["max_pages"] = 63
        medium["read_bytes"] = medium["metadata_bytes"] + medium["phases"]["stop"]["completed_bytes"]
        medium["after_read"] = medium["before_enter"] + medium["read_bytes"]
        return sample

    def test_combined_checks_both_readers_boot_order_and_repaint(self):
        for cpus in (1, 2):
            for direct in (False, True):
                paging = "combined-direct" if direct else "combined"
                for i, (name, path) in enumerate(self.paths.items()):
                    active = name in pair.ENABLED
                    row = (self.combined_fixture(active, cpus, 21 + i) if active or direct
                           else self.library_fixture(False, cpus, 17 + i))
                    path.write_text(json.dumps(row))
                    path.with_name("serial.log").write_text("private-" + name)
                with mock.patch.object(pair, "validate_reader_boot") as verify:
                    result = pair.compare(self.root, cpus=cpus, paging=paging)
                self.assertEqual([(call.args[0], call.args[2]) for call in verify.call_args_list],
                                 [("private-" + name, direct or name in pair.ENABLED) for name in pair.BOOTS])
                self.assertNotIn("private-", json.dumps(result))
                self.assertEqual(result["comparison"], "demand_" + paging.replace("-", "_"))
                self.assertEqual(result["device_reads"]["baseline1"]["through"], "stop" if direct else "volume")
                self.assertEqual(result["mean_enabled"]["host_release_to_repaint_ms"], 1)
                for name in pair.BOOTS:
                    for key in ("guest_first_frame_ms", "host_launch_to_frame_ms",
                                "host_launch_to_input_repaint_ms", "host_press_to_repaint_ms"):
                        self.assertGreater(result["runs"][name][key], 0)
                    for key in ("primary_costs", "primary_snapshots", "reader_phases"):
                        self.assertEqual(name in result[key], direct or name in pair.ENABLED)
                self.assertEqual(result["reader_phases"]["repeat"]["first"]["extended"], 429)
                self.assertEqual(result["primary_costs"]["measure"]["first"]["cluster"]["max_pages"], 63)
                self.paths["repeat"].with_name("serial.log").write_text("private-measure")
                with mock.patch.object(pair, "validate_reader_boot"), self.assertRaisesRegex(ValueError, "duplicate"):
                    pair.compare(self.root, cpus=cpus, paging=paging)

    def test_combined_proof_rejects_a_missing_or_overcounted_distinct_page_total(self):
        for value in (None, 0, False, 43, 23_428, 42.0):
            row = self.combined_fixture(True)
            row["launch_medium"]["primary_pages"]["first"]["readonly_distinct"] = value
            with self.assertRaises(ValueError):
                pair.sample(row, True, cpus=2, paging="combined")

    def test_combined_rejects_wrong_flags_unexercised_policies_and_changed_control(self):
        for key in ("demand_sector", "demand_block", "demand_window512", "demand_borrow"):
            row = self.combined_fixture(True)
            del row["launch_medium"][key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                pair.sample(row, True, cpus=2, paging="combined")
        for phase, key, value in (("loading", "packages_reads", 238), ("mapped", "extended", 35),
                                  ("first", "extended", 36), ("first", "extended", True)):
            row = self.combined_fixture(True)
            row["launch_medium"]["phases"][phase][key] = value
            with self.subTest(phase=phase, key=key, value=value), self.assertRaises(ValueError):
                pair.sample(row, True, cpus=2, paging="combined")
        for peak in (16, 64):
            row = self.combined_fixture(True)
            row["launch_medium"]["primary_costs"]["first"]["cluster"]["max_pages"] = peak
            with self.assertRaises(ValueError):
                pair.sample(row, True, cpus=2, paging="combined")
        with self.assertRaises(ValueError):
            pair.sample(self.combined_fixture(True), True, cpus=2, paging="direct")
        initial = {key: self.combined_fixture(key == "enabled")["launch_medium"]["phases"]
                   for key in ("enabled", "baseline")}
        pair.check_direct_control(initial)
        initial["baseline"]["mapped"]["packages_reads"] += 1
        with self.assertRaises(ValueError):
            pair.check_direct_control(initial)

    def test_reader_replays_private_serial_and_compares_every_guest_counter(self):
        if __package__:
            from . import test_elf_ready
        else:
            import test_elf_ready
        evidence = test_elf_ready.DemandLibraries()
        evidence.setUp()
        log, medium = evidence.sector_log()
        log = ("Orbita OS: UEFI entry reached\nOrbita OS: smp AP bring-up started_cpus=2 firmware_aps=1\n"
               "Orbita OS: user vector state avx=false avx2=false xcr0=off\n" + log)
        guest = pair.elf_telegram.native_measurements(log, True, True, demand_medium=medium)
        row = dict(guest_timings=guest, cpus=2, launch_medium=medium)
        pair.validate_reader_boot(log, row, True)
        for broken in (log + log, log + "PANIC:", log + "linux: Telegram sparse tlb first ",
                       log.replace("extended=36", "extended=37"),
                       log.replace("started_cpus=2", "started_cpus=1"), log.replace("exit=0 ", "exit=1 ")):
            with self.assertRaises(ValueError):
                pair.validate_reader_boot(broken, row, True)
        guest["first_frame_ms"] += 1
        with self.assertRaisesRegex(ValueError, "disagree"):
            pair.validate_reader_boot(log, row, True)

    def test_direct_read_compares_all_cpu_and_firmware_pairs(self):
        for cpus in (1, 2):
            for i, (name, path) in enumerate(self.paths.items()):
                row = (self.direct_fixture(cpus, 21 + i) if name in pair.ENABLED
                       else self.library_fixture(False, cpus, 17 + i))
                path.write_text(json.dumps(row))
            result = self.cli("--demand-direct", "--cpus", str(cpus))
            self.assertEqual(result["comparison"], "demand_direct")
            self.assertEqual(result["primary_costs"]["repeat"]["first"]["borrow"]["pages"], 71)
            self.assertEqual(result["primary_costs"]["measure"]["first"]["window"]["released_blocks"], 256)
            self.assertEqual(result["device_reads"]["baseline1"]["through"], "volume")

    def test_direct_read_rejects_foreign_profiles_and_inconsistent_totals(self):
        for group, field, value in (("borrow", "joined", 3), ("borrow", "pages", 74),
                                    ("borrow", "faults", 0), ("borrow", "pages", 70),
                                    ("borrow", "joined", False), ("window", "trim_us", 12),
                                    ("window", "released_blocks", 0), ("window", "active_blocks", 257)):
            sample = self.direct_fixture(1)
            sample["launch_medium"]["primary_costs"]["stop"][group][field] = value
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                pair.sample(sample, True, cpus=1, paging="direct")
        for key in ("demand_window512", "demand_borrow"):
            sample = self.direct_fixture(1)
            del sample["launch_medium"][key]
            with self.assertRaises(ValueError):
                pair.sample(sample, True, cpus=1, paging="direct")
        for sample, paging in ((self.reuse_fixture(1), "direct"), (self.direct_fixture(1), "reuse")):
            with self.assertRaises(ValueError):
                pair.sample(sample, True, cpus=1, paging=paging)

    def test_reuse_compares_same_cpu_cold_boot_with_unmodified_full_load(self):
        for cpus in (1, 2):
            for i, (name, path) in enumerate(self.paths.items()):
                row = (self.reuse_fixture(cpus, 21 + i) if name in pair.ENABLED
                       else self.library_fixture(False, cpus, 17 + i))
                path.write_text(json.dumps(row))
            result = self.cli("--demand-reuse", "--cpus", str(cpus))
            self.assertEqual(result["comparison"], "demand_reuse")
            self.assertEqual(result["mean_baseline"]["guest_file_to_first_frame_bytes"], 354961920)
            self.assertEqual(result["mean_enabled"]["guest_file_to_first_frame_bytes"], 254831616)
            self.assertEqual(result["primary_costs"]["measure"]["first"]["reuse"]["pages"], 15)
            self.assertEqual(result["primary_snapshots"]["repeat"]["first"]["readonly_faults"], 8)
            self.assertEqual(result["device_reads"]["baseline1"]["through"], "volume")
            self.assertEqual(result["device_reads"]["measure"]["through"], "stop")

    def test_reuse_rejects_mixed_kernels_and_invalid_or_decreasing_counters(self):
        for mode in ("primary", "readonly", "cluster", "unsupported"):
            with self.assertRaises(ValueError):
                pair.sample(self.reuse_fixture(1), True, cpus=1, paging=mode)
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.library_fixture(True, 1), enabled, cpus=1, paging="reuse")
        for group, field, value in (
                ("paging", "blocks", 970), ("paging", "read_us", -1), ("paging", "reread_bytes", 513),
                ("paging", "peak_fault_us", 11), ("paging", "repeated", 0),
                ("cluster", "pages", 90), ("cluster", "batches", 13), ("cluster", "max_pages", 17),
                ("reuse", "pages", 34), ("reuse", "pages", 1), ("reuse", "faults", 0),
                ("reuse", "faults", True)):
            row = self.reuse_fixture(2)
            row["launch_medium"]["primary_costs"]["stop"][group][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                pair.sample(row, True, cpus=2, paging="reuse")

    def test_library_comparison_preserves_slower_times_and_distinct_sector_endpoints(self):
        for cpus in (1, 2):
            for i, (name, path) in enumerate(self.paths.items()):
                visible = (21, 16, 17, 24)[i]
                path.write_text(json.dumps(self.library_fixture(name in pair.ENABLED, cpus, visible)))
            result = self.cli("--demand-libraries", "--cpus", str(cpus))
            self.assertEqual((result["comparison"], result["cpus"]), ("demand_libraries", cpus))
            self.assertEqual(tuple(result["runs"]), pair.BOOTS)
            self.assertEqual(result["mean_baseline"]["guest_file_to_stop_bytes"], 354961920)
            self.assertEqual(result["mean_enabled"]["guest_file_after_mapping_bytes"], 22806528)
            delta = result["mean_enabled_minus_baseline"]
            self.assertEqual(delta["host_launch_to_visible_ms"], 6)
            self.assertEqual(delta["guest_file_to_mapped_bytes"], -39066624)
            self.assertEqual(delta["guest_file_to_first_frame_bytes"], -16260096)
            self.assertEqual(delta["guest_file_to_stop_bytes"], -16260096)
            self.assertEqual(delta["guest_to_mapped_ms"], 3)
            self.assertEqual(delta["guest_run_until_frame_ms"], -3)
            self.assertEqual(result["device_reads"]["repeat"]["through"], "stop")
            self.assertEqual(result["device_reads"]["baseline1"]["through"], "volume")
            self.assertEqual(result["device_reads"]["measure"]["metadata_bytes"], 88576)
            self.assertEqual(result["initial_transfers"]["baseline"]["ahci"]["paired"], 676)
            with self.assertRaisesRegex(ValueError, "measure"):
                pair.compare(self.root, demand_libraries=True, cpus=3-cpus)

    def test_library_reads_after_the_first_frame_can_exceed_the_control_total(self):
        report = self.library_fixture(True, 1)
        medium = report["launch_medium"]
        stop = medium["phases"]["stop"]
        extra = 128 * (256 << 10)
        for k in ("packages_reads", "requests"):
            stop[k] += 128
        for k in ("completed_bytes", "requested_bytes"):
            stop[k] += extra
        for k in ("after_read", "read_bytes"):
            medium[k] += extra
        _, metrics = pair.sample(report, True, demand_libraries=True, cpus=1)
        self.assertEqual(metrics["guest_file_after_first_frame_bytes"], extra)
        self.assertGreater(metrics["guest_file_to_stop_bytes"], medium["full_transfer_bytes"])

    def test_library_series_requires_an_explicit_cpu_count_and_no_second_experiment(self):
        for cpus in (None, False, True, 0, 3):
            with self.assertRaisesRegex(ValueError, "cpus"):
                pair.compare(self.root, demand_libraries=True, cpus=cpus)
        with self.assertRaisesRegex(ValueError, "cpus"):
            pair.compare(self.root, cpus=1)
        for option in ("parallel", "batch", "serial", "vectors", "budget", "shared_read", "pinned_rx",
                       "private_paired", "private_fork", "quad", "batch_turn"):
            with self.subTest(option=option), self.assertRaisesRegex(ValueError, "select one"):
                pair.compare(self.root, demand_libraries=True, cpus=1, **{option: True})

    def test_library_comparison_rejects_wrong_kernels_and_disallows_duplicate_measurements(self):
        for name, path in self.paths.items():
            path.write_text(json.dumps(self.library_fixture(name in pair.ENABLED, 2, 20 + len(name))))
        # The two control runs have matching counters and times. A different
        # wall clock outside the measured run is insufficient proof of a fresh boot.
        bad = json.loads(self.paths["baseline1"].read_text())
        bad["elapsed_s"] = 100
        self.paths["baseline2"].write_text(json.dumps(bad))
        with self.assertRaisesRegex(ValueError, "baseline2: duplicate boot measurements"):
            pair.compare(self.root, demand_libraries=True, cpus=2)
        self.paths["baseline2"].write_text(json.dumps(self.library_fixture(False, 2, 33)))
        pair.compare(self.root, demand_libraries=True, cpus=2)
        repeated = self.paths["repeat"]
        original = repeated.read_text()
        bad = json.loads(original)
        for rows in (bad["guest_timings"]["library_reads"], bad["launch_medium"]["phases"]):
            rows["inventory"]["packages_reads"] += 1
        repeated.write_text(json.dumps(bad))
        with self.assertRaisesRegex(ValueError, "repeat: different initial transfers"):
            pair.compare(self.root, demand_libraries=True, cpus=2)
        repeated.write_text(original)
        for name, path in self.paths.items():
            original = path.read_text()
            path.write_text(json.dumps(self.library_fixture(name not in pair.ENABLED, 2, 40)))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                pair.compare(self.root, demand_libraries=True, cpus=2)
            path.write_text(original)

    def test_library_transfer_requires_exact_counter_layout_and_qmp_reconciliation(self):
        for change in (
                lambda m, rows: m.update(before_enter=0),
                lambda m, rows: m.update(after_inventory=35425280),
                lambda m, rows: m.update(after_loading=m["after_read"]+512),
                lambda m, rows: m.update(after_read=m["after_read"]-512),
                lambda m, rows: m.update(full_transfer_bytes=354961776),
                lambda m, rows: m.update(metadata_bytes=0),
                lambda m, rows: m.update(ahci={}),
                lambda m, rows: m.update(usb={}),
                lambda m, rows: rows.pop("mapped"),
                lambda m, rows: rows.update(running=rows["first"]),
                lambda m, rows: rows["inventory"].update(requests=136),
                lambda m, rows: rows["mapped"].update(requested_bytes=True),
                lambda m, rows: rows["first"].update(packages_reads=1238),
                lambda m, rows: rows["loading"].update(requests=1),
                lambda m, rows: rows["first"].update(completed_bytes=338701825, requested_bytes=338701825),
                lambda m, rows: rows["stop"].update(requested_bytes=338701312),
                lambda m, rows: rows.update(first=rows["mapped"]),
                lambda m, rows: rows["stop"].update(requests=1294),
                lambda m, rows: rows["stop"].update(packages_reads=1327)):
            report = self.library_fixture(True, 1)
            medium = report["launch_medium"]
            change(medium, medium["phases"])
            with self.subTest(change=change), self.assertRaises(ValueError):
                pair.sample(report, True, demand_libraries=True, cpus=1)
        report = self.library_fixture(True, 2)
        report["guest_timings"]["library_reads"] = {}
        with self.assertRaises(ValueError):
            pair.sample(report, True, demand_libraries=True, cpus=2)

    def test_library_comparison_rechecks_both_kernels_and_the_full_interaction(self):
        for enabled in (False, True):
            for change in (
                    lambda r, g: r.update(accelerator="tcg"),
                    lambda r, g: r.update(telegram_tcp=True),
                    lambda r, g: r.update(telegram_click_recording=True),
                    lambda r, g: r.update(telegram_settings_closed=False),
                    lambda r, g: r["first_click"].update(mode="short"),
                    lambda r, g: g.update(online_cpus=1),
                    lambda r, g: g.update(parallel={}),
                    lambda r, g: g.update(pinned_rx_bytes=1),
                    lambda r, g: g["stop"].update(releases=3),
                    lambda r, g: g["stop"].update(protocol_errors=1),
                    lambda r, g: g["stop"].update(batch_limit=256),
                    lambda r, g: g.update(library_mapped_ms=g["first_frame_ms"]),
                    lambda r, g: g.update(verification={}),
                    lambda r, g: g["submission_ns"].update(total=1)):
                report = self.library_fixture(enabled, 2)
                change(report, report["guest_timings"])
                with self.subTest(enabled=enabled, change=change), self.assertRaises((KeyError, ValueError)):
                    pair.sample(report, enabled, demand_libraries=True, cpus=2)

    def pinned_fixture(self, enabled, visible=20):
        r = self.single_cpu_fixture(visible)
        if enabled:
            r["guest_timings"].update(pinned_rx_bytes=77 * (2 << 20))
        return r

    def test_pinned_rx_matches_four_cold_boots_without_changing_transfers(self):
        for i, (name, path) in enumerate(self.paths.items()):
            path.write_text(json.dumps(self.pinned_fixture(name in pair.ENABLED, 24 + i)))
        result = self.cli("--pinned-rx")
        self.assertEqual((result["comparison"], result["cpus"]), ("pinned_rx", 1))
        self.assertEqual(result["mean_enabled"]["guest_pinned_rx_bytes"], 161480704)
        self.assertEqual(result["mean_baseline"]["guest_pinned_rx_bytes"], 0)
        self.assertEqual(result["mean_enabled"]["guest_open_process_ms"], 1)
        self.assertEqual(result["mean_enabled"]["guest_to_mapped_ms"], 4)
        self.assertEqual(result["launch_medium"]["ahci"]["commands"], 678)
        with self.assertRaises(ValueError):
            pair.compare(self.root, pinned_rx=True, quad=True)
        with self.assertRaises(ValueError):
            pair.compare(self.root, pinned_rx=True, private_fork=True)

    def test_pinned_rx_rejects_incomplete_maps_changed_io_and_wrong_baseline(self):
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.pinned_fixture(not enabled), enabled, pinned_rx=True)
        for key, replacement in (("pinned_rx_bytes", 76 * (2 << 20)), ("pinned_rx_bytes", True),
                                 ("dma_verified_blocks", 1352), ("verification", {}),
                                 ("online_cpus", 2), ("first_frame_ms", 11), ("mount_ms", 4)):
            report = self.pinned_fixture(True)
            report["guest_timings"][key] = replacement
            with self.subTest(key=key, replacement=replacement), self.assertRaises(ValueError):
                pair.sample(report, True, pinned_rx=True)
        with self.assertRaisesRegex(ValueError, "unexpected pinned code"):
            pair.sample(self.pinned_fixture(True), True, batch=True)
        report = self.pinned_fixture(True)
        for row in (report["guest_timings"], report["launch_medium"]):
            row["ahci"].update(commands=340, quads=338, paired=0)
        with self.assertRaisesRegex(ValueError, "paired reads"):
            pair.sample(report, True, pinned_rx=True)

    def test_pinned_record_must_follow_verification_and_precede_the_mapping(self):
        read = pair.elf_telegram.pinned_code
        row = "linux: Telegram pinned RX bytes=161480704\r\n"
        mapped = "linux: Telegram mapped private root sdk=0 network=offline elapsed_ms=30\r\n"
        log = "verified\r\n" + row + mapped + "frame"
        self.assertEqual(read(log, 8, log.index("frame")), 161480704)
        self.assertIsNone(read(mapped, 0, len(mapped)))
        for bad in (log + row, row + "verified\n" + mapped, "verified\n" + mapped + row,
                    log.replace(mapped, ""), log.replace("161480704", "0"),
                    log.replace("161480704", "1"), log.replace("161480704", "0161480704"),
                    log.replace("161480704", "419430400"), log.replace("bytes", "wrong")):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                read(bad, 8, len(bad))

    def shared_fixture(self, enabled, visible):
        report = self.quad_fixture(False, visible)
        report["cpus"] = 2
        guest = report["guest_timings"]
        guest.update(online_cpus=2, mount_ms=4 if enabled else 6)
        guest["phases_ms"].update(to_volume=3, verify_and_mount=1 if enabled else 3)
        proof = dict(workers=1, blocks=1354, main=677, offloaded=677, during_read=375)
        guest["verification"] = proof
        if enabled:
            proof.update(during_read=1353, main_during_read=676)
        else:
            for row in (report["launch_medium"], guest):
                row["ahci"].update(commands=1354, paired=0)
                row["body_us"].update(requests=1354, work_calls=1354, receive_calls=1354)
        return report

    def paired_fork_fixture(self, enabled, visible=20):
        report = self.shared_fixture(True, visible)
        guest = report["guest_timings"]
        guest["vectors"] = dict(avx=False, avx2=False, xcr0=0)
        guest["phases_ms"]["open_process"] = 0
        guest["batch_limit"] = guest["stop"]["batch_limit"] = 128
        guest["submission_ns"] = dict(to_surface=6000000, wait_scene=500, scene=100, total=6000600)
        host = report["host_timings_ms"]
        host.update(launch_to_input_down=host["launch_to_stable_controls"],
                    launch_to_input_up=host["launch_to_input_repaint"] - 1)
        report["first_click"] = pair.input_observations(host, False)
        if enabled:
            guest["private_fork"] = self.private_fixture(True)["guest_timings"]["private_fork"]
        return report

    def test_private_paired_keeps_two_cpus_and_full_ahci_verification_in_all_four_boots(self):
        for i, (name, path) in enumerate(self.paths.items()):
            path.write_text(json.dumps(self.paired_fork_fixture(name in pair.ENABLED, 24 + i)))
        result = self.cli("--private-paired")
        self.assertEqual((result["comparison"], result["cpus"]), ("private_paired", 2))
        self.assertEqual(result["launch_medium"]["ahci"]["bytes"], 354918400)
        for key in ("mean_enabled", "mean_baseline"):
            row = result[key]
            self.assertEqual((row["guest_ahci_commands"], row["guest_ahci_paired"]), (678, 676))
            self.assertEqual((row["guest_checked_inline"], row["guest_checked_helper"]), (676, 677))
        self.assertEqual(result["mean_baseline"]["guest_fork_deferred_pages"], 0)
        self.assertEqual(result["mean_enabled"]["guest_fork_deferred_pages"], 95474)
        self.assertEqual(result["mean_enabled"]["guest_fork_user_copy_pages"], 39)
        self.assertEqual(result["mean_enabled"]["guest_fork_kernel_copy_pages"], 2)
        self.assertEqual(result["mean_enabled"]["guest_fork_copied_bytes"], 41 * 4096)
        for other in ("parallel", "private_fork", "shared_read", "pinned_rx", "batch_turn"):
            with self.subTest(other=other), self.assertRaisesRegex(ValueError, "select one"):
                pair.compare(self.root, private_paired=True, **{other: True})
        control = self.paths["baseline2"]
        for field, value in (("serial_mode", "kvm-out"),
                             ("vectors", dict(avx=True, avx2=True, xcr0=7))):
            report = self.paired_fork_fixture(False, 26)
            report["guest_timings"][field] = value
            control.write_text(json.dumps(report))
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "baseline2"):
                pair.compare(self.root, private_paired=True)

    def test_private_paired_rejects_other_io_workers_and_cpu_modes(self):
        for enabled in (False, True):
            for bad in (self.paired_fork_fixture(not enabled), self.private_fixture(enabled)):
                with self.assertRaises(ValueError):
                    pair.sample(bad, enabled, private_paired=True)
            for change in (
                lambda r, g: r.update(cpus=1),
                lambda r, g: g.update(online_cpus=1),
                lambda r, g: g.update(dma_verified_blocks=1353),
                lambda r, g: g.update(parallel={}),
                lambda r, g: g.update(pinned_rx_bytes=77 * (2 << 20)),
                lambda r, g: g.update(batch_turns=1),
                lambda r, g: g["stop"].update(batch_limit=256),
                lambda r, g: g["verification"].update(workers=2),
                lambda r, g: g["verification"].update(main=678),
                lambda r, g: g["verification"].update(main_during_read=0),
                lambda r, g: g["verification"].update(during_read=1354),
                lambda r, g: g["verification"].update(during_read=676),
                lambda r, g: g["verification"].update(main_during_read=675),
                lambda r, g: g["ahci"].update(bytes=354918399),
                lambda r, g: r["launch_medium"]["ahci"].update(paired=675),
                lambda r, g: g["body_us"].update(work_calls=677),
                lambda r, g: g["phases_ms"].update(open_process=1),
            ):
                report = self.paired_fork_fixture(enabled)
                change(report, report["guest_timings"])
                with self.subTest(change=change), self.assertRaises(ValueError):
                    pair.sample(report, enabled, private_paired=True)
            # A self-consistent single-read control belongs only to shared-read.
            report = self.paired_fork_fixture(enabled)
            for row in (report["launch_medium"], report["guest_timings"]):
                row["ahci"].update(commands=1354, paired=0)
                row["body_us"].update(requests=1354, work_calls=1354, receive_calls=1354)
            with self.assertRaisesRegex(ValueError, "shared reads"):
                pair.sample(report, enabled, private_paired=True)

    def test_private_paired_requires_both_fork_writers_and_a_completed_interaction(self):
        for change in (
            lambda r, g: g["private_fork"].update(pages=1),
            lambda r, g: g["private_fork"].update(user_copy=True),
            lambda r, g: g["private_fork"].update(kernel_copy=0, kernel_promote=0),
            lambda r, g: g["private_fork"].update(user_copy=0, user_promote=0),
            lambda r, g: g["stop"].update(private_fork=g["private_fork"]),
            lambda r, g: g["submission_ns"].update(total=1),
            lambda r, g: g["stop"].update(releases=3),
            lambda r, g: g["stop"].update(protocol_errors=1),
            lambda r, g: r.update(telegram_settings_closed=False),
            lambda r, g: r["first_click"].update(mode="short"),
            lambda r, g: r["host_timings_ms"].update(release_to_login=0),
        ):
            report = self.paired_fork_fixture(True)
            change(report, report["guest_timings"])
            with self.subTest(change=change), self.assertRaises(ValueError):
                pair.sample(report, True, private_paired=True)

    def test_shared_read_uses_both_processors_and_reports_the_unverified_suffix(self):
        for i, (name, path) in enumerate(self.paths.items()):
            path.write_text(json.dumps(self.shared_fixture(name in pair.ENABLED, 20 + i)))
        report = self.cli("--shared-read")
        self.assertEqual((report["comparison"], report["cpus"]), ("ahci_shared_read", 2))
        self.assertEqual(report["mean_baseline"]["guest_ahci_commands"], 1354)
        self.assertEqual(report["mean_enabled"]["guest_checked_inline"], 676)
        self.assertEqual(report["mean_enabled"]["guest_checked_helper"], 677)
        self.assertEqual(report["mean_enabled"]["guest_checked_after_read"], 1)
        delta = report["mean_enabled_minus_baseline"]
        self.assertEqual((delta["guest_ahci_commands"], delta["guest_mount_ms"]), (-676, -2))
        self.assertNotIn("ahci", report["launch_medium"])
        with self.assertRaisesRegex(ValueError, "one comparison"):
            pair.compare(self.root, shared_read=True, parallel=True)

    def test_shared_read_rejects_fallback_missing_helper_and_inconsistent_prefix(self):
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.shared_fixture(not enabled, 20), enabled, shared_read=True)
        for change in [
                lambda g, p: g.update(online_cpus=1),
                lambda g, p: g.update(parallel={}),
                lambda g, p: g.update(dma_verified_blocks=676),
                lambda g, p: g.update(mount_ms=3),
                lambda g, p: p.update(workers=2),
                lambda g, p: p.update(during_read=676),
                lambda g, p: p.update(main_during_read=True),
                lambda g, p: p.update(main_during_read=675),
                lambda g, p: p.update(main_during_read=677),
                lambda g, p: p.update(blocks=1353),
                lambda g, p: p.update(offloaded=676)]:
            report = self.shared_fixture(True, 20)
            guest = report["guest_timings"]
            change(guest, guest["verification"])
            with self.assertRaises(ValueError):
                pair.sample(report, True, shared_read=True)

    def test_quad_comparison_isolates_ahci_and_counts_intervals(self):
        for i, (name, path) in enumerate(self.paths.items()):
            path.write_text(json.dumps(self.quad_fixture(name in pair.ENABLED, 20 + i)))
        report = self.cli("--quad")
        self.assertEqual(report["comparison"], "ahci_quad")
        self.assertEqual(report["mean_enabled"]["guest_ahci_quads"], 338)
        self.assertEqual(report["mean_baseline"]["guest_ahci_paired"], 676)
        delta = report["mean_enabled_minus_baseline"]
        self.assertEqual(delta["guest_body_elapsed_us"], -338)
        self.assertEqual(delta["guest_body_between_us"], -338)
        self.assertEqual(delta["host_launch_to_visible_ms"], 0)
        self.assertNotIn("ahci", report["launch_medium"])
        self.assertEqual(report["launch_medium"]["read_bytes"], 355050496)

    def test_quad_rejects_fallback_and_incomplete_or_conflicting_timing_data(self):
        for enabled in (True, False):
            with self.assertRaises(ValueError):
                pair.sample(self.quad_fixture(not enabled, 13), enabled, quad=True)
        for mode in ("missing", "mismatch", "single", "count", "between", "overlap", "bad_type"):
            r = self.quad_fixture(True, 13)
            for row in (r["launch_medium"], r["guest_timings"]):
                if mode == "missing":
                    del row["body_us"]
                elif mode == "mismatch":
                    if row is r["launch_medium"]:
                        row["body_us"]["requests"] -= 1
                elif mode == "single":
                    row["ahci"].update(commands=1354, paired=0, quads=0)
                else:
                    key = dict(count="receive_calls", between="between", overlap="work", bad_type="requests")[mode]
                    row["body_us"][key] = True if mode == "bad_type" else 111
            with self.subTest(mode=mode), self.assertRaises(ValueError):
                pair.sample(r, True, quad=True)

    def test_quad_transfer_requires_the_exact_command_breakdown_in_both_reports(self):
        report = fixture(14, 5)
        medium, guest = report["launch_medium"], report["guest_timings"]
        for row in (medium, guest):
            row["ahci"].update(commands=340, paired=0, quads=338)
        self.assertEqual(pair.transfer(medium, guest)["ahci"]["quads"], 338)
        guest["ahci"].update(commands=678, paired=676, quads=0)
        with self.assertRaisesRegex(ValueError, "conflicting AHCI"):
            pair.transfer(medium, guest)
        for quads in (0, True, 337, 339):
            for row in (medium, guest):
                row["ahci"].update(commands=340, paired=0, quads=quads)
            with self.subTest(quads=quads), self.assertRaises(ValueError):
                pair.transfer(medium, guest)

    def test_requires_matching_geometry_even_if_both_counters_agree(self):
        report = fixture(14, 5)
        for row in (report["launch_medium"], report["guest_timings"]):
            row["ahci"].update(commands=1354, paired=0)
        self.paths["repeat"].write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "geometry"):
            pair.compare(self.root)
        for row in (report["launch_medium"], report["guest_timings"]):
            del row["ahci"]
        self.paths["repeat"].write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "geometry"):
            pair.compare(self.root)


if __name__ == "__main__":
    unittest.main()
