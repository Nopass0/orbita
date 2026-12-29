"""Synthetic clock and output checks for an explicit-file command."""
import json
from pathlib import Path
import tempfile
import unittest

import source_measure as m


def boot(source=True):
    result = dict(kind="source" if source else "ORBIMG", exit_code=23, stdout_bytes=23,
                  entering_us=90, command_prepare_us=10)
    log = "Orbita OS: UEFI entry reached\nshell-clock: direct begin_us=1 returned_us=3\n"
    if source:
        log += "native: console entry pid=4 reader=true prepare_us=5 entering_us=50\n"
        result.update(source_to_enter_us=56, reader_prepare_us=5)
    log += ("native: console entry pid=5 reader=false prepare_us=10 entering_us=90\n"
            "shell-clock: direct begin_us=30 returned_us=110\n")
    return log, result


class Measure(unittest.TestCase):
    def test_direct_root_requires_fixed_command_and_matching_stack(self):
        for source, pid in ((True, 2), (False, 1)):
            stack = f"v2-stack: pid={pid} initial_bytes=32768 committed_bytes=32768 faults=0 install_us=6 setup_us=10\n"
            root = f"v2-root: pid={pid} tables=3 supervisor_2m=8 fixed=1\n"
            end = "shell-clock: direct begin_us=30 returned_us=110\n"
            valid = stack + root + end
            trial = {}
            m.command_root(valid, True, source, trial)
            self.assertEqual(trial, dict(command_root_tables=3, supervisor_large_pages=8, fixed_image=True))
            for wrong in (stack + end, root + stack + end, end + stack + root, valid + root,
                          valid.replace("tables=3", "tables=4"), valid.replace("_2m=8", "_2m=0"),
                          valid.replace("fixed=1", "fixed=0"), valid.replace(root, " " + root),
                          valid.replace("pid=" + str(pid), "pid=8", 1)):
                with self.subTest(log=wrong), self.assertRaises(ValueError):
                    m.command_root(wrong, True, source, {})
            with self.assertRaises(ValueError):
                m.command_root(valid, False, source, {})
            with self.assertRaises(ValueError):
                m.command_root(valid, True, not source, {})

    def test_compact_mapping_requires_the_same_client_immediately_after_its_root(self):
        for source, pid in ((True, 2), (False, 1)):
            stack = f"v2-stack: pid={pid} initial_bytes=32768 committed_bytes=32768 faults=0 install_us=6 setup_us=10\n"
            root = f"v2-root: pid={pid} tables=3 supervisor_2m=8 fixed=1\n"
            fixed = f"v2-fixed: pid={pid} tables=1 shadows=512\n"
            end = "shell-clock: direct begin_us=30 returned_us=110\n"
            valid = stack + root + fixed + end
            for count in (0, 1, 512):
                result = {}
                m.command_root(valid.replace("512", str(count)), True, source, result, compact=True)
                self.assertEqual((result["fixed_tables"], result["fixed_shadows"]), (1, count))
            for invalid in (valid + fixed, stack + root + end, stack + fixed + root + end,
                            stack + root + end + fixed, valid.replace("512", "513"),
                            valid.replace("512", "00"), valid.replace("512", "-1"),
                            valid.replace("tables=1", "tables=2"), valid.replace(fixed, " " + fixed),
                            valid.replace(fixed, fixed.replace(f"pid={pid}", "pid=3"))):
                with self.subTest(log=invalid), self.assertRaises(ValueError):
                    m.command_root(invalid, True, source, {}, compact=True)
            for enabled, compact in [(False, True), (False, False), (True, False)]:
                with self.assertRaises(ValueError):
                    m.command_root(valid, enabled, source, {}, compact=compact)

    def test_image_uses_one_flush_in_the_same_fixed_command(self):
        for source, pid in ((True, 2), (False, 1)):
            fixed = f"v2-fixed: pid={pid} tables=1 shadows=0\n"
            image = f"v2-image: pid={pid} regions=3 pages=3 image_flushes=1\n"
            trial = {"fixed_tables": 1}
            m.command_install(fixed + image, True, source, trial)
            self.assertEqual((trial["image_pages"], trial["image_flushes"]), (3, 1))
            for invalid in (fixed, image + fixed, fixed + "\n" + image, fixed + image * 2,
                            fixed + image.replace("regions=3", "regions=4"),
                            fixed + image.replace("pages=3", "pages=03"),
                            fixed + image.replace("flushes=1", "flushes=2"),
                            fixed + image.replace(f"pid={pid}", "pid=3"), fixed + " " + image):
                with self.subTest(log=invalid), self.assertRaises(ValueError):
                    m.command_install(invalid, True, source, {"fixed_tables": 1})
            with self.assertRaises(ValueError):
                m.command_install(fixed + image, False, source, trial)
            with self.assertRaises(ValueError):
                m.command_install(fixed + image, True, source, {})

    def test_buffer_profile_counts_the_right_launch_and_firmware_shadows(self):
        reader = dict(reader_stack_bytes=8192, reader_sparse_rx_bytes=4096)
        for source in (False, True):
            for profile in ("heap", "inline"):
                for shadows in (0, 15, 16, 512):
                    for spans in (3, 8, 9, 512):
                        trial = dict(fixed_tables=1, fixed_shadows=shadows, stack_initial_bytes=32768,
                                     image_regions=spans)
                        pid = 1 + int(source)
                        count = (1 + int(shadows <= 15) + int(spans <= 8)) if profile == "inline" else 0
                        small = 2 if profile == "inline" else 0
                        early = ("native: console entry pid=1 reader=true prepare_us=5 entering_us=51\n"
                                 f"v2-buffers: pid=1 frames=7 tables=4 spans=0 inline={small} heap={2-small}\n")
                        entry = f"native: console entry pid={pid} reader=false prepare_us=10 entering_us=90\n"
                        marker = (f"v2-buffers: pid={pid} frames={12+shadows} tables=4 spans={spans} "
                                  f"inline={count} heap={3-count}\n")
                        end = "shell-clock: direct begin_us=30 returned_us=110\n"
                        log = (early if source else "") + entry + marker + end
                        result = trial.copy()
                        m.command_buffers(log, profile, source, result, reader)
                        self.assertEqual(result["install_buffers"]["command"]["heap"], 3 - count)
                        self.assertEqual("reader" in result["install_buffers"], source)
                        for bad in (log.replace(marker, ""), log.replace(marker, marker * 2),
                                    log.replace("tables=4", "tables=5"), log.replace("frames=", "frames=0"),
                                    log.replace(entry + marker, marker + entry),
                                    log.replace(entry + marker + end, entry + end + marker),
                                    log.replace(marker, " " + marker), log.replace("pid=1", "pid=3")):
                            with self.assertRaises(ValueError):
                                m.command_buffers(bad, profile, source, dict(trial), reader)
                        for invalid in (None, "bad", "heap" if profile == "inline" else "inline"):
                            with self.assertRaises(ValueError):
                                m.command_buffers(log, invalid, source, dict(trial), reader)

    def test_terminal_result_must_match_the_only_measured_command(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / str(i) for i in range(4)]
            marker = "terminal-result: begin_us=30 ready_us=150 status=23 commands=1 returned_us=110\n"
            for path, source in zip(paths, (False, True, True, False)):
                log, result = boot(source)
                log = log.replace("shell-clock: direct begin_us=1 returned_us=3\n", "")
                log = log.replace("pid=4", "pid=1").replace("pid=5", "pid=2" if source else "pid=1")
                path.mkdir()
                (path / "serial.log").write_text(log + marker)
                (path / "results.json").write_text(json.dumps(dict(result, first_command=True)))
            table = m.compare(paths, first_command=True, terminal_return=True)
            self.assertEqual(table["median_dispatch_to_terminal_us"], {"source": 120, "ORBIMG": 120})
            self.assertEqual([t["return_to_terminal_us"] for t in table["trials"]], [40] * 4)
            with self.assertRaises(ValueError):
                m.compare(paths, first_command=True)
            with self.assertRaises(ValueError):
                m.compare(paths, terminal_return=True)
            for bad in ("", marker * 2, " " + marker, marker.replace("30", "31"),
                        marker.replace("110", "109"), marker.replace("150", "109"),
                        marker.replace("23", "0"), marker.replace("commands=1", "commands=2"),
                        marker + "shell-clock: direct begin_us=200 returned_us=250\n"):
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    (paths[-1] / "serial.log").write_text(log + bad)
                    m.compare(paths, first_command=True, terminal_return=True)
            (paths[-1] / "serial.log").write_text(marker + log)
            with self.assertRaises(ValueError):
                m.compare(paths, first_command=True, terminal_return=True)

    def test_program_stack_belongs_to_the_client_in_each_fresh_volume(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / str(i) for i in range(4)]
            for profile, size in (("eager", 2 << 20), ("demand", 32 << 10)):
                for path, source in zip(paths, (False, True, True, False)):
                    log, result = boot(source)
                    pid = "2" if source else "1"
                    marker = (f"v2-stack: pid={pid} initial_bytes={size} committed_bytes={size} "
                              "faults=0 install_us=6 setup_us=10\n")
                    log = log.replace("shell-clock: direct begin_us=1 returned_us=3\n", marker)
                    log = log.replace("pid=4", "pid=1").replace("pid=5", "pid=" + pid)
                    path.mkdir(exist_ok=True)
                    (path / "serial.log").write_text(log)
                    (path / "results.json").write_text(json.dumps(dict(result, first_command=True)))
                table = m.compare(paths, first_command=True, stack_profile=profile)
                self.assertEqual(table["command_stack"], profile)
                self.assertEqual(table["median_dispatch_to_return_us"], {"source": 80, "ORBIMG": 80})
                for trial in table["trials"]:
                    self.assertEqual(trial["stack_committed_bytes"], size)
                    self.assertEqual(trial["install_us"], 6)
                for other in (None, "demand" if profile == "eager" else "eager", "bad"):
                    with self.assertRaises(ValueError):
                        m.compare(paths, first_command=True, stack_profile=other)
                with self.assertRaises(ValueError):
                    m.compare(paths, stack_profile=profile)
                for wrong in ("", marker * 2, marker.replace("pid=1", "pid=2"),
                              marker.replace("faults=0", "faults=1"), marker.replace("setup_us=10", "setup_us=61"),
                              marker.replace("install_us=6", "install_us=11"), " " + marker,
                              marker.replace(f"initial_bytes={size}", "initial_bytes=8192")):
                    with self.subTest(profile=profile, marker=wrong), self.assertRaises(ValueError):
                        (paths[-1] / "serial.log").write_text(log.replace(marker, wrong))
                        m.compare(paths, first_command=True, stack_profile=profile)
                (paths[-1] / "serial.log").write_text(log.replace(marker, "") + marker)
                with self.assertRaises(ValueError):
                    m.compare(paths, first_command=True, stack_profile=profile)

    def test_private_file_timing_requires_real_deferral_and_same_client(self):
        for source, pid in ((True, 2), (False, 1)):
            stack = f"v2-stack: pid={pid} initial_bytes=32768 committed_bytes=32768 faults=0 install_us=6 setup_us=10\n"
            image = f"v2-image: pid={pid} regions=3 pages=3 image_flushes=1\n"
            marker = f"v2-files: pid={pid} leader_us=1 mount_us=3 deferred=1 pending=1\n"
            clock = "shell-clock: direct begin_us=30 returned_us=110\n"
            valid = stack + image + marker + clock
            trial = dict(image_pages=3, install_us=6, setup_us=10)
            observed = dict(trial)
            m.command_files(valid, "demand", source, observed)
            self.assertEqual(observed, dict(trial, linux_leader_us=1, private_mount_us=3,
                                            private_deferred=True, private_pending=True))
            for bad in (valid + marker, valid.replace(marker, ""), valid.replace(image, ""),
                        valid.replace("leader_us=1", "leader_us=2"), valid.replace("mount_us=3", "mount_us=03"),
                        valid.replace("deferred=1", "deferred=0"), valid.replace("pending=1", "pending=0"),
                        valid.replace(marker, " " + marker), stack + marker + image + clock,
                        stack + clock + image + marker):
                with self.subTest(log=bad), self.assertRaises(ValueError):
                    m.command_files(bad, "demand", source, dict(trial))
            for profile, selected in ((None, source), ("eager", source), ("demand", not source)):
                with self.assertRaises(ValueError):
                    m.command_files(valid, profile, selected, dict(trial))

    def test_comparing_the_same_stdout_fixture_with_and_without_a_private_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / str(i) for i in range(4)]
            for profile, bit in (("eager", 0), ("demand", 1)):
                for path, source in zip(paths, (False, True, True, False)):
                    log, result = boot(source)
                    pid = 2 if source else 1
                    marker = (f"v2-stack: pid={pid} initial_bytes=32768 committed_bytes=32768 faults=0 "
                              "install_us=6 setup_us=10\n"
                              f"v2-files: pid={pid} leader_us=1 mount_us={1 + source} "
                              f"deferred={bit} pending={bit}\n")
                    log = log.replace("shell-clock: direct begin_us=1 returned_us=3\n", marker)
                    log = log.replace("pid=4", "pid=1").replace("pid=5", f"pid={pid}")
                    path.mkdir(exist_ok=True)
                    (path / "serial.log").write_text(log)
                    (path / "results.json").write_text(json.dumps(dict(result, first_command=True)))
                table = m.compare(paths, first_command=True, stack_profile="demand", files=profile)
                self.assertEqual(table["command_files"], profile)
                self.assertEqual(table["median_private_mount_us"], {"ORBIMG": 1, "source": 2})
                for trial in table["trials"]:
                    self.assertEqual(trial["private_pending"], bool(bit))
                with self.assertRaises(ValueError):
                    m.compare(paths, first_command=True, stack_profile="demand")

    def test_same_scope_before_reading_a_version(self):
        for source in (False, True):
            record = m.measure(*boot(source))
            self.assertEqual((record["dispatch_to_entry_us"], record["dispatch_to_return_us"]), (60, 80))

    def test_wrong_trial_or_bounds_rejected(self):
        log, data = boot()
        for key, value in (("reader_prepare_us", 99), ("source_to_enter_us", 10), ("source_to_enter_us", 61),
                           ("command_prepare_us", 11), ("entering_us", 50), ("stdout_bytes", 0),
                           ("exit_code", 0), ("kind", "ORBIMG"), ("kind", "other")):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                m.measure(log, {**data, key: value})
        for old, new in (("pid=4", "pid=5"), ("reader=true", "reader=false"),
                         ("begin_us=30", "begin_us=50"), ("returned_us=110", "returned_us=89"),
                         ("returned_us=3", "returned_us=35"), ("UEFI entry reached", "PANIC:"),
                         ("shell-clock:", "other:"), ("entering_us=50", "entering_us=36"),
                         ("returned_us=110", "returned_us=110 extra")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                m.measure(log.replace(old, new), data)
        with self.assertRaises(ValueError):
            m.measure(log + log, data)
        with self.assertRaises(ValueError):
            m.measure(log + "native: console entry pid=6 reader=false prepare_us=10 entering_us=201\n", data)

    def test_first_command_forbids_previous_dispatches_and_processes(self):
        for source in (False, True):
            original, data = boot(source)
            data.update(first_command=True)
            log = original.replace("shell-clock: direct begin_us=1 returned_us=3\n", "")
            log = log.replace("pid=4", "pid=1").replace("pid=5", "pid=2" if source else "pid=1")
            self.assertEqual(m.measure(log, data)["dispatch_to_entry_us"], 60)
            for wrong in (original, log.replace("pid=1", "pid=3"),
                          log.replace("UEFI entry reached", "UEFI entry reached\nshell-clock: direct begin_us=1 returned_us=3")):
                with self.assertRaises(ValueError):
                    m.measure(wrong, data)
            with self.assertRaises(ValueError):
                m.measure(log, dict(data, first_command=1))

    def test_independent_boot_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            for i, source in enumerate((False, True, True, False)):
                log, result = boot(source)
                path = Path(tmp) / str(i)
                path.mkdir()
                (path / "serial.log").write_text(log)
                (path / "results.json").write_text(json.dumps(result))
                paths.append(path)
            self.assertEqual(m.compare(paths)["median_dispatch_to_entry_us"], {"source": 60, "ORBIMG": 60})
            for mode in ("invalid", "root", "high", "both"):
                with self.assertRaises(ValueError):
                    m.compare(paths, mode)
            for i in (1, 2):
                path = paths[i] / "results.json"
                path.write_text(json.dumps(dict(json.loads(path.read_text()), reader_profile="both")))
                with self.assertRaises(ValueError):
                    m.compare(paths)
                if i == 1:
                    with self.assertRaises(ValueError):
                        m.compare(paths, "both")
            self.assertEqual(m.compare(paths, "both")["reader_profile"], "both")
            for bad in (paths[:3], paths[:3]+[paths[0]], paths[1:]+paths[:1]):
                with self.assertRaises(ValueError):
                    m.compare(bad)
