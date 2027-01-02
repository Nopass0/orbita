"""Check cold matched Ethernet evidence without launching QEMU or a network client."""
from argparse import Namespace
from copy import deepcopy
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import tomllib
import unittest
from unittest.mock import Mock, patch

import desktop_tcp_pairs as series
import desktop_usb_pairs as cases
import frame_timing as ft


CLIENT, BUILD = series.CLIENT, series.BUILD


class Pairs(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        end = 7 + (CLIENT["SYSTEM"][0] - 1) // 4096
        self.layout = dict(first_data_lba=3872, sectors_per_cluster=8, archive=[7, end],
                           program=[end + 1, end + 1 + (CLIENT["PROGRAM"][0] - 1) // 4096])
        paths = {name: self.root / name for name in series.POLICIES}
        for key, path in paths.items():
            path.write_text(key)
        self.hashes = series.images(paths)
        self.report = self.record("first-pair", "pair", True)

    def record(self, sample, policy, online, diff=0):
        def run(pid, allowed):
            peer = dict(connected=2, received_bytes=120, action_to_first_syn_ns=200,
                        action_to_first_payload_ns=250) if allowed else None
            action = 500 + diff if allowed else 400
            row = dict(pid=pid, network=allowed, tcp=peer,
                       read_bytes=(450 if allowed else 150) << 20,
                       read_operations=10000 if policy == "release" else 8000,
                       action="allow_once" if allowed else "double_click",
                       host_observed_ns=dict(action_to_welcome=action, start_release_to_form=100))
            ft.add(row, dict(action_to_welcome=ft.bounds(0, ft.Sample(10, 30), ft.Sample(50, action)),
                             start_release_to_form=ft.bounds(0, None, ft.Sample(90, 100))))
            return row

        runs = [run(2, online)] + ([run(4, False)] if online else [])
        return dict(sample=sample, efi_sha256=self.hashes[policy], common_fat=deepcopy(self.layout),
                    program=CLIENT["MAIN"], sha256=CLIENT["PROGRAM"][1], topology=cases.topology(1),
                    device_writes=0, external_forwarding=False, peer="isolated Ethernet",
                    network_approvals=int(online), cancelled=int(not online), runs=runs)

    def test_three_pairs_keep_signed_changes_both_reopens_and_both_cancellations(self):
        samples = list(series.schedule())
        self.assertEqual([s for s, _, _ in samples], [
            "cancel-release", "cancel-pair", "first-release", "first-pair", "second-pair",
            "second-release", "third-release", "third-pair"])
        for (sample, policy, online), diff in zip(samples, [0, 0, 30, -15, -10, 10, 0, 11], strict=True):
            directory = self.root / sample
            directory.mkdir()
            (directory / "results.json").write_text(json.dumps(self.record(sample, policy, online, diff)))
        summary = series.summary(self.root, self.hashes)
        self.assertEqual([r["action_to_welcome"] for r in summary["paired_change"]], [-45, -20, 11])
        self.assertEqual(summary["paired_median"]["action_to_welcome"], -20)
        self.assertEqual(summary["paired_median"]["read_operations"], -2000)
        self.assertEqual(summary["policy_median"]["pair"]["action_to_welcome"], 490)
        self.assertEqual(len(summary["samples"]), 6)
        path = self.root / "first-pair/results.json"
        for name in ("program", "archive"):
            self.report["common_fat"][name] = [n + 1 for n in self.layout[name]]
        path.write_text(json.dumps(self.report))
        with self.assertRaises(ValueError):
            series.summary(self.root, self.hashes)

    def test_window_intervals_checked_before_independent_pair_medians(self):
        for sample, policy, online in series.schedule():
            directory = self.root / sample
            directory.mkdir()
            report = self.record(sample, policy, online)
            for i, row in enumerate(report["runs"]):
                delta = (16 - i) if policy == "pair" else 20
                row["guest_window_ms"] = dict(prepare_to_load=3, load_to_window=delta,
                                              prepare_to_window=3+delta)
            (directory / "results.json").write_text(json.dumps(report))
        changes = series.summary(self.root, self.hashes)["paired_median"]
        self.assertEqual(changes["guest_load_to_window_ms"], -4)
        self.assertEqual(changes["guest_prepare_to_load_ms"], 0)
        self.assertEqual(changes["reopen_guest_prepare_to_window_ms"], -5)
        for key, bad in [("cancel-pair", None), ("first-release", {"load_to_window": False}),
                         ("third-pair", {"unknown": 0}), ("second-pair", {"prepare_to_window": 91}),
                         ("third-release", {"prepare_to_load": -1, "load_to_window": 24})]:
            path = self.root / key / "results.json"
            original = path.read_text()
            report = json.loads(original)
            row = report["runs"][-1]
            if bad is None:
                del row["guest_window_ms"]
            else:
                row["guest_window_ms"].update(bad)
            path.write_text(json.dumps(report))
            with self.subTest(sample=key, bad=bad), self.assertRaises(ValueError):
                series.summary(self.root, self.hashes)
            path.write_text(original)

    def test_hold_measures_both_starts_and_rechecks_ownership(self):
        policies = series.RETENTION
        paths = {p: self.root / p for p in policies}
        paths["hold"].write_text("hold")
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            report = self.record(sample, policy, online)
            if online and policy == "hold":
                report["runs"][1].update(read_bytes=100 << 20, read_operations=7000)
            (directory / "results.json").write_text(json.dumps(report))
        stats = series.summary(self.root, self.hashes, policies)
        self.assertEqual((stats["control"], stats["variant"]), policies)
        self.assertEqual(stats["paired_median"]["read_bytes"], 0)
        self.assertEqual(stats["paired_median"]["reopen_read_bytes"], -(50 << 20))
        self.assertEqual(stats["paired_median"]["reopen_read_operations"], -1000)
        self.assertEqual(stats["policy_median"]["hold"]["reopen_action_to_welcome"], 400)
        self.assertEqual(stats["policy_median"]["pair"]["reopen_start_release_to_form"], 100)
        path = self.root / "second-hold/results.json"
        report = json.loads(path.read_text())
        report["runs"][1]["pid"] = report["runs"][0]["pid"]
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "new owner"):
            series.summary(self.root, self.hashes, policies)

    def test_closed_owner_page_counts_and_version_scoped_reopen(self):
        policies = series.RETAIN
        paths = {p: self.root / p for p in policies}
        for policy, path in paths.items():
            path.write_text(policy)
        self.hashes = series.images(paths, policies)
        raw = "usb-pages: pid=2 batches=3 bytes=8192 read_us=8 digest_us=15"
        self.assertIsNone(series.tcp.page_row("unrelated", 2))
        for invalid in (raw + "\n" + raw, raw + " /tmp", raw.replace("8192", "-1"),
                        raw.replace("pid=2", "pid=27"), raw.replace("read_us=8", "read_us=08")):
            with self.assertRaisesRegex(ValueError, "measurement"):
                series.tcp.page_row(invalid, 2)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            record = self.record(sample, policy, online)
            record["verification"] = "on_read"
            for i, run in enumerate(record["runs"]):
                run["page_meter"] = series.tcp.page_row(raw.replace("pid=2", f"pid={run['pid']}"), run["pid"])
                if i and policy == "retain":
                    run["page_meter"] = dict.fromkeys(series.tcp.PAGE_FIELDS, 0)
            (directory / "results.json").write_text(json.dumps(record))
        result = series.summary(self.root, self.hashes, policies)
        self.assertEqual(result["paired_median"]["page_bytes"], 0)
        self.assertEqual(result["paired_median"]["reopen_page_digest_us"], -15)
        self.assertEqual(result["paired_median"]["reopen_page_bytes"], -8192)
        missing = self.root / "first-retain/results.json"
        record = json.loads(missing.read_text())
        for bad in (None, dict.fromkeys(series.tcp.PAGE_FIELDS, 0),
                    dict(batches=True, bytes=10, read_us=1, digest_us=1),
                    dict(batches=1, bytes=131073, read_us=1, digest_us=1),
                    dict(batches=1, bytes=2048, read_us=2, digest_us=1, path=5)):
            record["runs"][0]["page_meter"] = bad
            missing.write_text(json.dumps(record))
            with self.assertRaisesRegex(ValueError, "measurement"):
                series.summary(self.root, self.hashes, policies)

    def test_retention_measurements_are_closed_and_balance_across_owners(self):
        raw = "usb-held: pid=2 hit=0 stored=8192 refused=0 pressure=0 expired=0"
        self.assertIsNone(series.tcp.retained_row("unrelated", 2))
        for invalid in (raw + "\n" + raw, raw + " /tmp", raw.replace("8192", "-1"),
                        raw.replace("pid=2", "pid=27"), raw.replace("hit=0", "hit=00")):
            with self.assertRaisesRegex(ValueError, "measurement"):
                series.tcp.retained_row(invalid, 2)

        policies = series.RETAIN
        paths = {p: self.root / p for p in policies}
        for policy, path in paths.items():
            path.write_text(policy)
        self.hashes = series.images(paths, policies)
        cold = series.tcp.retained_row(raw, 2)
        empty = dict.fromkeys(series.tcp.HELD_FIELDS, 0)
        warm = dict(empty, hit=4096, refused=4096, expired=4096, pressure=4096)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            record = self.record(sample, policy, online)
            record["verification"] = "on_read"
            for i, run in enumerate(record["runs"]):
                run["page_meter"] = dict(batches=1, bytes=8192, read_us=8, digest_us=15)
                run["retention"] = (warm if i else cold) if policy == "retain" else empty
            (directory / "results.json").write_text(json.dumps(record))
        result = series.summary(self.root, self.hashes, policies)
        medians = result["paired_median"]
        self.assertEqual(medians["held_resident"], 8192)
        self.assertEqual(medians["reopen_held_resident"], 0)
        for key, value in warm.items():
            self.assertEqual(medians["reopen_held_" + key], value)
        path = self.root / "first-retain/results.json"
        report = json.loads(path.read_text())
        row = report["runs"][1]
        for bad in (None, dict(warm, stored=True), dict(warm, path=0), dict(warm, hit=1 << 63),
                    dict(warm, expired=4097), dict(warm, stored=(128 << 20) + 1)):
            row["retention"] = bad
            path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "retention measurement"):
                series.summary(self.root, self.hashes, policies)
        del row["retention"]
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "missing retention measurement"):
            series.summary(self.root, self.hashes, policies)
        with self.assertRaisesRegex(ValueError, "retention measurement"):
            series.retained_counters({"retention": cold}, "pages", 0)

    def test_dispatch_compares_fresh_page_checks_without_retention(self):
        policies = series.DISPATCH
        paths = {p: self.root / p for p in policies}
        for policy, path in paths.items():
            path.write_text(policy)
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            record = self.record(sample, policy, online)
            record["verification"] = "on_read"
            for run in record["runs"]:
                run["page_meter"] = dict(batches=1, bytes=8192, read_us=8,
                                         digest_us=15 if policy == "pages" else 9)
                run["retention"] = dict.fromkeys(series.tcp.HELD_FIELDS, 0)
            (directory / "results.json").write_text(json.dumps(record))
        result = series.summary(self.root, self.hashes, policies)
        self.assertEqual(result["paired_median"]["page_digest_us"], -6)
        self.assertEqual(result["paired_median"]["reopen_page_digest_us"], -6)
        path = self.root / "third-dispatch/results.json"
        report = json.loads(path.read_text())
        for key, value in (("page_meter", dict.fromkeys(series.tcp.PAGE_FIELDS, 0)),
                           ("retention", dict(report["runs"][1]["retention"], hit=4096))):
            altered = deepcopy(report)
            altered["runs"][1][key] = value
            path.write_text(json.dumps(altered))
            with self.assertRaisesRegex(ValueError, "measurement"):
                series.summary(self.root, self.hashes, policies)

    def test_cpu_admission_uses_two_cores_and_full_verification_in_every_boot(self):
        self.check_full_smp(series.CPU_SMP)

    def test_quad_scan_keeps_the_same_full_digest_and_topology(self):
        self.check_full_smp(series.QUAD_SMP)

    def test_cpu_admission_on_release_uses_two_cores_and_the_same_full_digest(self):
        self.check_full_smp(series.QUAD_CPU)

    def test_cache_does_not_change_full_admission_or_offline_reopen(self):
        self.check_full_smp(series.CACHE)

    def test_wide_keeps_the_same_devices_and_the_full_file_check(self):
        self.check_full_smp(series.WIDE)

    def test_burst_requires_each_profile_including_declined_and_reopened_processes(self):
        self.check_cache_control(series.BURST)
        result = series.summary(self.root, self.hashes, series.BURST, scsi=True)
        self.assertEqual(result["paired_median"]["client_recheck_us"], 0)
        self.assertEqual(result["policy_median"]["burst"]["reopen_client_submitted_us"], 11)
        for name, index in (("cancel-cache", 0), ("first-burst", 0), ("second-cache", 1)):
            path = self.root / name / "results.json"
            saved = path.read_text()
            report = json.loads(saved)
            start = report["runs"][index]["guest_start"]
            for key in ("pid", "accepted_us", "system_bytes", "kind"):
                start[key] += 1
                path.write_text(json.dumps(report))
                with self.assertRaises(ValueError):
                    series.summary(self.root, self.hashes, series.BURST, scsi=True)
                start[key] -= 1
            del report["runs"][index]["guest_start"]
            path.write_text(json.dumps(report))
            with self.assertRaises(ValueError):
                series.summary(self.root, self.hashes, series.BURST, scsi=True)
            path.write_text(saved)

    @staticmethod
    def add_work(row):
        work = series.tcp.work
        activity = dict.fromkeys(work.NUMERIC, 0)
        activity.update(pid=row["pid"], dispatch_us=1, reads=1, bytes=4096, commands=1,
                        sectors=8, wait_ns=900, samples=dict.fromkeys(work.GROUPS, 0),
                        top=[[9, 1]] + [[0, 0]] * 7)
        row["guest_work"] = activity

    def test_activity_is_complete_per_process_and_file_wait_stays_nested(self):
        self.check_cache_control(series.BURST)

        def summary():
            return series.summary(self.root, self.hashes, series.BURST, scsi=True, activity=True)

        with self.assertRaises(ValueError):
            summary()
        for name, _, _ in series.schedule(series.BURST):
            path = self.root / name / "results.json"
            report = json.loads(path.read_text())
            for row in report["runs"]:
                self.add_work(row)
            path.write_text(json.dumps(report))
        stats = summary()
        self.assertEqual(stats["paired_median"]["work_dispatch_us"], 0)
        median = stats["policy_median"]["burst"]
        self.assertEqual(median["reopen_work_wait_ns"], 900)
        self.assertEqual(median["work_unattributed_us"], 0)
        self.assertEqual(median["reopen_work_bytes"], 4096)
        for name, index in (("cancel-cache", 0), ("second-burst", 0), ("first-cache", 1)):
            path = self.root / name / "results.json"
            saved = path.read_text()
            for key, bad in (("pid", 9001), ("timer_us", 1), ("wait_ns", 4001), ("extra", 99)):
                report = json.loads(saved)
                report["runs"][index]["guest_work"][key] = bad
                path.write_text(json.dumps(report))
                with self.assertRaises(ValueError):
                    summary()
            path.write_text(saved)

    def test_overlapping_quads_retain_the_full_scan_and_verify_both_start_profiles(self):
        self.check_cache_control(series.QUAD_WORK)
        stats = series.summary(self.root, self.hashes, series.QUAD_WORK, scsi=True)
        self.assertEqual(stats["paired_median"]["client_recheck_us"], 0)
        self.assertEqual(stats["policy_median"]["quadwork"]["reopen_client_submitted_us"], 11)
        for name, index in (("cancel-quadwork", 0), ("third-cache", 0), ("first-quadwork", 1)):
            path = self.root / name / "results.json"
            saved = path.read_text()
            report = json.loads(saved)
            del report["runs"][index]["guest_start"]
            path.write_text(json.dumps(report))
            with self.assertRaises(ValueError):
                series.summary(self.root, self.hashes, series.QUAD_WORK, scsi=True)
            path.write_text(saved)

    def test_memory_only_widening_keeps_the_full_256k_program_scan_in_both_images(self):
        self.check_cache_control(series.MEMORY)

    def test_offline_reopen_rechecks_both_owners_after_the_same_256k_scan(self):
        self.check_cache_control(series.REOPEN)

    def test_duration_since_close_is_separate_from_the_reopen_action_on_both_sides(self):
        self.check_cache_control(series.REOPEN)

        def summary():
            return series.summary(self.root, self.hashes, series.REOPEN, scsi=True, prompt=True)

        with self.assertRaises(ValueError):
            summary()
        for name, policy, online in series.schedule(series.REOPEN):
            if not online:
                continue
            path = self.root / name / "results.json"
            data = json.loads(path.read_text())
            data["runs"][1]["close_to_action_ns"] = 200 if policy == "cache" else 100
            path.write_text(json.dumps(data))
        stats = summary()
        self.assertEqual(stats["paired_median"]["close_to_action_ns"], -100)
        self.assertEqual(stats["paired_median"]["reopen_action_to_welcome"], 0)
        path = self.root / "third-cache" / "results.json"
        data = json.loads(path.read_text())
        for bad in (False, -1, 0, 2**64, 1.2):
            data["runs"][1]["close_to_action_ns"] = bad
            path.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                summary()
        data["runs"][1]["close_to_action_ns"] = 200
        data["runs"][0]["close_to_action_ns"] = 200
        path.write_text(json.dumps(data))
        with self.assertRaises(ValueError):
            summary()

    def test_retained_slices_require_a_corresponding_offer_and_allow_eviction(self):
        self.check_cache_control(series.SLICES)
        self.assertIn(series.SLICES, series.PROMPT)

        def measure():
            return series.summary(self.root, self.hashes, series.SLICES, scsi=True)

        result = measure()
        self.assertEqual(result["paired_median"]["retained_bytes"], (256 << 10) - (2 << 20))
        self.assertEqual(result["policy_median"]["slices"]["reused_bytes"], 256 << 10)
        path = self.root / "second-slices" / "results.json"
        original = json.loads(path.read_text())
        for index, update in [(0, dict(network=0)), (0, dict(bound=0)), (1, dict(bytes=1)),
                              (1, dict(bytes=129 << 20)), (1, dict(bound=True)),
                              (1, dict(matched=0)), (1, dict(free_mib=191))]:
            changed = deepcopy(original)
            changed["runs"][index]["program_cache"].update(update)
            path.write_text(json.dumps(changed))
            with self.assertRaisesRegex(ValueError, "cache"):
                measure()
        original["runs"][1]["program_cache"].update(bytes=0, matched=0, bound=0)
        path.write_text(json.dumps(original))
        self.assertEqual(measure()["samples"]["second-slices"]["reused_bytes"], 0)

    def test_recent_requires_cold_256k_reads_and_fresh_reopen_times_in_both_kernels(self):
        self.check_cache_control(series.RECENT)
        self.assertIn(series.RECENT, series.PROMPT)
        for name, policy, online in series.schedule(series.RECENT):
            if online:
                path = self.root / name / "results.json"
                report = json.loads(path.read_text())
                report["runs"][1]["close_to_action_ns"] = 101 if policy == "recent" else 114
                path.write_text(json.dumps(report))

        def measure():
            return series.summary(self.root, self.hashes, series.RECENT, prompt=True, scsi=True)
        result = measure()
        self.assertEqual(result["paired_median"]["close_to_action_ns"], -13)
        for name in ("first-cache", "second-recent"):
            path = self.root / name / "results.json"
            saved = path.read_text()
            report = json.loads(saved)
            del report["runs"][1]["close_to_action_ns"]
            path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "interval"):
                measure()
            path.write_text(saved)

    def test_progress_comparison_requires_cache_and_256k_in_both_images(self):
        self.check_cache_control(series.PROGRESS)

    def test_worker_comparison_requires_full_identity_and_256k_on_both_images(self):
        self.check_cache_control(series.BALANCE)

    def test_archive_comparison_keeps_both_program_scans_and_requires_both_archive_widths(self):
        self.check_full_smp(series.ARCHIVE)
        paths = {}
        for sample, policy, online in series.schedule(series.ARCHIVE):
            if not online:
                continue
            path = paths[policy] = self.root / sample / "results.json"
            report = json.loads(path.read_text())
            count = 784 if policy == "cache" else 196
            report["runs"][0]["scsi"] = dict(
                commands=2408 + count, archive_commands=count, archive_bytes=CLIENT["SYSTEM"][0],
                program_64k=0, program_128k=0, program_256k=1408, program_512k=0,
                program_commands=1408, program_bytes=1408 << 18)
            path.write_text(json.dumps(report))

        def compare():
            return series.summary(self.root, self.hashes, series.ARCHIVE, scsi=True)

        median = compare()["paired_median"]
        self.assertEqual(median["scsi_archive_commands"], -588)
        self.assertEqual(median["scsi_program_256k"], 0)
        for path in paths.values():
            saved = path.read_text()
            for change in (dict(archive_bytes=0), dict(archive_commands=392),
                           dict(commands=3816, program_commands=2816, program_256k=0, program_128k=2816)):
                report = json.loads(saved)
                report["runs"][0]["scsi"].update(change)
                path.write_text(json.dumps(report))
                with self.assertRaises(ValueError):
                    compare()
            path.write_text(saved)

    def check_cache_control(self, policies):
        self.check_full_smp(policies)
        paths = {}
        for sample, policy, online in series.schedule(policies):
            if online:
                path = self.root / sample / "results.json"
                paths[policy] = path
                report = json.loads(path.read_text())
                report["runs"][0]["scsi"] = dict(
                    commands=3008, program_commands=1408, program_bytes=1408 << 18,
                    program_64k=0, program_128k=0, program_256k=1408)
                path.write_text(json.dumps(report))

        def compare():
            return series.summary(self.root, self.hashes, policies, scsi=True)

        result = compare()
        self.assertEqual((result["control"], result["variant"]), policies)
        self.assertEqual(result["paired_median"]["scsi_program_256k"], 0)
        for path in paths.values():
            saved = path.read_text()
            report = json.loads(saved)
            report["runs"][0]["scsi"].update(commands=4416, program_commands=2816,
                                              program_128k=2816, program_256k=0)
            path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "256 KiB"):
                compare()
            path.write_text(saved)

    def check_full_smp(self, policies):
        self.assertEqual(series.processor_count(policies), 2)
        self.assertFalse(set(policies) & series.PAGED)
        paths = {p: self.root / p for p in policies}
        paths[policies[0]].write_text(policies[0])
        paths[policies[1]].write_text(policies[1])
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            report = self.record(sample, policy, online)
            report["topology"] = cases.topology(2)
            if policies == series.SLICES:
                unit = 2 << 20 if policy == "recent" else 256 << 10
                for row in report["runs"]:
                    row["program_cache"] = dict(network=int(row["network"]), bytes=unit if online else 0,
                                                bound=int(online), matched=int(online), free_mib=590)
            if policies in (series.BURST, series.QUAD_WORK):
                for row in report["runs"]:
                    start = dict.fromkeys(series.tcp.profile.FIELDS, 1)
                    start.update(pid=row["pid"], system_bytes=CLIENT["SYSTEM"][0], transfer_us=0,
                                 accepted_us=10, submitted_us=11)
                    row["guest_start"] = start
            folder = self.root / sample
            folder.mkdir()
            (folder / "results.json").write_text(json.dumps(report))
        result = series.summary(self.root, self.hashes, policies)
        self.assertEqual(result["order"][:2], ["cancel-" + policy for policy in policies])
        self.assertEqual(result["paired_median"]["reopen_action_to_welcome"], 0)
        for sample in result["order"]:
            path = self.root / sample / "results.json"
            original = json.loads(path.read_text())
            for field in (dict(topology=cases.topology(1)), dict(verification="on_read")):
                with self.subTest(sample=sample, field=field):
                    path.write_text(json.dumps(original | field))
                    with self.assertRaises(ValueError):
                        series.summary(self.root, self.hashes, policies)
            if not sample.startswith("cancel-"):
                altered = deepcopy(original)
                altered["runs"][0]["read_bytes"] = 156124160
                path.write_text(json.dumps(altered))
                with self.assertRaisesRegex(ValueError, "verification"):
                    series.summary(self.root, self.hashes, policies)
            path.write_text(json.dumps(original))

    def test_verified_candidate_compares_to_shipping_efi_without_meters_or_retention(self):
        policies = series.VERIFIED
        paths = {p: self.root / p for p in policies}
        paths["verified"].write_text("verified")
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            report = self.record(sample, policy, online)
            directory = self.root / sample
            directory.mkdir()
            if policy == "verified":
                report["verification"] = "on_read"
                if online:
                    report["runs"][0]["read_bytes"] = 156124160
            (directory / "results.json").write_text(json.dumps(report))
        result = series.summary(self.root, self.hashes, policies)
        self.assertEqual(result["control"], "pair")
        self.assertEqual(result["variant"], "verified")
        self.assertIn("reopen_action_to_welcome", result["paired_median"])
        self.assertLess(result["paired_median"]["read_bytes"], 0)
        path = self.root / "second-verified/results.json"
        original = json.loads(path.read_text())
        for field in ("page_meter", "retention"):
            changed = deepcopy(original)
            changed["runs"][1][field] = {}
            path.write_text(json.dumps(changed))
            with self.assertRaisesRegex(ValueError, "measurement"):
                series.summary(self.root, self.hashes, policies)
        original["verification"] = "full"
        path.write_text(json.dumps(original))
        with self.assertRaisesRegex(ValueError, "identity"):
            series.summary(self.root, self.hashes, policies)

    def test_sealed_compares_two_cores_with_a_short_reopen_and_no_full_read(self):
        policies = series.SEALED
        paths = {p: self.root / p for p in policies}
        for name, path in paths.items():
            path.write_text(name)
        self.hashes = series.images(paths, policies)
        self.assertIn(policies, series.PROMPT)
        self.assertNotIn(policies, series.SCSI)
        self.assertEqual(series.processor_count(policies), 2)
        for sample, policy, online in series.schedule(policies):
            report = self.record(sample, policy, online)
            report["topology"] = cases.topology(2)
            if policy == "sealed":
                report["verification"] = "on_read"
                report["runs"][0]["read_bytes"] = 156124160
            else:
                for row in report["runs"]:
                    row["program_cache"] = dict(network=int(row["network"]), bytes=2 << 20 if online else 0,
                                                bound=int(online), matched=int(online), free_mib=590)
            if online:
                report["runs"][1]["close_to_action_ns"] = 420000000
            folder = self.root / sample
            folder.mkdir()
            (folder / "results.json").write_text(json.dumps(report))

        def result():
            return series.summary(self.root, self.hashes, policies, prompt=True)

        self.assertLess(result()["paired_median"]["read_bytes"], 0)
        self.assertEqual(result()["paired_median"]["reopen_read_bytes"], 0)
        with self.assertRaisesRegex(ValueError, "prompt"):
            series.summary(self.root, self.hashes, policies)
        for name in ("second-sealed", "first-recent"):
            path = self.root / name / "results.json"
            original = path.read_text()
            for change in ("cache", "timing", "read", "topology", "mode"):
                report = json.loads(original)
                first, second = report["runs"]
                if change == "cache":
                    first["program_cache"] = {}
                elif change == "timing":
                    del second["close_to_action_ns"]
                elif change == "read":
                    first["read_bytes"] = (450 if name.endswith("sealed") else 150) << 20
                elif change == "topology":
                    report["topology"] = cases.topology(1)
                else:
                    report["verification"] = "full" if name.endswith("sealed") else "on_read"
                path.write_text(json.dumps(report))
                with self.subTest(name=name, change=change), self.assertRaises(ValueError):
                    result()
            path.write_text(original)

    def test_volume_comparison_changes_system_commands_only(self):
        policies = series.VOLUME
        paths = {p: self.root / p for p in policies}
        for policy, path in paths.items():
            path.write_text(policy)
        self.hashes = series.images(paths, policies)
        self.assertEqual(series.processor_count(policies), 2)
        self.assertIn(policies, series.SCSI)
        self.assertIn(policies, series.PROMPT)
        self.assertTrue(set(policies).issubset(series.PAGED))
        for sample, policy, online in series.schedule(policies):
            report = self.record(sample, policy, online, -10 if policy == "volume" else 0)
            report["topology"] = cases.topology(2)
            report["verification"] = "on_read"
            plan = series.archive_plan(policies, policy)
            self.assertEqual(plan, (CLIENT["SYSTEM"][0], 128 if policy == "sealed" else 512))
            self.assertEqual(series.tcp.valid_paged_trace(sample, plan), online)
            self.assertFalse(series.tcp.valid_paged_trace(sample, (plan[0], 640 - plan[1])))
            self.assertFalse(series.tcp.valid_paged_trace(sample, None))
            if online:
                count = 784 if policy == "sealed" else 196
                first, second = report["runs"]
                first["read_bytes"] = CLIENT["SYSTEM"][0] + (100 << 20) + 8192
                first["scsi"] = dict(commands=count + 801, archive_commands=count,
                                     archive_bytes=CLIENT["SYSTEM"][0], program_64k=0,
                                     program_128k=800, program_256k=0, program_512k=0,
                                     program_commands=800, program_bytes=100 << 20)
                second["close_to_action_ns"] = 290000000
            for row in report["runs"]:
                start = dict.fromkeys(series.tcp.profile.FIELDS, 1)
                start.update(pid=row["pid"], system_bytes=CLIENT["SYSTEM"][0],
                             transfer_us=0, accepted_us=10, submitted_us=11)
                row["guest_start"] = start
                self.add_work(row)
            folder = self.root / sample
            folder.mkdir()
            (folder / "results.json").write_text(json.dumps(report))

        def compare():
            return series.summary(self.root, self.hashes, policies, scsi=True,
                                  stages=True, activity=True, prompt=True)

        with self.assertRaisesRegex(ValueError, "command traces"):
            series.summary(self.root, self.hashes, policies, prompt=True)
        median = compare()["paired_median"]
        self.assertEqual(median["scsi_archive_commands"], -588)
        self.assertEqual(median["scsi_program_bytes"], 0)
        self.assertEqual(median["client_active_us"], 0)
        self.assertEqual(median["reopen_work_dispatch_us"], 0)
        for policy in policies:
            path = self.root / ("second-" + policy) / "results.json"
            saved = path.read_text()
            for error in ("count", "scan", "wide-program", "wrong-owner"):
                report = json.loads(saved)
                first, second = report["runs"]
                commands = first["scsi"]
                if error == "count":
                    commands["archive_commands"] -= 1
                elif error == "scan":
                    first["read_bytes"] = sum(CLIENT[k][0] for k in ("SYSTEM", "PROGRAM"))
                elif error == "wide-program":
                    commands["program_256k"] = 1
                    commands["program_128k"] -= 2
                    commands["program_commands"] -= 1
                    commands["commands"] -= 1
                else:
                    second["scsi"] = commands
                path.write_text(json.dumps(report))
                with self.subTest(policy=policy, error=error), self.assertRaises(ValueError):
                    compare()
            path.write_text(saved)

    def test_shared_pins_use_two_paged_owners_without_a_program_scan(self):
        policies = series.SHARED
        paths = {p: self.root / p for p in policies}
        for name, path in paths.items():
            path.write_text(name)
        self.hashes = series.images(paths, policies)
        self.assertIn(policies, series.PROMPT)
        self.assertNotIn(policies, series.SCSI)
        self.assertEqual(series.processor_count(policies), 2)
        for sample, policy, online in series.schedule(policies):
            report = self.record(sample, policy, online, -10 if policy == "shared" else 0)
            report["topology"] = cases.topology(2)
            report["verification"] = "on_read"
            report["runs"][0]["read_bytes"] = 156124160
            if online:
                report["runs"][1]["close_to_action_ns"] = 290000000
            folder = self.root / sample
            folder.mkdir()
            (folder / "results.json").write_text(json.dumps(report))

        def result():
            return series.summary(self.root, self.hashes, policies, prompt=True)

        self.assertEqual(result()["paired_median"]["action_to_welcome"], -10)
        self.assertEqual(result()["paired_median"]["reopen_read_bytes"], 0)
        with self.assertRaisesRegex(ValueError, "prompt"):
            series.summary(self.root, self.hashes, policies)
        for policy in policies:
            path = self.root / ("second-" + policy) / "results.json"
            original = path.read_text()
            for case in ("cache", "scan", "mode", "permission"):
                report = json.loads(original)
                first, second = report["runs"]
                if case == "cache":
                    second["program_cache"] = {}
                elif case == "scan":
                    first["read_bytes"] = 450 << 20
                elif case == "mode":
                    report["verification"] = "full"
                else:
                    second["network"] = True
                path.write_text(json.dumps(report))
                with self.subTest(policy=policy, case=case), self.assertRaises(ValueError):
                    result()
            path.write_text(original)

        def measured():
            return series.summary(self.root, self.hashes, policies, stages=True, prompt=True)

        with self.assertRaisesRegex(ValueError, "stage timing"):
            measured()
        for sample, policy, online in series.schedule(policies):
            path = self.root / sample / "results.json"
            report = json.loads(path.read_text())
            for row in report["runs"]:
                start = dict.fromkeys(series.tcp.profile.FIELDS, 1)
                start.update(pid=row["pid"], system_bytes=CLIENT["SYSTEM"][0],
                             transfer_us=0, accepted_us=10, submitted_us=11)
                row["guest_start"] = start
            path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "stage timing"):
            result()
        medians = measured()["policy_median"]
        for policy in policies:
            for prefix in ("client_", "reopen_client_"):
                self.assertEqual(medians[policy][prefix + "submitted_us"], 11)
                self.assertEqual(medians[policy][prefix + "active_us"], 1)
        for sample, policy, online in series.schedule(policies):
            path = self.root / sample / "results.json"
            original = path.read_text()
            for idx in range(2 if online else 1):
                for field in ("pid", "active_us", "submitted_us"):
                    report = json.loads(original)
                    report["runs"][idx]["guest_start"][field] += 1
                    path.write_text(json.dumps(report))
                    with self.subTest(sample=sample, idx=idx, field=field), self.assertRaises(ValueError):
                        measured()
            path.write_text(original)

        def detailed():
            return series.summary(self.root, self.hashes, policies, stages=True,
                                  activity=True, prompt=True)

        with self.assertRaisesRegex(ValueError, "stage timing"):
            detailed()
        with self.assertRaisesRegex(ValueError, "activity"):
            series.summary(self.root, self.hashes, policies, activity=True, prompt=True)
        for sample, _, _ in series.schedule(policies):
            path = self.root / sample / "results.json"
            report = json.loads(path.read_text())
            for row in report["runs"]:
                self.add_work(row)
            path.write_text(json.dumps(report))
        for policy, median in detailed()["policy_median"].items():
            with self.subTest(policy=policy):
                self.assertEqual(median["work_dispatch_us"], 1)
                self.assertEqual(median["reopen_work_wait_ns"], 900)
                self.assertEqual(median["reopen_work_unattributed_us"], 0)
        with self.assertRaisesRegex(ValueError, "stage timing"):
            measured()
        for sample, _, online in series.schedule(policies):
            path = self.root / sample / "results.json"
            original = path.read_text()
            for index in range(2 if online else 1):
                for field in ("pid", "dispatch_us", "wait_ns", None):
                    report = json.loads(original)
                    row = report["runs"][index]
                    if field is None:
                        del row["guest_work"]
                    else:
                        row["guest_work"][field] += 10000
                    path.write_text(json.dumps(report))
                    with self.subTest(sample=sample, index=index, field=field), self.assertRaises(ValueError):
                        detailed()
            path.write_text(original)

    def test_page_identity_compares_both_the_cold_owner_and_the_reopen(self):
        policies = series.PAGES
        paths = {p: self.root / p for p in policies}
        paths["pages"].write_text("pages")
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            report = self.record(sample, policy, online)
            if policy == "pages":
                report["verification"] = "on_read"
            if online and policy == "pages":
                report["runs"][0].update(read_bytes=180 << 20, read_operations=2371)
            (directory / "results.json").write_text(json.dumps(report))
        result = series.summary(self.root, self.hashes, policies)
        self.assertEqual((result["control"], result["variant"]), policies)
        self.assertEqual(result["paired_median"]["read_bytes"], -(270 << 20))
        self.assertEqual(result["paired_median"]["reopen_read_bytes"], 0)
        self.assertEqual(result["order"][:2], ["cancel-pair", "cancel-pages"])
        path = self.root / "first-pages/results.json"
        report = json.loads(path.read_text())
        report.pop("verification")
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "identity"):
            series.summary(self.root, self.hashes, policies)
        report["verification"] = "on_read"
        report["runs"][0]["read_bytes"] = CLIENT["SYSTEM"][0]
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "verification"):
            series.summary(self.root, self.hashes, policies)

    def test_reuse_compares_only_the_first_scan_and_records_an_independent_reopen(self):
        policies = series.REUSE
        paths = {p: self.root / p for p in policies}
        paths["reuse"].write_text("reuse")
        self.hashes = series.images(paths, policies)
        for sample, policy, online in series.schedule(policies):
            directory = self.root / sample
            directory.mkdir()
            report = self.record(sample, policy, online)
            if online and policy == "reuse":
                report["runs"][0].update(read_bytes=426 << 20, read_operations=7700)
            (directory / "results.json").write_text(json.dumps(report))
        stats = series.summary(self.root, self.hashes, policies)
        self.assertEqual((stats["control"], stats["variant"]), policies)
        self.assertEqual(stats["paired_median"]["read_bytes"], -(24 << 20))
        self.assertEqual(stats["paired_median"]["read_operations"], -300)
        self.assertEqual(stats["paired_median"]["reopen_read_bytes"], 0)
        self.assertEqual(stats["paired_median"]["reopen_read_operations"], 0)
        path = self.root / "third-reuse/results.json"
        report = json.loads(path.read_text())
        report["runs"][1]["network"] = True
        path.write_text(json.dumps(report))
        with self.assertRaises(ValueError):
            series.summary(self.root, self.hashes, policies)

    def test_work_uses_the_pair_as_control_and_rejects_a_release_in_either_role(self):
        policies = series.OVERLAP
        paths = {p: self.root / p for p in policies}
        paths["work"].write_text("work")
        with self.assertRaises(ValueError):
            series.images(paths)
        with self.assertRaises(ValueError):
            list(series.schedule(("release", "work")))
        self.hashes = series.images(paths, policies)
        samples = list(series.schedule(policies))
        self.assertEqual([s for s, _, _ in samples], [
            "cancel-pair", "cancel-work", "first-pair", "first-work", "second-work",
            "second-pair", "third-pair", "third-work"])
        for sample, policy, online in samples:
            directory = self.root / sample
            directory.mkdir()
            diff = -7 if policy == "work" else 2
            (directory / "results.json").write_text(json.dumps(self.record(sample, policy, online, diff)))
        stats = series.summary(self.root, self.hashes, policies)
        self.assertEqual((stats["control"], stats["variant"]), ("pair", "work"))
        self.assertEqual(stats["paired_median"]["action_to_welcome"], -9)
        with self.assertRaises(ValueError):
            series.summary(self.root, self.hashes)
        with self.assertRaises(ValueError):
            series.summary(self.root, dict(pair=self.hashes["work"], work=self.hashes["pair"]), policies)
        bad = self.record("first-release", "pair", True)
        (self.root / "first-pair/results.json").write_text(json.dumps(bad))
        with self.assertRaises(ValueError):
            series.summary(self.root, self.hashes, policies)

    def test_cannot_compare_stale_identity_missing_frames_or_any_reused_permission(self):
        expected = self.hashes["pair"], "first-pair", True
        series.checked(self.report, *expected)
        for bad in [dict(device_writes=1), dict(external_forwarding=True), dict(peer="user"),
                    dict(sample="third-pair"), dict(sha256="c"*64), dict(efi_sha256="e"*64),
                    dict(network_approvals=0), dict(cancelled=1), dict(topology=cases.topology(2)),
                    dict(runs=self.report["runs"][:1])]:
            with self.subTest(keys=bad.keys()), self.assertRaises(ValueError):
                series.checked(self.report | bad, *expected)
        for wrong in [dict(action="double_click"), dict(tcp=None), dict(network=False),
                      dict(read_bytes=1024), dict(read_operations=0), dict(read_operations=1 << 20),
                      dict(read_bytes=(450 << 20) + 1), dict(host_frame_bounds=None)]:
            report = deepcopy(self.report)
            report["runs"][0].update(wrong)
            with self.subTest(bad=wrong), self.assertRaises(ValueError):
                series.checked(report, *expected)
        for wrong in [dict(action_to_first_syn_ns=251), dict(connected=0), dict(received_bytes=0)]:
            report = deepcopy(self.report)
            report["runs"][0]["tcp"].update(wrong)
            with self.subTest(bad=wrong), self.assertRaises(ValueError):
                series.checked(report, *expected)
        for wrong in [dict(pid=2), dict(tcp=self.report["runs"][0]["tcp"]),
                      dict(network=True), dict(action="allow_once"), dict(read_operations=-1)]:
            report = deepcopy(self.report)
            report["runs"][1].update(wrong)
            with self.subTest(bad=wrong), self.assertRaises(ValueError):
                series.checked(report, *expected)

    def test_disk_creation_pins_both_file_order_and_efi_without_external_forwarding(self):
        opts = Namespace(out=self.root, system="s", program="p")
        files = {BUILD["LOADER"]: dict(sha256="a"*64)}
        for key, source in (("LIBRARIES", "SYSTEM"), ("MAIN", "PROGRAM")):
            files[CLIENT[key]] = dict(zip(("bytes", "sha256"), CLIENT[source], strict=True))
        with patch.object(series.tcp, "run") as invoke, patch.object(series.tcp, "exercise") as exercise, \
                patch.dict(BUILD, build=Mock(return_value={"files": files})):
            series.boot(opts, "efi", "a"*64, "first-pair", True)
            args, scenario = invoke.call_args.args
            self.assertEqual(invoke.call_args.kwargs,
                             dict(cpus=1, memory_mib=3072, network=False, usb_boot=True, usb_tcp=True))
            with self.assertRaises(ValueError):
                scenario(1, 2, 3, 4, counters=5)
            files[BUILD["LOADER"]]["sha256"] = "b"*64
            with self.assertRaises(ValueError):
                args.pkg(1)
            files[BUILD["LOADER"]]["sha256"] = "a"*64
            args.pkg(1)
            self.assertEqual(BUILD["build"].call_args.kwargs["first"], (CLIENT["LIBRARIES"], CLIENT["MAIN"]))
            with self.assertRaises(ValueError):
                args.pkg(1)
            scenario(1, 2, 3, 4, counters=5)
            exercise.assert_called_once_with(1, 2, 3, 4, online=True, efi="a"*64, counters=5,
                                             sample="first-pair", paged=False, cpus=1)
            exercise.reset_mock()
            series.boot(opts, "efi", "a"*64, "cancel-cpu", False, cpus=2)
            args, scenario = invoke.call_args.args
            self.assertEqual(invoke.call_args.kwargs["cpus"], 2)
            args.pkg(1)
            scenario(1, 2, 3, 4, counters=5)
            exercise.assert_called_once_with(1, 2, 3, 4, online=False, efi="a"*64, counters=5,
                                             sample="cancel-cpu", paged=False, cpus=2)
            with self.assertRaises(ValueError):
                series.boot(opts, "efi", "a"*64, "cancel-cpu", False, cpus=True)

    def test_default_scan_preserves_the_same_revision_control_and_private_data(self):
        root = Path(__file__).resolve().parents[1]
        kernel = tomllib.loads((root / "crates/orbita-kernel/Cargo.toml").read_text())["features"]
        abi = tomllib.loads((root / "crates/orbita-linux-abi/Cargo.toml").read_text())["features"]
        flag = "desktop-tcp-pair"
        reference = "desktop-usb-tcp128"
        self.assertEqual(kernel["desktop-usb-scan"], ["desktop-usb-tcp256", "desktop-tcp-cache"])
        self.assertEqual(kernel["desktop-usb-release"], [
            "desktop-usb-scan", "desktop-tcp-slices", "desktop-usb-hold"])
        self.assertEqual(kernel["desktop-reopen-profile"], ["desktop-tcp-reopen"])
        self.assertEqual(kernel["desktop-usb-tcp256"], [reference, "desktop-tcp-quad"])
        self.assertIn(flag, kernel[reference])
        self.assertEqual(kernel[flag], ["desktop-r128", "orbita-linux-abi/source-tcp-pair"])
        self.assertEqual(abi["source-tcp-pair"], ["source-desktop-disk", "orbita-fs/protected-file-pair"])
        flow = (root / ".github/workflows/source-desktop.yml").read_text().split("      - name: ")
        shared = "if: startsWith(inputs.release_pair, 'files-tcp')"
        paired = "startsWith(inputs.release_pair, 'files-tcp-')"
        build, trial, convert, failed, save = [s for s in flow if shared in s or paired in s]
        self.assertIn(shared, build)
        self.assertIn("if: " + paired, trial)
        self.assertTrue(all(paired in s for s in (convert, failed, save)))
        options = flow[0].split("options: [disabled, ", 1)[1].split("]", 1)[0].split(", ")
        modes = {m for m in options if m.startswith("files-tcp-")}
        self.assertEqual(modes, {"files-tcp-" + m for m in (
            "pair", "work", "hold", "reuse", "pages", "retain", "dispatch", "verified",
            "cpu-smp", "quad-smp", "quad-cpu", "cache", "512k", "balance", "progress",
            "archive", "burst", "memory", "reopen", "quad-work", "recent", "slices", "sealed", "shared", "stages", "volume",
        )})
        # Both measured images use the same release policies as shared.
        self.assertIn("inputs.release_pair == 'files-tcp-stages' && 'files-tcp-shared' || inputs.release_pair", flow[0])
        self.assertIn("MEASURE_STAGES: ${{ inputs.release_pair == 'files-tcp-stages' }}", flow[0])
        for mode in sorted(modes - {"files-tcp-stages"}):
            self.assertIn("== " + mode + " ", build)
            if mode != "files-tcp-pair":
                self.assertIn("== " + mode + " ", trial)
        self.assertNotIn("desktop-tcp-pages", kernel["desktop-usb-release"])
        self.assertEqual(kernel["desktop-tcp-pages"], [flag, "orbita-linux-abi/source-tcp-pages"])
        self.assertIn("orbita-compat/source-verified-pair", abi["source-tcp-pages"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-pages", build)
        self.assertIn("scripts/desktop_client_pages.py target/Telegram", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --pages-efi target/desktop-files-tcp-pages.efi", trial)
        self.assertIn("policies=(pair pages)", trial)
        self.assertNotIn("desktop-tcp-reuse", kernel["desktop-usb-release"])
        self.assertEqual(kernel["desktop-tcp-reuse"], [flag, "orbita-linux-abi/source-tcp-reuse"])
        self.assertEqual(abi["source-tcp-reuse"], ["source-tcp-pair"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-reuse", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --reuse-efi target/desktop-files-tcp-reuse.efi", trial)
        self.assertIn("policies=(pair reuse)", trial)
        self.assertNotIn("desktop-usb-hold", kernel["desktop-usb-scan"])
        self.assertEqual(kernel["desktop-usb-hold"], ["desktop-usb-files"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-usb-hold", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --hold-efi target/desktop-files-tcp-hold.efi", trial)
        self.assertIn("policies=(pair hold)", trial)
        self.assertIn("--quad-work-efi target/desktop-files-tcp-quadwork.efi", trial)
        self.assertIn("policies=(cache quadwork)", trial)
        self.assertIn("policies=(cache recent)", trial)
        self.assertIn("policies=(recent sealed)", trial)
        self.assertIn("policies=(sealed shared)", trial)
        self.assertIn("policies=(sealed volume)", trial)
        self.assertIn("--volume-efi target/desktop-files-tcp-volume.efi", trial)
        self.assertIn('desktop-volume-quad "${stages[@]}"', build)
        self.assertEqual(kernel["desktop-volume-quad"], ["desktop-usb-quad", "desktop-usb-links"])
        self.assertEqual(kernel["desktop-tcp-archive"], ["desktop-tcp-cache", "desktop-volume-quad"])
        self.assertIn("stages=(--features desktop-usb-work)", build)
        self.assertIn('desktop-shared-block "${stages[@]}"', build)
        self.assertIn('kernels+=(--measure-stages --measure-work)', trial)
        self.assertIn("--efi target/desktop-files-tcp-sealed.efi --shared-efi target/desktop-files-tcp-shared.efi", trial)
        self.assertIn("cargo desktop-usb-telegram --features desktop-shared-block", build)
        self.assertIn("--sealed-efi target/desktop-files-tcp-sealed.efi", trial)
        self.assertIn('RUSTFLAGS="-D warnings" cargo desktop-usb-telegram\n', build)
        self.assertEqual(kernel["desktop-usb-telegram"], [
            "desktop-usb-tcp128", "desktop-tcp-verified", "desktop-tcp-retain", "desktop-usb-hold"])
        self.assertRegex(build, r"cargo desktop-usb\n +fi\n +cp target/[^\n]+ target/desktop-files-tcp\.efi\n")
        self.assertIn("policies=(recent slices)", trial)
        self.assertIn("--slices-efi target/desktop-files-tcp-slices.efi", trial)
        for policy in ("slices", "reopen"):
            self.assertIn(f"cargo desktop-usb-scan --features desktop-tcp-{policy},desktop-usb-hold,desktop-reopen-profile", build)
        self.assertIn("--recent-efi target/desktop-files-tcp-recent.efi", trial)
        self.assertIn("features=desktop-tcp-reopen,desktop-reopen-profile", build)
        self.assertIn("features+=,desktop-usb-hold", build)
        self.assertNotIn("desktop-usb-hold", kernel["desktop-usb-scan"])
        self.assertIn("cargo desktop-usb-scan --features desktop-usb-profile,desktop-tcp-work", build)
        self.assertIn("protected-file-quad,protected-file-work", build)
        self.assertIn("source-tcp-cache,source-tcp-work", build)
        self.assertNotIn("desktop-usb-work", kernel["desktop-usb-release"])
        self.assertIn("cargo desktop-usb-scan --features desktop-usb-work\n", build)
        self.assertIn("cargo desktop-usb-scan --features desktop-tcp-burst,desktop-usb-work\n", build)
        self.assertIn("target/desktop-files-tcp-burst.efi --measure-work)", trial)
        self.assertNotIn("desktop-tcp-work", kernel["desktop-usb-release"])
        self.assertEqual(kernel["desktop-tcp-work"], [flag, "orbita-linux-abi/source-tcp-work"])
        self.assertEqual(abi["source-tcp-work"], ["source-tcp-pair", "orbita-fs/protected-file-work"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-work", build)
        aliases = tomllib.loads((root / ".cargo/config.toml").read_text())["alias"]
        self.assertEqual(aliases["desktop-usb-telegram"],
                         aliases["desktop-usb"].replace("desktop-usb-release", "desktop-usb-telegram"))
        common = aliases["desktop-usb"].split()[-1].split(",")
        self.assertEqual(common.pop(), "desktop-usb-release")
        self.assertEqual(aliases["desktop-usb-scan"],
                         aliases["desktop-usb"].replace("desktop-usb-release", "desktop-usb-scan"))
        self.assertEqual(aliases[reference], aliases["desktop-usb"].replace("desktop-usb-release", reference))
        expected = common + [f for f in kernel[reference] if f != flag]
        self.assertIn('if [[ "$RELEASE_PAIR" == files-tcp-pair ]]; then', build)
        self.assertIn("control=" + ",".join(expected) + "\n", build)
        self.assertIn('cargo kernel --locked --no-default-features --features "$control"', build)
        self.assertRegex(build, r"cargo desktop-usb-tcp128\n +cp target/x86_64-orbita-uefi/release/"
                         r"orbita-kernel\.efi target/desktop-files-tcp-pair\.efi\n")
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-meter,desktop-tcp-retain", build)
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-meter\n", build)
        self.assertEqual(kernel["desktop-tcp-retain"], ["desktop-tcp-pages"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-dispatch", build)
        self.assertEqual(kernel["desktop-tcp-dispatch"],
                         ["desktop-tcp-meter", "orbita-arch-x86_64/sha256-admission"])
        self.assertIn("--efi target/desktop-files-tcp-pages.efi --dispatch-efi target/desktop-files-tcp-dispatch.efi", trial)
        self.assertIn("policies=(pages dispatch)", trial)
        self.assertEqual(kernel["desktop-tcp-verified"],
                         ["desktop-tcp-pages", "orbita-arch-x86_64/sha256-admission"])
        self.assertNotIn("desktop-tcp-verified", kernel["desktop-usb-release"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-tcp-verified", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --verified-efi target/desktop-files-tcp-verified.efi", trial)
        self.assertIn("policies=(pair verified)", trial)
        self.assertEqual(kernel["desktop-sha-admission"], ["orbita-arch-x86_64/sha256-admission"])
        self.assertNotIn("desktop-sha-admission", kernel["desktop-usb-release"])
        self.assertIn("cargo desktop-usb-tcp128 --features desktop-sha-admission", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --cpu-efi target/desktop-files-tcp-cpu.efi", trial)
        self.assertIn("policies=(pair cpu)", trial)
        self.assertEqual(kernel["desktop-tcp-quad"], [
            "desktop-tcp-pair", "orbita-hw/protected-read-quad", "orbita-fs/protected-file-quad",
            "orbita-linux-abi/source-tcp-quad"])
        self.assertNotIn("desktop-tcp-quad", kernel[reference])
        self.assertRegex(build, r"cargo desktop-usb-tcp256\n +cp target/x86_64-orbita-uefi/release/"
                         r"orbita-kernel\.efi target/desktop-files-tcp-quad\.efi\n")
        self.assertEqual(build.count("cargo desktop-usb-tcp256\n"), 2)
        self.assertEqual(aliases["desktop-usb-tcp256"],
                         aliases["desktop-usb"].replace("desktop-usb-release", "desktop-usb-tcp256"))
        self.assertIn("feature=quad", build)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --quad-efi target/desktop-files-tcp-quad.efi", trial)
        self.assertIn("policies=(pair quad)", trial)
        self.assertIn("cargo desktop-usb-tcp256 --features desktop-sha-admission", build)
        self.assertIn("--efi target/desktop-files-tcp-quad.efi --quad-cpu-efi "
                      "target/desktop-files-tcp-quadcpu.efi", trial)
        self.assertIn("policies=(quad quadcpu)", trial)
        self.assertNotIn("desktop-tcp-cache", kernel["desktop-usb-tcp256"])
        self.assertEqual(kernel["desktop-tcp-cache"], ["desktop-tcp-quad", "desktop-tcp-reuse",
                                                       "orbita-linux-abi/source-tcp-cache"])
        self.assertEqual(abi["source-tcp-cache"], ["source-tcp-reuse", "source-tcp-quad"])
        self.assertRegex(build, r"cargo desktop-usb-scan\n +cp target/x86_64-orbita-uefi/release/"
                         r"orbita-kernel\.efi target/desktop-files-tcp-cache\.efi\n")
        self.assertIn("--efi target/desktop-files-tcp-quad.efi --cache-efi "
                      "target/desktop-files-tcp-cache.efi", trial)
        self.assertIn("policies=(quad cache)", trial)
        for feature in ("desktop-tcp-meter", "desktop-tcp-retain", "desktop-tcp-dispatch"):
            self.assertNotIn(feature, kernel["desktop-usb-release"])
        self.assertIn("--efi target/desktop-files-tcp-pages.efi --retain-efi target/desktop-files-tcp-retain.efi", trial)
        self.assertIn("policies=(pages retain)", trial)
        self.assertIn("--efi target/desktop-files-tcp-pair.efi --work-efi target/desktop-files-tcp-work.efi", trial)
        self.assertIn("policies=(pair work)", trial)
        self.assertIn("name: telegram-${{ inputs.release_pair }}", save)
        self.assertIn("--pair-efi target/desktop-files-tcp-pair.efi", trial)
        self.assertIn("scripts/qemu-ci-kvm.sh", trial)
        self.assertIn("failure()", convert)
        self.assertEqual(failed.split("path: ", 1)[1].strip(), "target/files-tcp-pair/*/failure.png")
        self.assertIn("success()", save)
        self.assertEqual(save.split("path: |", 1)[1].split(), [
            "target/files-tcp-pair/*/results.json", "target/files-tcp-pair/cancel-*/desktop-*.png",
            "target/files-tcp-pair/first-*/desktop-*.png"])
        excluded = [s for s in flow if "!startsWith(inputs.release_pair, 'files-tcp')" in s]
        self.assertEqual(len(excluded), 4)
        self.assertTrue(all("!= 'files-public'" in s for s in excluded))


if __name__ == "__main__":
    unittest.main()
