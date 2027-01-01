"""Verify the guest proof against duplicate events and ambiguous outputs."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-linux-commands.py")))
check = probe["check"]


class DynamicCommands(unittest.TestCase):
    def setUp(self):
        self.log = ("Orbita OS: UEFI entry reached\n"
                    "native: ORBIMG command pid=8 bytes=12345 sdk=0 network=offline exit=0 "
                    "calls=84 timers=2 enosys=0 stdout=14 stderr=0 elapsed_ms=31\r\n"
                    "native: ORBIMG command pid=9 bytes=33456 sdk=0 network=offline exit=7 "
                    "calls=75 timers=1 enosys=0 stdout=5 stderr=4 elapsed_ms=52\r\n")
        self.runs = [("hello", b"Hello, world!\n"), ("streams", b"good\n")]
        self.sizes = {"hello": 12345, "dash": 33456}

    def test_file_acquisition_is_separate_and_only_bound_to_the_matching_record(self):
        disk = ("packages: acquisition bytes=12345 cluster=45 read_us=15227 finish_us=2048\r\n"
                "packages: read on demand bytes=12345 cluster=45\r\n")
        rows = check(disk + self.log, self.runs, self.sizes)
        self.assertEqual(rows[0]["acquisition"],
                         {"cluster": 45, "read_us": 15227, "finish_us": 2048, "total_us": 17275})
        self.assertEqual(rows[0]["elapsed_ms"], 31)
        self.assertNotIn("acquisition", rows[1])
        for wrong in (disk*2, disk.replace("cluster=45", "cluster=46", 1),
                      disk.replace("15227", "-1"), disk.splitlines()[0] + "\n"):
            with self.assertRaises(ValueError):
                check(wrong + self.log, self.runs, self.sizes)

    def test_cold_command_uses_one_guest_clock_and_binds_verified_bytes(self):
        io = ("packages: pipeline bytes=12345 cluster=45 callback_bytes=12288\r\n"
              "packages: acquisition bytes=12345 cluster=45 read_us=15227 finish_us=54 begin_us=11000\r\n"
              "packages: read on demand bytes=12345 cluster=45\r\n")
        ends = ("native: command finished pid=8 end_us=59320\r\n"
                "native: command finished pid=9 end_us=149001\r\n")
        serial = io + self.log + ends
        rows = check(serial, self.runs, self.sizes)
        self.assertEqual(rows[0]["open_to_exit_us"], 48320)
        self.assertEqual(rows[0]["acquisition"]["callback_bytes"], 12288)
        self.assertEqual(rows[0]["acquisition"]["total_us"], 15281)
        self.assertNotIn("open_to_exit_us", rows[1])
        for bad in (serial.replace("12288", "12289"), serial.replace("12288", "12800"),
                    serial.replace("cluster=45", "cluster=5", 1), serial.replace("59320", "49410"),
                    serial.replace("59320", "11000"), serial.replace("11000", "0"),
                    serial.replace("finished pid=9", "finished pid=8"), serial + ends,
                    serial.replace(" begin_us=11000", ""), io + self.log):
            with self.assertRaises(ValueError):
                check(bad, self.runs, self.sizes)

    def test_deferred_command_counters_are_ordered_complete_and_separate_from_elapsed(self):
        log = (self.log + "linux: command pid=8 prepare_ms=2 run_ms=24\n"
               "linux: command pid=9 prepare_ms=0 run_ms=40\n"
               "native: command mapped pid=8 prepare_us=2912\r\n"
               "native: command pages pid=8 images=1 deferred=4194304 populated=8192 reads=0 fetches=1\r\n"
               "native: command mapped pid=9 prepare_us=582\n"
               "native: command pages pid=9 images=0 deferred=0 populated=0 reads=0 fetches=0\n")
        rows = check(log, self.runs, self.sizes)
        self.assertEqual(rows[0]["command_pages"]["populated"], 8192)
        self.assertEqual(rows[1]["prepare_us"], 582)
        for src, dst in (("prepare_us=2912", "prepare_us=3000"), ("pages pid=9", "pages pid=8"),
                         ("mapped pid=8", "mapped pid=7"), ("populated=8192", "populated=8193"),
                         ("images=1", "images=0"), ("fetches=1", "fetches=3"),
                         ("pages pid=8", "invalid pid=8"), ("deferred=4194304", "deferred=1")):
            with self.subTest(src=src), self.assertRaises(ValueError):
                check(log.replace(src, dst), self.runs, self.sizes)
        with self.assertRaises(ValueError):
            check(log + "native: command mapped pid=8 prepare_us=2912\n", self.runs, self.sizes)

    def test_family_requires_two_complete_batches_and_limit_check(self):
        data = b"10 live forks, 10 PID scopes, isolated pages, NPROC limit and slot reuse verified\n"
        record = self.log.partition("native: ORBIMG command pid=9")[0]
        record = record.replace("stdout=14", f"stdout={len(data)}")
        proof = [("process-family", data)]
        sizes = {"orb-many": 12345}
        self.assertEqual(check(record, proof, sizes)[0]["status"], 0)
        self.assertNotIn("process-family", probe["DEFAULT_CASES"])
        for text in [b"10 live forks", b"10 PID scopes", b"NPROC", b"isolated pages", b"slot reuse"]:
            with self.assertRaises(ValueError):
                check(record, [("process-family", data.replace(text, b"-" * len(text)))], sizes)
        for wrong in [record.replace("exit=0", "exit=12"), record.replace("enosys=0", "enosys=2")]:
            with self.assertRaises(ValueError):
                check(wrong, proof, sizes)

    def test_wx_policy_requires_verified_transitions_and_denials(self):
        output = b"NONE RW RX RW, RX write EFAULT, WX RWX EACCES, memfd seal and noexec verified\n"
        record = self.log.partition("native: ORBIMG command pid=9")[0]
        record = record.replace("stdout=14", f"stdout={len(output)}")
        proof = [("wx-policy", output)]
        sizes = {"orb-wx": 12345}
        self.assertEqual(check(record, proof, sizes)[0]["case"], "wx-policy")
        for term in (b"RW RX RW", b"EFAULT", b"WX RWX EACCES", b"seal", b"noexec"):
            with self.assertRaises(ValueError):
                check(record, [("wx-policy", output.replace(term, b"?" * len(term)))], sizes)
        for field in ("exit=0", "enosys=0", "stderr=0"):
            with self.assertRaises(ValueError):
                check(record.replace(field, field[:-1] + "1"), proof, sizes)

    def test_ipc_poll_requires_both_control_messages_and_reap(self):
        output = b"ppoll epoll_pwait SIGCHLD wait4 socketpair FIONREAD SCM_RIGHTS SCM_CREDENTIALS verified\n"
        record = self.log.partition("native: ORBIMG command pid=9")[0]
        record = record.replace("stdout=14", f"stdout={len(output)}")
        proof = [("ipc-poll", output)]
        sizes = {"orb-ipc": 12345}
        self.assertEqual(check(record, proof, sizes)[0]["case"], "ipc-poll")
        for term in (b"SIGCHLD", b"FIONREAD", b"SCM_RIGHTS", b"SCM_CREDENTIALS", b"epoll_pwait"):
            with self.assertRaises(ValueError):
                check(record, [("ipc-poll", output.replace(term, b"?" * len(term)))], sizes)
        for field in ("exit=0", "enosys=0", "stderr=0"):
            with self.assertRaises(ValueError):
                check(record.replace(field, field[:-1] + "1"), proof, sizes)

    def test_child_fault_needs_its_own_protection_fault_and_two_distinct_wait_statuses(self):
        output = b"wait4 SIGSEGV, exit 139 distinct, parent memory and queue intact\n"
        read = "packages: read on demand bytes=12345 cluster=3\r\n"
        fault = ("Orbita OS FAULT: #PF page fault rip=0x1010 cr2=0x2000 err=0x7 cs=0x2b rsp=0xffff\r\n"
                 "Orbita OS: user-mode fault - killing process, kernel continues\r\n")
        boot = "Orbita OS: UEFI entry reached\n" + fault.replace("err=0x7", "err=0x5")
        record = self.log.partition("\n")[2].partition("native: ORBIMG command pid=9")[0]
        record = record.replace("stdout=14", f"stdout={len(output)}")
        sizes = {"orb-child": 12345}
        proof = [("child-fault", output)]
        good = boot + read + fault + record
        self.assertEqual(check(good, proof, sizes)[0]["fault"], "user_write_protection")
        again = read + fault + record.replace("pid=8", "pid=9")
        self.assertEqual(len(check(good + again, proof * 2, sizes)), 2)
        with self.assertRaises(ValueError):
            check(good + again.replace(fault, ""), proof * 2, sizes)
        for bad in (boot + fault + read + record, boot + read + record + fault,
                    good.replace(read, ""), good.replace(read, read + read),
                    good.replace("err=0x7", "err=0x5"), good.replace("cs=0x2b", "cs=0x8"),
                    good.replace(fault, fault * 2), good.replace("exit=0", "exit=139"),
                    good.replace("killing process", "ignored")):
            with self.assertRaises(ValueError):
                check(bad, proof, sizes)
        with self.assertRaises(ValueError):
            check(good, [("child-fault", output.replace(b"139", b"011"))], sizes)

    def test_seccomp_requires_denials_and_a_real_signal_with_protected_calls(self):
        data = b"seccomp 4096 denials, clock unchanged, fork SIGSYS, parent intact, TRAP ucontext\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        trace = log.replace("stdout=14", f"stdout={len(data)}").replace("calls=84", "calls=4200")
        sizes = {"orb-policy": 12345}
        self.assertEqual(check(trace, [("seccomp", data)], sizes)[0]["calls"], 4200)
        for wrong in (trace.replace("enosys=0", "enosys=1"), trace.replace("exit=0", "exit=17"),
                      trace.replace("calls=4200", "calls=4096"),
                      trace + "linux: command pid=8 local_calls=4000\n"):
            with self.assertRaises(ValueError):
                check(wrong, [("seccomp", data)], sizes)
        for wrong in (data.replace(b"4096", b"4095"), data.replace(b"SIGSYS", b"SIGILL")):
            with self.assertRaises(ValueError):
                check(trace, [("seccomp", wrong)], sizes)

    def test_proc_status_needs_the_mapped_child_isolated_policy_and_surviving_snapshot(self):
        data = b"status 37:42 child, 1000:1000 parent, 2 threads, isolated policy, snapshot after join\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        trace = log.replace("stdout=14", f"stdout={len(data)}")
        sizes = {"orb-status": 12345}
        self.assertEqual(check(trace, [("proc-status", data)], sizes)[0]["pid"], 8)
        for bad in (data.replace(b"37:42", b"42:37"), data.replace(b"1000", b"1001"),
                    data.replace(b"2 threads", b"1 thread"), data.replace(b"snapshot after join", b"")):
            with self.assertRaises(ValueError):
                check(log.replace("stdout=14", f"stdout={len(bad)}"), [("proc-status", bad)], sizes)
        for bad in (trace.replace("exit=0", "exit=41"), trace.replace("enosys=0", "enosys=1"),
                    trace.replace("stderr=0", "stderr=1")):
            with self.assertRaises(ValueError):
                check(bad, [("proc-status", data)], sizes)

    def test_stack_pages_require_matching_initial_residency_and_unmodified_guest_proof(self):
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        sizes = {"orb-stack": 12345}
        for name in ["stack-cold", "stack-eager"]:
            cmd, arg, status, data, stderr = probe["CASES"][name]
            self.assertEqual((cmd, arg, status, stderr),
                             ("orb-stack", " " + name.split("-")[1], 0, 0))
            self.assertNotIn(name, probe["DEFAULT_CASES"])
            trace = log.replace("stdout=14", f"stdout={len(data)}")
            self.assertEqual(check(trace, [(name, data)], sizes)[0]["status"], 0)
            other = "stack-eager" if name == "stack-cold" else "stack-cold"
            for wrong in (probe["CASES"][other][3], b"host stack reference only\n",
                          data.replace(b"private fork", b"invalid fork"), data[:-1]):
                with self.assertRaises(ValueError):
                    check(log.replace("stdout=14", f"stdout={len(wrong)}"), [(name, wrong)], sizes)
            for bad in (trace.replace("exit=0", "exit=2"), trace.replace("enosys=0", "enosys=1"),
                        trace.replace("stderr=0", "stderr=1"), trace + trace):
                with self.assertRaises(ValueError):
                    check(bad, [(name, data)], sizes)

    def test_rusage_requires_all_checks_and_successful_native_exit(self):
        data = b"rusage cpu sleep excluded, thread, child RSS, WNOWAIT and wait4 agree\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        trace = log.replace("stdout=14", f"stdout={len(data)}")
        sizes = {"orb-cpu": 12345}
        self.assertEqual(check(trace, [("rusage", data)], sizes)[0]["status"], 0)
        self.assertNotIn("rusage", probe["DEFAULT_CASES"])
        for wrong in ("cpu sleep excluded", "child RSS", "WNOWAIT", "wait4 agree"):
            partial = data.replace(wrong.encode(), b"")
            with self.assertRaises(ValueError):
                check(log.replace("stdout=14", f"stdout={len(partial)}"), [("rusage", partial)], sizes)
        for bad in (trace.replace("exit=0", "exit=6"), trace.replace("enosys=0", "enosys=1")):
            with self.assertRaises(ValueError):
                check(bad, [("rusage", data)], sizes)

    def test_mremap_requires_all_steps_and_successful_native_exit(self):
        data = b"mremap ENOMEM intact, moved, neighbours intact, shrunk, grown, sparse PROT_NONE\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        trace = log.replace("stdout=14", f"stdout={len(data)}")
        sizes = {"orb-move": 12345}
        self.assertEqual(check(trace, [("mremap", data)], sizes)[0]["status"], 0)
        self.assertNotIn("mremap", probe["DEFAULT_CASES"])
        for wrong in (data.replace(b"moved", b"stuck"), data.replace(b"ENOMEM", b"ENOSYS"),
                      data.replace(b"sparse PROT_NONE", b"")):
            with self.assertRaises(ValueError):
                check(log.replace("stdout=14", f"stdout={len(wrong)}"), [("mremap", wrong)], sizes)
        for wrong in (trace.replace("enosys=0", "enosys=1"), trace.replace("exit=0", "exit=14"),
                      trace.replace("stderr=0", "stderr=1")):
            with self.assertRaises(ValueError):
                check(wrong, [("mremap", data)], sizes)

    def test_advice_requires_both_fork_outcomes_and_guest_key_exhaustion(self):
        data = (b"DONTFORK hole reused, DOFORK private, parent intact\n"
                b"WIPEONFORK zeroed, KEEPONFORK copied\n"
                b"POPULATE rights checked, pkey_alloc ENOSPC\n")
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        trace = log.replace("stdout=14", f"stdout={len(data)}")
        sizes = {"orb-advice": 12345}
        self.assertEqual(check(trace, [("advice", data)], sizes)[0]["status"], 0)
        self.assertNotIn("advice", probe["DEFAULT_CASES"])
        for wrong in (data.replace(b"private", b"shared"), data.replace(b"ENOSPC", b"ENOSYS"),
                      data.replace(b"zeroed", b"copied"),
                      b"host advice only, no pkey check\n", data.splitlines()[0] + b"\n"):
            with self.assertRaises(ValueError):
                check(log.replace("stdout=14", f"stdout={len(wrong)}"), [("advice", wrong)], sizes)
        for wrong in (trace.replace("enosys=0", "enosys=1"), trace.replace("exit=0", "exit=31"),
                      trace.replace("stderr=0", "stderr=1"), trace.replace("pid=8", "pid=0")):
            with self.assertRaises(ValueError):
                check(wrong, [("advice", data)], sizes)

    def test_userns_requires_actual_mapped_and_unchanged_parent_ids(self):
        data = b"userns mapped 37:42 fork exec verified parent 1000:1000 unchanged\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "stdout=14", f"stdout={len(data)}")
        sizes = {"orb-userns": 12345}
        self.assertEqual(check(log, [("userns", data)], sizes)[0]["status"], 0)
        for trace, body in ((log.replace("exit=0", "exit=19"), data),
                            (log, data.replace(b"37:42", b"37:37")),
                            (log, data.replace(b"1000:1000", b"1000:0042")),
                            (log.replace("enosys=0", "enosys=1"), data)):
            with self.assertRaises(ValueError):
                check(trace, [("userns", body)], sizes)

    def test_process_local_checks_every_result_and_a_zero_exit(self):
        data = (b"truncate and zero regrowth ok\nUnix listener accepted child 42\n"
                b"SIGCHLD and waitpid status 7\nno_new_privs inherited\nPI futex ownership transferred\n")
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "stdout=14", f"stdout={len(data)}")
        sizes = {"orb-proc": 12345}
        rows = check(log, [("process-local", data)], sizes)
        self.assertEqual(rows[0]["status"], 0)
        for trace, body in ((log.replace("exit=0", "exit=41"), data),
                            (log, data.replace(b"42", b"24")), (log, data[:-1]),
                            (log, data.replace(b"inherited", b"unrelated"))):
            with self.assertRaises(ValueError):
                check(trace, [("process-local", body)], sizes)

    def test_browser_version_requires_real_process_timing_and_one_version_line(self):
        data = b"Chromium 156.0.8078.79 \n"
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "stdout=14", f"stdout={len(data)}")
        timing = "linux: command pid=8 prepare_ms=21 run_ms=8\r\n"
        sizes = {"chromium": 12345}
        rows = check(log + timing, [("chromium", data)], sizes)
        self.assertEqual((rows[0]["prepare_ms"], rows[0]["run_ms"]), (21, 8))
        for bad in (log, log + timing * 2, log + timing.replace("pid=8", "pid=7"),
                    log + timing.replace("ms=21", "ms=24")):
            with self.assertRaises(ValueError):
                check(bad, [("chromium", data)], sizes)
        for bad in (b"Chromium 156.0", b"Chromium 156.0.0.0\nextra\n",
                    b"Chrome 156.0.8078.79\n", b"Chromium 156.0.0.0 \x01\n"):
            with self.assertRaises(ValueError):
                check(log.replace(f"stdout={len(data)}", f"stdout={len(bad)}") + timing,
                      [("chromium", bad)], sizes)

    def test_yandex_requires_its_own_version_and_timing(self):
        log = self.log.partition("native: ORBIMG command pid=9")[0]
        timing = "linux: command pid=8 prepare_ms=21 run_ms=8\r\n"
        sizes = {"yandex_browser": 12345}

        def version(data, tail=timing):
            return check(log.replace("stdout=14", f"stdout={len(data)}") + tail,
                         [("yandex", data)], sizes)

        data = b"Yandex Browser 26.12.1.2549\n"
        self.assertEqual(version(data)[0]["case"], "yandex")
        with self.assertRaises(ValueError):
            version(data, "")
        for bad in (b"Chromium 156.0.8078.79\n", b"Yandex Browser 26.12\n", data + b"x\n"):
            with self.assertRaises(ValueError):
                version(bad)

    def test_native_home_requires_original_seed_independent_write_and_shell_copy(self):
        output = probe["CASES"]["desktop-files"][3]
        boot, rows = self.log.split("\n", 1)
        record = rows.splitlines(keepends=True)[0].replace("stdout=14", f"stdout={len(output)}")
        log = boot + "\n" + record
        cases, sizes = [("desktop-files", output)], {"orb-home": 12345}
        disk = {0: {"deskseed0": b"fromshell0", "deskfile0": b"saved:fromshell0\n",
                    "deskcopy0": b"saved:fromshell0\n"}}
        row = check(log, cases, sizes, disk_files=disk)[0]
        self.assertEqual(row["desktop_files"]["deskfile0"], "saved:fromshell0\n")
        for key in disk[0]:
            bad = disk[0].copy()
            bad.pop(key)
            with self.assertRaises(ValueError):
                check(log, cases, sizes, disk_files={0: bad})
            bad[key] = b"fromshell1"
            with self.assertRaises(ValueError):
                check(log, cases, sizes, disk_files={0: bad})
        with self.assertRaises(ValueError):
            check(log, cases, sizes)
        again = log + record.replace("pid=8", "pid=9")
        with self.assertRaises(ValueError):
            check(again, cases * 2, sizes, disk_files={**disk, 1: disk[0]})
        reports = check(again, cases * 2, sizes, disk_files={
            **disk, 1: probe["desktop_files"]("desktop-files", 1)})
        self.assertEqual(reports[1]["desktop_files"]["deskcopy1"], "saved:fromshell1\n")

    def test_real_desktop_tools_require_their_own_files_and_exact_output(self):
        for label, result in (("desktop-cat", b"fromshell0"), ("desktop-gawk", b"fromshell0\n"),
                              ("desktop-child", b"writer SIGSEGV, desktop file and permissions preserved\n"),
                              ("desktop-dash", b"written\n")):
            disk = {0: probe["desktop_files"](label, 0)}
            data = [(label, result)]
            program = probe["CASES"][label][0]
            sizes = {program: 12345}
            log = self.log.partition("native: ORBIMG command pid=9")[0]
            log = log.replace("stdout=14", f"stdout={len(result)}")
            self.assertEqual(check(log, data, sizes, disk_files=disk)[0]["case"], label)
            with self.assertRaises(ValueError):
                check(log, data, sizes, disk_files={0: {}})
            with self.assertRaises(ValueError):
                check(log, [(label, result.upper())], sizes, disk_files=disk)
            if label in ("desktop-dash", "desktop-child"):
                del disk[0]["deskcopy0"]
                with self.assertRaises(ValueError):
                    check(log, data, sizes, disk_files=disk)

    def test_short_name_does_not_accidentally_execute_shell_cat_or_sdk_hello(self):
        for name in ("cat", "ls", "uname", "gawk", "hello", "jq"):
            self.assertEqual(probe["executable"](name, False), f"/pkg/{name}.orbimg")
            expected = f"run {name}" if name in ("cat", "ls", "uname") else name
            self.assertEqual(probe["executable"](name, True), expected)

    def test_spawn_requires_a_reaped_child_and_no_unsupported_clone3(self):
        message = b"spawn ENOENT reaped private shared exec verified\n"
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "stdout=14", f"stdout={len(message)}")
        sizes = {"orb-spawn": 12345}
        self.assertEqual(check(log, [("spawn", message)], sizes)[0]["case"], "spawn")
        with self.assertRaises(ValueError):
            check(log.replace("enosys=0", "enosys=1"), [("spawn", message)], sizes)
        for wrong in (b"missing program returned 0, expected ENOENT\n",
                      message.replace(b"shared", b"copied")):
            with self.assertRaises(ValueError):
                check(log.replace(f"stdout={len(message)}", f"stdout={len(wrong)}"),
                      [("spawn", wrong)], sizes)

    def test_same_root_replies_must_belong_to_one_preempted_process(self):
        data = probe["CASES"]["calls"][3]
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "calls=84", "calls=65580").replace("stdout=14", f"stdout={len(data)}")
        fixture = [("calls", data)]
        sizes = {"orb-call": 12345}
        local = "linux: command pid=8 local_calls=64520\r\n"
        self.assertNotIn("local_calls", check(log, fixture, sizes)[0])
        self.assertEqual(check(log + local, fixture, sizes, True)[0]["local_calls"], 64520)
        for sample in [log, log + local * 2, log + local.replace("=8 ", "=1 "),
                       log + local.replace("64520", "65580"), log + local.replace("64520", "1"),
                       log.replace("timers=2", "timers=0") + local,
                       log.replace("65580", "65540") + local]:
            with self.assertRaises(ValueError):
                check(sample, fixture, sizes, True)

    def test_wall_measures_direct_replies_and_requires_real_time_preemption(self):
        data = probe["CASES"]["wall"][3]
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "calls=84", "calls=32831").replace("stdout=14", f"stdout={len(data)}")
        fixture = [("wall", data)]
        sizes = {"orb-wall": 12345}
        local = "linux: command pid=8 local_calls=32257\r\n"
        self.assertNotIn("local_calls", check(log, fixture, sizes)[0])
        self.assertEqual(check(log + local, fixture, sizes, True)[0]["local_calls"], 32257)
        for sample in [log, log + local.replace("32257", "30999"),
                       log.replace("timers=2", "timers=0") + local,
                       log.replace("32831", "32769") + local]:
            with self.assertRaises(ValueError):
                check(sample, fixture, sizes, True)

    def test_direct_clock_selection_includes_fine_clock_and_rejects_unrelated_cases(self):
        from contextlib import redirect_stderr
        from io import StringIO
        args = ["--out", "clock-test", "--require-local", "--cases"]
        for selected in (["precision"], ["calls"], ["wall"], ["advice", "precision"]):
            options = probe["parse_args"](args + selected)
            self.assertEqual(options.cases, selected)
            self.assertTrue(options.require_local)
        with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as exit_info:
            probe["parse_args"](args + ["advice"])
        self.assertEqual(exit_info.exception.code, 2)

    def test_precision_measures_direct_replies_and_requires_real_time_preemption(self):
        data = probe["CASES"]["precision"][3]
        log = self.log.partition("native: ORBIMG command pid=9")[0].replace(
            "calls=84", "calls=12361").replace("stdout=14", f"stdout={len(data)}")
        fixture = [("precision", data)]
        sizes = {"orb-fine-clock": 12345}
        local = "linux: command pid=8 local_calls=11990\r\n"
        self.assertNotIn("local_calls", check(log, fixture, sizes)[0])
        self.assertEqual(check(log + local, fixture, sizes, True)[0]["local_calls"], 11990)
        for sample in [log, log + local.replace("11990", "11499"),
                       log.replace("timers=2", "timers=0") + local,
                       log.replace("12361", "12288") + local]:
            with self.assertRaises(ValueError):
                check(sample, fixture, sizes, True)

    def test_requires_matching_process_counters_and_independent_redirects(self):
        rows = check(self.log, self.runs, self.sizes)
        self.assertEqual([r["case"] for r in rows], ["hello", "streams"])
        self.assertEqual(rows[1]["elapsed_ms"], 52)
        for log in [
            self.log + self.log, self.log + "native: ORBIMG command pid=",
            self.log + "desktop: load elf pid=7", self.log + "native: ORBIMG console bytes=42",
            self.log + "Exception Type", self.log + "unowned frame", self.log + "[app] elf:",
            self.log.replace("pid=9", "pid=8"), self.log.replace("exit=7", "exit=0"),
            self.log.replace("sdk=0", "sdk=1"), self.log.replace("network=offline", "network=tcp"),
            self.log.replace("stdout=14", "stdout=15"), self.log.replace("stderr=4", "stderr=0"),
            self.log.replace("calls=84", "calls=0"), self.log.replace("enosys=0", "enosys=1"),
            self.log.replace("bytes=12345", "bytes=12346"),
        ]:
            with self.assertRaises(ValueError):
                check(log, self.runs, self.sizes)
        for bad in (b"bad\ngood\n", b"fake\n", b"good"):
            with self.assertRaises(ValueError):
                check(self.log, [self.runs[0], ("streams", bad)], self.sizes)

    def test_fixed_command_requires_the_right_main_member_and_absolute_address(self):
        import struct
        header = bytearray(128)
        struct.pack_into("<II4s8sI", header, 16, 4, 8000, b"gawk", b"ORBIMG\x03\x01", 0x407e70)
        struct.pack_into("<I", header, 68, 0x400000)
        fixed = probe["fixed_primary"]
        self.assertEqual(fixed(header, "gawk"), 0x400000)
        for pos, value in [(16, 1), (20, 0), (24, 0), (28, 0), (36, 0), (68, 0), (68, 0x400001),
                           (68, 0x500000), (68, 0x100000), (36, 160 << 20)]:
            bad = bytearray(header)
            struct.pack_into("<I", bad, pos, value)
            with self.assertRaises(ValueError):
                fixed(bad, "gawk")
        with self.assertRaises(ValueError):
            fixed(header[:81], "gawk")

    def test_correct_length_alone_does_not_confirm_a_version(self):
        self.sizes["bc"] = self.sizes["hello"]
        log = "\n".join(self.log.splitlines()[:2]) + "\n"
        data = b"bc 1.07.1\nCopyright Free Software Foundation\n"
        log = log.replace("stdout=14", f"stdout={len(data)}")
        rows = check(log, [("bc", data)], self.sizes)
        self.assertEqual(rows[0]["case"], "bc")
        for bad in (data.replace(b"bc", b"xx"), data.replace(b"Free", b"Fake")):
            with self.assertRaises(ValueError):
                check(log, [("bc", bad)], self.sizes)
