"""No runtime instrumentation, paths or tasks of the host are necessary."""
import copy
import json
from pathlib import Path
import unittest
from unittest.mock import MagicMock, Mock, call, patch

from discord_linux import guest, processes, run


def contents(group, label, count=1, dropped=0):
    rule = processes.rule(group, label, 123456)
    return f"# trigger info: {rule}Totals:\n Hits: {count}\n Entries: 1\n Dropped: {dropped}\n"


def receipt(data):
    return b"LINUX1 " + guest.encode_result(data) + b" \n"


def example():
    status = dict.fromkeys(processes.EVENTS, "observed")
    points = {}
    for index, stage in enumerate(("armed", *processes.FILES, "window", "last")):
        counts = {key: [index] * len(labels) for key, (_, labels) in processes.EVENTS.items()}
        points[stage] = [10 * index, 10 * index + 1, counts]
    return dict(jitless=True, layout="files_crashpad", open_ms=dict(program=0, app_archive=9,
                build_info=19, crash_reporter=29), present_ms={}, window_ms=39, frame_ms=None,
                observed_ms=52, exit_code=None, processes=dict(status=status, samples=points))


class ProcessChecks(unittest.TestCase):
    def test_only_disposable_pid_one_may_create_an_observer(self):
        for uid, pid in ((1000, 1), (0, 12)):
            with (patch.object(processes.os, "getpid", return_value=pid),
                  patch.object(processes.os, "getuid", return_value=uid),
                  patch.object(Path, "is_file") as check):
                probe = Mock()
                observed = processes.Observer(probe)
                check.assert_not_called()
                probe.assert_not_called()
                self.assertEqual(set(observed.status.values()), {"unavailable"})

    def test_fixed_predicates_never_record_paths_pids_or_execution_arguments(self):
        for group, (_, labels) in processes.EVENTS.items():
            for label in ("probe", *labels):
                rule = processes.rule(group, label, 123456)
                self.assertIn("keys=common_type:size=128", rule)
                self.assertNotIn("argv", rule)
                self.assertNotIn("*", rule)
                self.assertLess(len(rule), 512)
                if group in processes.PRIMARY and label != "probe":
                    self.assertIn("common_pid == 123456", rule)
                raw = contents(group, label, 70000)
                self.assertEqual(processes.counts(group, raw), {label: 65535})
                for bad in (raw + raw, contents(group, label, 1, 1), contents(group, label, -1)):
                    with self.assertRaises(ValueError):
                        processes.counts(group, bad)
        self.assertIn("filename.ustring", processes.rule("requested", "reporter"))
        self.assertNotIn("ustring", processes.rule("loaded", "reporter"))
        with self.assertRaises(ValueError):
            processes.rule("leader", "tasks", 1)

    def test_primary_socket_counts_are_only_entry_categories_and_require_a_leader(self):
        for group, (_, labels) in processes.IPC.items():
            self.assertIn("common_pid == 1", processes.rule(group, "probe"))
            for label in labels:
                with self.assertRaises(ValueError):
                    processes.rule(group, label)
                rule = processes.rule(group, label, 123456)
                for expr in ("optval", "optlen", "usockvec", "fd", "address", "ustring"):
                    self.assertNotIn(expr, rule)
        route = processes.rule("socket", "route", 123456)
        self.assertIn("family == 16 && protocol == 0", route)
        self.assertNotIn("protocol", processes.rule("socket", "netlink", 123456))
        pair = processes.rule("pair", "seqpacket", 123456)
        self.assertIn("family == 1", pair)
        for flags in (0, 2048, 524288, 526336):
            self.assertIn(f"type == {flags + 5}", pair)
        self.assertIn("level == 1 && optname == 16", processes.rule("cred", "passcred", 123456))
        data = example()
        data["processes"]["samples"]["last"][2]["socket"][0] -= 1
        with self.assertRaises(ValueError):
            run.checked(receipt(data), "files_crashpad")

    def test_socket_calibration_uses_only_closed_local_endpoints(self):
        left, right = MagicMock(), MagicMock()
        with (patch.object(guest.socket, "socket") as create,
              patch.object(guest.socket, "socketpair", return_value=(left, right)) as pair):
            for group in processes.IPC:
                self.assertTrue(guest.calibration(group))
            self.assertEqual(create.call_args_list, [
                call(guest.socket.AF_UNIX, guest.socket.SOCK_DGRAM),
                call(guest.socket.AF_UNIX, guest.socket.SOCK_STREAM),
            ])
            pair.assert_called_once_with(guest.socket.AF_UNIX, guest.socket.SOCK_SEQPACKET)
            left.__exit__.assert_called_once()
            right.__exit__.assert_called_once()
            self.assertEqual(create.return_value.__exit__.call_count, 2)
            probe = create.return_value.__enter__.return_value
            probe.setsockopt.assert_called_once_with(guest.socket.SOL_SOCKET, guest.socket.SO_PASSCRED, 1)
            self.assertEqual(len(probe.method_calls), 1)

    def test_profile_uses_only_literal_names_and_excludes_init_checks(self):
        self.assertIn("sig < 1 || sig > 64", processes.rule("signals", "invalid"))
        self.assertEqual(set(processes.PROFILE_CALLS), {"openat", "statx"})
        for call in processes.PROFILE_CALLS:
            probe = processes.rule(call, "probe")
            self.assertIn(str(guest.LOOKUPS["owner_info"][0]), probe)
            self.assertIn("common_pid == 1", probe)
            for key, path in processes.PROFILE_FILES.items():
                rule = processes.rule(call, key)
                self.assertIn("common_pid != 1", rule)
                self.assertIn(f'filename.ustring == "{path}"', rule)
            with self.assertRaises(ValueError):
                processes.rule(call, "/home/private")
        data = example()
        item = run.checked(receipt(data), "files_crashpad")[0]["processes"]["samples"]["last"]
        self.assertEqual(item["openat"]["resource_modules"], 5)
        self.assertEqual(item["statx"]["dumps"], 5)
        self.assertNotIn("/home", json.dumps(item))

    def test_unverified_profile_calibration_never_produces_empty_success(self):
        with (patch.object(processes.os, "getpid", return_value=1),
              patch.object(processes.os, "getuid", return_value=0),
              patch.object(Path, "is_file", return_value=True),
              patch.object(processes.ctypes, "CDLL") as kernel,
              patch.object(processes, "add"), patch.object(processes, "read") as read):
            kernel.return_value.syscall.return_value = 0
            read.return_value = {"probe": 1}
            watcher = processes.Observer(lambda _: True, lambda call: call == "openat")
            self.assertEqual(watcher.status["openat"], "observed")
            self.assertEqual(watcher.status["statx"], "probe_failed")

    def test_invalid_event_invalidates_the_entire_series(self):
        with (patch.object(processes.os, "getpid", return_value=1),
              patch.object(processes.os, "getuid", return_value=0),
              patch.object(Path, "is_file", return_value=True),
              patch.object(processes.ctypes, "CDLL") as kernel,
              patch.object(processes, "add"), patch.object(processes, "read") as read):
            kernel.return_value.syscall.return_value = 0
            read.side_effect = lambda group: {"probe": 1}
            watcher = processes.Observer(lambda program: program == "/usr/bin/true", lambda _: True)
            self.assertEqual(watcher.status["leader"], "setup_failed")
            for group in processes.PRIMARY:
                self.assertEqual(watcher.status[group], "setup_failed")
                watcher.arm(group, 123456)
            self.assertEqual(set(watcher.status.values()), {"observed"})
            read.side_effect = lambda group: dict.fromkeys(("probe", *processes.EVENTS[group][1]), 1)
            watcher.sample("armed", lambda: 0)
            watcher.sample("armed", lambda: 4)
            read.side_effect = OSError
            watcher.sample("last", lambda: 5)
            data = watcher.result()
            self.assertEqual(set(data["status"].values()), {"invalid"})
            self.assertEqual(data["samples"], dict(armed=[0, 0, {}], last=[5, 5, {}]))

    def test_host_requires_chronological_milestones_and_consistent_totals(self):
        data = example()
        packet = receipt(data)
        self.assertLess(len(packet), 4096)
        report = run.checked(packet, "files_crashpad")[0]["processes"]
        self.assertEqual(report["samples"]["crash_reporter"]["loaded"]["self_link"], 3)
        self.assertNotIn("/opt/", json.dumps(report))
        for change in (
            lambda x: x.update(processes=None),
            lambda x: x.update(observed_ms=50),
            lambda x: x["processes"]["status"].update(requested="secret"),
            lambda x: x["processes"]["samples"].pop("window"),
            lambda x: x["processes"]["samples"]["armed"].__setitem__(0, True),
            lambda x: x["processes"]["samples"]["build_info"].__setitem__(0, 18),
            lambda x: x["processes"]["samples"]["app_archive"].__setitem__(1, 21),
            lambda x: x["processes"]["samples"]["last"][2]["loaded"].append(0),
            lambda x: x["processes"]["samples"]["last"][2]["requested"].__setitem__(0, 1),
            lambda x: x["processes"]["samples"]["last"][2]["leader"].__setitem__(0, 65536),
            lambda x: x["processes"]["samples"]["last"][2]["signals"].__setitem__(1, True),
        ):
            invalid = copy.deepcopy(data)
            change(invalid)
            with self.assertRaises(ValueError):
                run.checked(receipt(invalid), "files_crashpad")
        data.pop("layout")
        with self.assertRaises(ValueError):
            run.checked(receipt(data), "jitless")

    def test_maximum_counters_fit_the_unchanged_wire_limit(self):
        data = example()
        data.update(open_ms={k: 45000 for k in guest.WATCH}, present_ms={k: 45000 for k in guest.PROFILE},
                    observed_ms=300000, window_ms=45000, frame_ms=45000, exit_code=-127)
        for row in data["processes"]["samples"].values():
            row[:2] = (300000, 300000)
            for counts in row[2].values():
                counts[:] = [65535] * len(counts)
        self.assertLess(len(receipt(data)), 4096)

    def test_observe_samples_only_open_files_and_always_takes_a_final_point(self):
        watcher, launches = Mock(), Mock()
        watcher.read.side_effect = lambda opened, ms: opened.update(program=ms, app_archive=ms)
        with (patch.object(guest, "spawn") as spawn, patch.object(guest, "profile"),
              patch.object(guest.os, "close")):
            spawn.return_value.poll.return_value = 1
            spawn.return_value.pid = 123456
            result, frame = guest.observe(None, {}, True, watcher, 42, launches)
            self.assertEqual(result["exit_code"], 1)
            self.assertFalse(frame)
            self.assertEqual(launches.arm.call_args_list, [call(group, 123456) for group in processes.PRIMARY])
            self.assertEqual([call.args[0] for call in launches.sample.call_args_list],
                             ["armed", "app_archive", "last"])
