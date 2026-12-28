"""Synthetic cold-launch reports. No QEMU instance or Telegram installation needed."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import telegram_pair as pair
else:
    import telegram_pair as pair


def fixture(visible, leader):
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
    cfg = dict(enter_us=1200, worker_wait_us=dict(queued=200),
               main_with_ready_peer_us=300, timers=15)
    stop = dict(leader_turns=leader, frames=7, releases=4, timers=24, elapsed_ms=40,
                enosys=0, protocol_errors=0)
    guest = dict(admission_ns=dict(request=12345), leader_turns=leader, timers=20, frames=1,
                 first_frame_ms=12, phases_ms=dict(run_until_frame=8),
                 native_launch_us=dict(turns=3),
                 runtime_us=dict(by_wayland=dict(configure=cfg)), stop=stop, ahci=ahci,
                 enosys=0, protocol_errors=0)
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

    def test_cli_reports_both_means_and_signed_deltas_even_for_slowdowns(self):
        line = subprocess.check_output([sys.executable, "-B", pair.__file__, self.root], text=True)
        self.assertEqual(len(line.splitlines()), 1)
        prefix, payload = line.split(" ", 1)
        self.assertEqual(prefix, "TELEGRAM_PAIR_JSON")
        result = json.loads(payload)
        self.assertEqual(tuple(result["runs"]), pair.BOOTS)
        self.assertEqual(result["mean_enabled"]["guest_leader_turns"], 4)
        self.assertEqual(result["mean_baseline"]["guest_leader_turns"], 0)
        self.assertEqual(result["runs"]["repeat"]["guest_admission_ns"], 12345)
        self.assertEqual(result["runs"]["measure"]["guest_configure_worker_wait_queued_us"], 200)
        delta = result["mean_enabled_minus_baseline"]
        self.assertEqual(delta["host_launch_to_visible_ms"], 1.5625)
        self.assertEqual(delta["guest_run_until_frame_ms"], 0)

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
