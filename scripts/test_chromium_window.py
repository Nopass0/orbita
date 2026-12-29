"""Host checks for the native Chromium window diagnostic. Never launch QEMU."""
import contextlib
from io import StringIO
import json
from pathlib import Path
import runpy
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).parent))
import chromium_document as document
from orbita_disk import create

probe = runpy.run_path(str(Path(__file__).with_name("qemu-chromium-window.py")))
check = probe["check"]
BOOT = ("Orbita OS: UEFI entry reached\r\n"
        "native: ORBIMG command pid=5 bytes=381020499 sdk=0 network=offline exit=0 "
        "calls=1201 timers=1340 enosys=0 stdout=24 stderr=0 elapsed_ms=4912\r\n"
        "linux: command pid=5 prepare_ms=2242 run_ms=2500\r\n")
START = ("desktop: load wayland pid=7 mapping+image=3ms sdk_pages=0\r\n"
         "linux: Wayland mapped private root sdk=0 network=offline name=chromium elapsed_ms=1200\r\n")
FIRST = ("linux: Wayland desktop decorations negotiated\r\n"
         "linux: Wayland view presented 960x600 elapsed_ms=5432\r\n"
         "linux: Wayland first elapsed_ms=5432 calls=1314 timers=477 enosys=0 clients=1 "
         "protocol_errors=0 frames=1 releases=0 notices=0 last=none\r\n"
         "desktop: native window opened wayland pid=7 mount_ms=5434\r\n")
STOP = ("linux: Wayland stop elapsed_ms=8090 calls=1502 timers=666 enosys=0 clients=1 "
        "protocol_errors=0 frames=4 releases=0 notices=0 last=none\r\n"
        "linux: Wayland frame costs stop turns=256 active_ms=4567 copy_ms=24 commits=4 "
        "replaced=0 reused=3 bytes=9216000 copied_bytes=9216000 partial_commits=0\r\n"
        "desktop job wayland exit=0 slices=258 pid=7 ap_ticks=0 ap_calls=0\r\n")
FOOTER = "wayland exit=134 slices=87 pid=7 ap_ticks=0 ap_calls=0"
EXIT = ("linux: Wayland stop elapsed_ms=4040 calls=1280 timers=400 enosys=1 clients=0 "
        "protocol_errors=0 frames=0 releases=0 notices=0 last=none\r\n"
        "linux: Wayland stop missing nr=317 calls=1\r\n"
        f"desktop job {FOOTER}\r\n")
LOG = BOOT + START + FIRST + STOP
CONTROL = {"version": {"number": "156.0.8078.79"}, "launch_verified": True}
PROOF = dict(CONTROL, scanout={"visible": True}, close_sent=True, closed_fraction=.41)


class ChromiumChecks(unittest.TestCase):
    def test_unprimed_window_must_read_the_image_before_any_control(self):
        header, control = BOOT.split("native:", 1)
        control = "native:" + control
        transfer = "packages: read on demand bytes=381020499 cluster=90\r\n"
        steps = ("linux: Wayland file bytes=381020499 max_bytes=524288 slices=727 "
                 "read_us=46000 max_us=224\r\n")
        start = START.replace("linux: Wayland mapped", transfer + steps + "linux: Wayland mapped")
        cold = dict(PROOF, window_first=True, window_bytes=381020499)
        window = start + FIRST + STOP
        log = header + window + transfer + control
        self.assertTrue(check(log, cold)["passed"])
        self.assertFalse(check(log, PROOF)["passed"])
        for wrong in (BOOT + window, header + transfer + window + control,
                      header + start + FIRST + control + STOP,
                      header + window + control.replace("381020499", "381020500")):
            self.assertEqual(check(wrong, cold)["reason"], "window_not_first")
        for bad in (log.replace(steps, ""), log.replace(transfer, ""),
                    log.replace(steps, steps * 2), log.replace(transfer, transfer * 2)):
            self.assertEqual(check(bad, cold)["reason"], "invalid_window_read")
        self.assertEqual(check(log, dict(cold, window_bytes=None))["reason"], "window_image_not_verified")
        self.assertEqual(check(header + window, cold)["reason"], "version_not_verified")
        self.assertEqual(check(log, dict(cold, version={"case": "yandex"}))["reason"],
                         "wrong_version_probe")
        timeout = dict(cold)
        del timeout["version"]
        self.assertEqual(check(header + start, timeout)["reason"], "timeout_before_wayland")

    def test_document_requires_the_exact_page_two_colours_and_a_real_click(self):
        header, control = BOOT.split("native:", 1)
        transfer = "packages: read on demand bytes=381020499 cluster=90\r\n"
        steps = ("linux: Wayland file bytes=381020499 max_bytes=524288 slices=727 "
                 "read_us=46000 max_us=224\r\n")
        start = START.replace("linux: Wayland mapped", transfer + steps + "linux: Wayland mapped")
        log = header + start + FIRST + STOP + transfer + "native:" + control
        proof = dict(PROOF, window_first=True, window_bytes=381020499, renderer_test=True,
                     diagnostic_jitless=True, url=document.URL,
                     document=dict(clicked=True, initial=.95, after=1., response_ms=1400))
        self.assertEqual(check(log, proof)["reason"], "document_verified")
        self.assertEqual(check(log, dict(proof, recording_truncated=True))["reason"],
                         "recording_budget_exceeded")
        for wrong in (dict(proof, document=None), dict(proof, url="about:blank"),
                      dict(proof, url=document.URL + "#other")):
            self.assertEqual(check(log, wrong)["reason"], "document_not_verified")
        for key, bad in (("clicked", 1), ("clicked", False), ("initial", True),
                         ("initial", float("nan")), ("after", .94999), ("after", 1.1),
                         ("response_ms", 0), ("response_ms", True), ("response_ms", 180_001)):
            page = dict(proof["document"])
            page[key] = bad
            self.assertEqual(check(log, dict(proof, document=page))["reason"],
                             "document_not_verified")
        self.assertFalse(check(LOG, dict(proof, window_first=False))["passed"])
        self.assertFalse(check(log.replace("frames=4", "frames=1").replace("reused=3", "reused=0"),
                               proof)["passed"])

    def test_document_samples_the_interior_and_rejects_truncated_captures(self):
        from urllib.parse import unquote
        self.assertEqual(unquote(document.URL), "data:text/html," + document.BODY)
        self.assertFalse(set(" ;&|><'") & set(document.URL))
        rgb = bytearray(1920 * 1080 * 3)
        for y in range(430, 740):
            i = 3 * (y * 1920 + 600)
            rgb[i:i + 720 * 3] = bytes(document.INITIAL) * 720
        initial = (1920, 1080, rgb)
        self.assertEqual(document.coverage(initial, document.INITIAL), 1.)
        self.assertEqual(document.coverage(initial, document.CLICKED), 0.)
        for wrong in ((1920, 1080, b""), (1280, 720, rgb), (1920, 1080, rgb[:-1])):
            with self.assertRaisesRegex(ValueError, "capture"):
                document.coverage(wrong, document.INITIAL)

    def test_window_first_does_not_run_version_until_the_window_job_has_exited(self):
        exercise = probe["exercise"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            serial = root / "serial.log"
            serial.write_text(BOOT.partition("native:")[0])
            keys = []

            def typed(line, send):
                keys.append(line)
                if line == "sh launch":
                    serial.write_text(serial.read_text() + START + EXIT)
                if line == "chromium --version > version":
                    self.assertIn(FOOTER, serial.read_text())
                    serial.write_text(serial.read_text() + "native:" + BOOT.partition("native:")[2])

            def guest(path, name):
                return {"version": b"Chromium 156.0.8078.79 \n", "launch": probe["LAUNCH"].encode(),
                        "reason": FOOTER.encode()}[name]

            def noop(*args, **kwargs):
                pass

            env = dict(wait_ready=noop, wait_for_gui_cycles=noop, type_console_text=typed,
                       disk_sync_count=noop, wait_for_disk_sync=noop)
            proof = {"window_first": True, "browser": "chromium", "record_window": True}
            with patch.dict(exercise.__globals__, gui=env, redirect=guest,
                            actions=lambda *args: (noop, None, noop, None)), contextlib.redirect_stdout(StringIO()):
                with self.assertRaisesRegex(ValueError, "inspected package"):
                    exercise(None, root, root, None, proof=proof, sizes={})
                exercise(None, root, root, None, proof=proof, sizes={"chromium": 381020499})
            self.assertEqual(keys, [f"echo {probe['LAUNCH']} > launch", "sh launch",
                                    "jobs > reason", "chromium --version > version"])
            self.assertEqual(proof["version"]["number"], "156.0.8078.79")

    def test_window_file_read_has_version_size_and_its_own_device_transfer(self):
        read = ("packages: read on demand bytes=381020499 cluster=90\r\n"
                "linux: Wayland file bytes=381020499 max_bytes=524288 slices=727 "
                "read_us=46000 max_us=224\r\n")
        log = LOG.replace("linux: Wayland mapped", read + "linux: Wayland mapped")
        row = check(log, PROOF)
        self.assertTrue(row["passed"])
        self.assertEqual(row["file_read"]["max_us"], 224)
        for bad in (log.replace("381020499", "381020488", 1), log.replace(read, read * 2),
                    log.replace("slices=727", "slices=726"), read + LOG, LOG + read):
            self.assertEqual(check(bad, PROOF)["reason"], "invalid_window_read")

    def test_display_errors_are_classified_without_publishing_diagnostic_text(self):
        log = LOG.replace("protocol_errors=0", "protocol_errors=1")
        for reason, expected in [
            ("buffer has no complete readable shared mapping", "shm_peer_range"),
            ("buffer still mapped by another process", "shm_peer_required"),
            ("unsupported shared buffer geometry or format", "shm_geometry"),
            ("arbitrary /private/file", "unclassified"),
        ]:
            row = check(log.replace("last=none", f"last={reason}"), PROOF)
            self.assertEqual(row["reason"], "wayland_protocol_error")
            self.assertEqual(row["protocol_category"], expected)
            self.assertNotIn(reason, str(row))
            self.assertFalse(row["passed"])

    def test_peer_snapshots_are_bounded_and_belong_to_this_window(self):
        first = "linux: Wayland peer snapshots first commits=1\r\n"
        last = "linux: Wayland peer snapshots stop commits=3\r\n"
        run = "linux: Wayland peer snapshots running commits=2\r\n"
        log = LOG.replace("desktop: native window", first + "desktop: native window")
        log = log.replace("desktop job wayland", last + "desktop job wayland").replace(
            "linux: Wayland stop ", run + "linux: Wayland stop ")
        self.assertEqual(check(log, PROOF)["peer_commits"], 3)
        self.assertTrue(check(log, PROOF)["passed"])
        for broken in [log.replace(last, ""), log.replace(last, 2 * last),
                       log.replace(last, last + run), log.replace(last, last.replace("=3", "=5")),
                       log.replace(run, run.replace("=2", "=xyz")), log.replace(first, 2 * first),
                       log.replace(run, run.replace("=2", "=4"))]:
            self.assertEqual(check(broken, PROOF)["reason"], "invalid_peer_snapshots")

    def test_checked_window_pages_keep_initial_and_faulted_counts_separate(self):
        first = "linux: Wayland pages mapped images=1 deferred=4194304 populated=8192 reads=0 fetches=0\r\n"
        later = "linux: Wayland pages stop images=2 deferred=8388608 populated=262144 reads=4 fetches=1\n"
        log = BOOT + START + first + FIRST + later + STOP
        row = check(log, PROOF)
        self.assertTrue(row["passed"])
        self.assertEqual(row["window_pages"]["mapped"]["populated"], 8192)
        self.assertEqual(row["window_pages"]["stop"]["images"], 2)
        for bad in (log.replace("reads=0", "reads=1"), log.replace("populated=262144", "populated=4096"),
                    log + later, log.replace(first, ""), log.replace("pages mapped", "pages first"),
                    log.replace("images=1", "images=2"), log.replace("populated=8192", "populated=8191")):
            self.assertEqual(check(bad, PROOF)["reason"], "invalid_command_paging")

    def test_only_a_displayed_cleanly_closed_window_passes(self):
        row = check(LOG, PROOF)
        self.assertTrue(row["passed"])
        self.assertTrue(row["window_shown"])
        self.assertEqual((row["pid"], row["first_ms"], row["frames"]), (7, 5432, 4))
        for log in (BOOT, BOOT + START, BOOT + START + FIRST, BOOT + START + STOP,
                    LOG + FIRST, LOG + START, LOG + STOP, LOG + BOOT, LOG + "PANIC:",
                    LOG + "desktop: load browser pid=4", LOG + "desktop: load elf pid=11",
                    BOOT + FIRST + START + STOP, BOOT + START + STOP + FIRST):
            with self.subTest(log=log):
                self.assertFalse(check(log, PROOF)["passed"])
        for before, after in (
            ("sdk_pages=0", "sdk_pages=1"), ("name=chromium", "name=weston-clickdot"),
            ("network=offline", "network=tcp"), ("frames=1", "frames=0"),
            ("clients=1", "clients=0"), ("calls=1314", "calls=0"),
            ("protocol_errors=0", "protocol_errors=1"), ("last=none", "last=bad frame"),
            ("wayland exit=0", "wayland exit=139"), ("pid=7 mount_ms", "pid=6 mount_ms"),
            ("slices=258 pid=7", "slices=258 pid=3"), ("960x600", "50x20"),
            ("frames=4", "frames=11"), ("copied_bytes=9216000", "copied_bytes=0"),
            ("bytes=9216000", "bytes=900"), ("elapsed_ms=1200", "elapsed_ms=6000"),
            ("reused=3", "reused=30"), ("replaced=0", "replaced=12"),
            ("partial_commits=0", "partial_commits=2"),
            ("copied_bytes=9216000", "copied_bytes=9215999"),
        ):
            with self.subTest(before=before):
                self.assertFalse(check(LOG.replace(before, after), PROOF)["passed"])
        for changes in ({"launch_verified": False}, {"scanout": {"visible": False}},
                        {"close_sent": False}, {"closed_fraction": .003}):
            self.assertFalse(check(LOG, dict(PROOF, **changes))["passed"])

    def test_yandex_requires_matching_control_and_program(self):
        proof = dict(PROOF, browser="yandex", version={"case": "yandex", "number": "26.12.1.2549"})
        log = LOG.replace("name=chromium", "name=yandex_browser")
        self.assertTrue(check(log, proof)["passed"])
        self.assertFalse(check(LOG, proof)["passed"])
        self.assertFalse(check(log, PROOF)["passed"])
        self.assertFalse(check(log, dict(PROOF, browser="yandex"))["passed"])
        self.assertFalse(check(log, dict(proof, browser="untrusted"))["passed"])

    def test_page_fault_access_codes_are_bounded_and_do_not_report_addresses(self):
        def sample(code, ring="2b", rest=""):
            line = (f"Orbita OS FAULT: #PF page fault rip=0xabcd cr2=0x8765 err=0x{code:x} "
                    f"cs=0x{ring} rsp=0x76543210{rest}\r\n"
                    "Orbita OS: user-mode fault - killing process, kernel continues\r\n")
            return check(BOOT + START + FIRST + line + STOP, PROOF)

        for err, access in ((4, "read"), (6, "write"), (20, "execute")):
            for present, cause in enumerate(("not_present", "protection")):
                row = sample(err + present)
                self.assertFalse(row["passed"])
                self.assertEqual(row["last_fault"], "page_fault")
                self.assertEqual(row["page_fault_class"], {"access": access, "cause": cause})
                self.assertNotIn("0x", json.dumps(row))
        for row in (sample(2), sample(12), sample(22), sample(0x84), sample(4, "8"),
                    sample(6, rest=" ignored"), sample(0x104)):
            self.assertFalse(row["passed"])
            self.assertNotIn("page_fault_class", row)
            self.assertNotIn("0x", json.dumps(row))

    def test_user_faults_after_mapping_have_fixed_categories_without_registers(self):
        fault = ("Orbita OS FAULT: #GP general protection rip=0xDEAD err=0x1a cs=0x2b rsp=0xCAFE\r\n"
                 "Orbita OS: user-mode fault - killing process, kernel continues\r\n")
        self.assertTrue(check(fault + LOG, PROOF)["passed"])
        row = check(BOOT + START + fault + EXIT, CONTROL)
        self.assertEqual((row["stage"], row["last_fault"], row["user_faults"]),
                         ("mapped", "general_protection_idt3", 1))
        self.assertNotIn("0x", json.dumps(row))
        self.assertFalse(row["window_shown"])
        row = check(BOOT + START + FIRST + fault + STOP, PROOF)
        self.assertEqual((row["reason"], row["stage"]), ("user_fault", "closed"))
        self.assertTrue(row["window_shown"])
        self.assertFalse(row["passed"])

    def test_breakpoint_proof_requires_one_final_private_counter_and_real_returns(self):
        stats = "linux: Wayland breakpoints stop frames=2 restored=2 terminated=0 invalid=0\r\n"
        flags = dict(PROOF, breakpoint_diagnostics=True)
        log = LOG.replace("desktop job", stats + "desktop job")
        row = check(log, flags)
        self.assertTrue(row["passed"])
        self.assertEqual(row["breakpoint_activity"], dict(frames=2, restored=2, terminated=0, invalid=0))
        self.assertNotIn("stop_source", row)
        self.assertTrue(check(log.replace(
            "frames=2 restored=2", "frames=0 restored=0"), flags)["passed"])
        for bad in (LOG, stats + LOG, LOG + stats, log.replace(stats, stats * 2),
                    LOG.replace("linux: Wayland stop", stats + "linux: Wayland stop"),
                    log.replace("restored=2", "restored=3"), log.replace("invalid=0", "invalid=00"),
                    log.replace("terminated=0", "terminated=private/path"),
                    log.replace("restored=2", "restored=" + "9" * 20)):
            result = check(bad, flags)
            self.assertFalse(result["passed"])
            self.assertEqual(result["reason"], "invalid_breakpoint_activity")
            self.assertNotIn("private/path", json.dumps(result))
        for wrong in (log.replace("restored=2", "restored=1"), log.replace("invalid=0", "invalid=1"),
                      log.replace("terminated=0", "terminated=1")):
            self.assertEqual(check(wrong, flags)["reason"], "breakpoint_not_restored")
        crashed = log.replace("wayland exit=0", "wayland exit=133").replace("restored=2", "restored=0")
        report = check(crashed, dict(flags, close_sent=False))
        self.assertFalse(report["passed"])
        self.assertEqual(report["reason"], "window_disappeared")
        self.assertEqual(report["breakpoint_activity"]["restored"], 0)

    def test_last_write_preserves_the_order_and_categories_of_the_existing_window_summary(self):
        stats = "linux: Wayland breakpoints stop frames=1 restored=1 terminated=0 invalid=0\r\n"
        site = ("linux: Wayland trap-origin stop role=Main sigtrap=Handler/Unblocked"
                " calls M262 M14x2 M1 errors W141/13 stderr=Before"
                " last_write=Latest/Write/Error/Dbus/Denied self_posts=1\r\n")
        log = LOG.replace("desktop job", stats + site + "desktop job")
        flags = dict(PROOF, breakpoint_diagnostics=True)
        data = (f"stderr  [WARNING:wayland_display.cc(2)] private\n"
                f"stderr  [ERROR:unknown.cc(9)] private\n{FOOTER}").encode()
        flags["stderr_category"] = probe["diagnostic"](BOOT + START + EXIT, data, flags)
        row = check(log, flags)
        self.assertTrue(row["passed"])
        self.assertEqual(row["stderr_category"], "wayland_display")
        self.assertEqual(row["stderr_diagnostics"], [
            dict(category="wayland_display", severity="warning", check_failed=False),
            dict(category="unclassified", severity="error", check_failed=False)])
        self.assertEqual(row["trap_origin"]["last_write"], dict(
            writer="Latest", call="write", record="Log", severity="error", source="Dbus", reason="Denied"))
        self.assertNotIn("private", json.dumps(row))
        self.assertEqual(row["trap_origin"]["group_calls"], ["M262", "M14x2", "M1"])
        self.assertEqual(row["trap_origin"]["group_errors"], ["W141/13"])
        crashed = log.replace("wayland exit=0", "wayland exit=133")
        failed = check(crashed, dict(flags, close_sent=False))
        self.assertFalse(failed["passed"])
        self.assertEqual(failed["reason"], "window_disappeared")
        self.assertEqual(failed["trap_origin"], row["trap_origin"])

    def test_last_stderr_write_validates_the_source_call_and_the_complete_vocabulary(self):
        stats = "linux: Wayland breakpoints stop frames=1 restored=1 terminated=0 invalid=0\r\n"
        site = ("linux: Wayland trap-origin stop role=ChildWorker sigtrap=Handler/Unblocked"
                " calls C1 T20x2 errors stderr=Before last_write=Latest/Writev/Error/Ipc/Pipe self_posts=0\r\n")
        flags = dict(PROOF, breakpoint_diagnostics=True)
        log = LOG.replace("desktop job", stats + site + "desktop job")
        marker = "Latest/Writev/Error/Ipc/Pipe"
        report = check(log, flags)
        self.assertTrue(report["passed"])
        self.assertEqual(report["trap_origin"]["last_write"]["call"], "writev")
        for writer in ("Latest", "Earlier", "Sibling", "Process"):
            for shape in ("Blank", "Clipped", "Fragment", "Opaque"):
                row = check(log.replace(marker, f"{writer}/Writev/{shape}"), flags)
                self.assertEqual(row["trap_origin"]["last_write"], dict(writer=writer, call="writev", record=shape))
        for value in ("Latest/Write/Opaque", "Latest/Writev/Error/private/Pipe", "Latest/Writev/Warning",
                      "Latest/Writev/Error/Ipc/private", "Latest/Writev/Error/Ipc/Pipe/more", "Latest/Writev",
                      "Latest/Writev/Error/Ipc/32", "private/Writev/Opaque", "Latest/File/Opaque",
                      "Latest/Writev/Opaque last_write=Latest/Writev/Opaque", "Latest/Writev/private", ""):
            row = check(log.replace(marker, value), flags)
            self.assertEqual(row["reason"], "invalid_breakpoint_activity")
            self.assertNotIn("private", json.dumps(row))
            self.assertNotIn("trap_origin", row)
        for old, new in (("T20x2", "C20"), ("T20x2", "T20/9"), ("T20x2", "T10"),
                         ("stderr=Before ", ""), ("stderr=Before", "stderr=Empty")):
            self.assertEqual(check(log.replace(old, new), flags)["reason"], "invalid_breakpoint_activity")

    def test_first_cpu_breakpoint_never_exports_registers_or_other_group_calls(self):
        stats = "linux: Wayland breakpoints stop frames=1 restored=1 terminated=0 invalid=0\r\n"
        site = ("linux: Wayland trap-origin stop role=ChildWorker sigtrap=Handler/Unblocked"
                " calls C1 T101/38x2 errors T101/38x2 self_posts=1\r\n")
        flags = dict(PROOF, breakpoint_diagnostics=True)
        log = LOG.replace("desktop job", stats + site + "desktop job")
        row = check(log, flags)
        self.assertTrue(row["passed"])
        self.assertEqual(row["trap_origin"], dict(role="ChildWorker", disposition="Handler",
                         blocked=False, group_calls=["C1", "T101/38x2"], group_errors=["T101/38x2"],
                         family_self_posts=1))
        report = check(log.replace(site, site.replace("ChildWorker", "Main").replace(
            "C1 T101/38x2 errors T101/38x2", "M3 errors")), flags)
        self.assertEqual(report["trap_origin"]["group_calls"], ["M3"])
        for stage in ("Before", "Empty"):
            marked = log.replace("self_posts=", f"stderr={stage} self_posts=")
            current = check(marked, flags)
            self.assertTrue(current["passed"])
            self.assertEqual(current["trap_origin"]["window_stderr"], stage)
        for stage in ("Private", "/home/private/name", "Before stderr=Before", "before", ""):
            rejected = check(log.replace("self_posts=", f"stderr={stage} self_posts="), flags)
            self.assertEqual(rejected["reason"], "invalid_breakpoint_activity")
            self.assertNotIn("private", json.dumps(rejected))
        for old, new in (("ChildWorker", "Worker"), ("C1 ", "M1 "), ("C1 ", "C512 "),
                         ("T101/38", "T101/134"), ("errors T101/38x2", "errors T101"),
                         ("Handler", "/private/handler"), ("Unblocked", "0x1234"),
                         ("self_posts=1", "self_posts=01"), ("C1 ", "C1 " * 10)):
            bad = check(log.replace(site, site.replace(old, new)), flags)
            self.assertEqual(bad["reason"], "invalid_breakpoint_activity")
            self.assertNotIn("trap_origin", bad)
            self.assertNotIn("/private/", json.dumps(bad))
        for bad in (site + log, log + site, log.replace(stats, ""), log.replace(site, site * 2),
                    log.replace(stats + site, site + stats),
                    log.replace("frames=1 restored=1", "frames=0 restored=0")):
            self.assertEqual(check(bad, flags)["reason"], "invalid_breakpoint_activity")

    def test_faulted_child_cannot_be_hidden_by_a_normal_parent_exit(self):
        first = "linux: Wayland child faults first groups=1\r\n"
        stop = "linux: Wayland child faults stop groups=2\r\n"
        log = LOG.replace("desktop: native window", first + "desktop: native window").replace(
            "desktop job", stop + "desktop job")
        row = check(log, PROOF)
        self.assertEqual((row["child_faults"], row["stage"], row["reason"]), (2, "closed", "child_fault"))
        self.assertTrue(row["window_shown"])
        self.assertFalse(row["passed"])
        self.assertEqual(check(log, CONTROL)["stage"], "presented")
        self.assertEqual(check(log.replace("wayland exit=0", "wayland exit=139"), PROOF)["stage"], "visible")
        for malformed in (log + stop, first + LOG, log.replace(first, first * 2),
                          log.replace("groups=1", "groups=3"), log.replace("groups=2", "groups=0"),
                          log.replace("faults stop", "faults running"), log.replace("groups=2", "groups=no")):
            self.assertEqual(check(malformed, PROOF)["reason"], "invalid_child_faults")

    def test_child_lookups_are_bounded_and_never_copy_arbitrary_file_text(self):
        child = "linux: Wayland child faults stop groups=1\r\n"
        label = "linux: Wayland first child fault lookups="
        events = "Open/Proc,Metadata/TaskList,Access/Other"
        def result(text, count=child):
            return check(LOG.replace("desktop job", count + label + text + "\r\ndesktop job"), PROOF)
        row = result(events)
        self.assertEqual(row["child_lookups"], events.split(","))
        self.assertFalse(row["passed"])
        self.assertNotIn("child_lookups", result(events, ""))
        for payload in ("Open/private", "Open/Proc,Access/Other\x00private",
                        events + "\r\n" + label + events, ",".join(["Open/Proc"] * 9)):
            row = result(payload)
            self.assertNotIn("child_lookups", row)
            self.assertNotIn("private", json.dumps(row))
            self.assertFalse(row["passed"])

    def test_only_the_first_faults_fixed_capset_denial_labels_are_retained(self):
        child = "linux: Wayland child faults stop groups=1\r\n"
        label = "linux: Wayland first child fault lookups="
        def result(text, count=child):
            return check(LOG.replace("desktop job", count + label + text + "\r\ndesktop job"), PROOF)
        for kind in ("SysAdminOnly", "SysChrootOnly", "OtherBits", "OtherTask"):
            payload = f"Metadata/TaskList capset_denied={kind}"
            row = result(payload)
            self.assertEqual(row["child_capset_denied"], kind)
            self.assertEqual(row["child_lookups"], ["Metadata/TaskList"])
            self.assertFalse(row["passed"])
            self.assertNotIn("child_capset_denied", result(payload, ""))
        row = result("none capset_denied=OtherTask")
        self.assertNotIn("child_lookups", row)
        self.assertEqual(row["child_capset_denied"], "OtherTask")
        for payload in ("none capset_denied=private", "none capset_denied=SysAdminOnly private",
                        "none capset_denied=OtherTask capset_denied=OtherBits",
                        "none capset_denied=OtherTask\r\n" + label + "none capset_denied=OtherBits"):
            row = result(payload)
            self.assertNotIn("child_capset_denied", row)
            self.assertNotIn("private", json.dumps(row))

    def test_wait_samples_are_bounded_and_never_substitute_for_a_document(self):
        sample = ("linux: Wayland tasks first groups=2"
                  " group=Primary calls=11 main_calls=3 recent W444/38 M202 M47 errors W444/38"
                  " main=Futex deadline=0 ready=1 futex=1 poll=0 epoll=0 read=0 write=0"
                  " child=0 signal=0 sleep=0 other=0 timed=0"
                  " group=PrivateInit calls=27 main_calls=4 recent C232 T47/11 errors T47/11"
                  " main=Epoll deadline=1 ready=0 futex=0 poll=0 epoll=1 read=1 write=0"
                  " child=0 signal=0 sleep=0 other=0 timed=1\r\n")
        first = FIRST.replace("desktop: native window", sample + "desktop: native window")
        running = FIRST.splitlines(keepends=True)[2].replace("Wayland first", "Wayland running")
        # Keep old eight-group recordings readable. A truncated long
        # record must never fall back to the old sample limit.
        lead, last = sample.rstrip().split(" group=PrivateInit")
        child_record = " group=PrivateInit" + last

        def expand(groups, count, suffix=" limit=24"):
            line = lead.replace("groups=2", f"groups={groups}{suffix}") + child_record * (count - 1)
            return check(BOOT + START + first.replace(sample, line + "\r\n") + STOP, PROOF)
        for groups, count, suffix in [(15, 15, " limit=24"), (15, 8, ""), (128, 24, " limit=24")]:
            data = expand(groups, count, suffix)["task_activity"][0]
            self.assertEqual((data["groups"], len(data["samples"])), (groups, count))
        for groups, count, suffix in [(15, 8, " limit=24"), (15, 15, ""), (129, 24, " limit=24"),
                                      (128, 25, " limit=24"), (15, 15, " limit=15")]:
            self.assertNotIn("task_activity", expand(groups, count, suffix))
        series = "".join(running.replace("5432", str(t)) + sample.replace("tasks first", "tasks running")
                         for t in range(6000, 6006))
        row = check(BOOT + START + first + series + STOP, PROOF)
        self.assertEqual([s["elapsed_ms"] for s in row["task_activity"]], [5432, 6004, 6005])
        parent, child = row["task_activity"][0]["samples"]
        self.assertEqual((parent["main"], parent["recent"]), ("Futex", ["W444/38", "M202", "M47"]))
        self.assertEqual((child["main"], child["main_calls"], child["timed"]), ("Epoll", 4, 1))
        self.assertFalse(check(BOOT + START + first + STOP, CONTROL)["passed"])
        self.assertNotIn("task_activity", check(BOOT + START + first + STOP + sample, PROOF))
        for before, after in (
            ("groups=2", "groups=1"), ("groups=2", "groups=129"), ("first groups", "running groups"),
            ("Primary", "Outer"), ("PrivateInit", "secret"), ("M202", "C202"), ("T47/11", "T47/136"),
            ("C232", "C999"), ("M202", "M202x1"), ("errors W444/38", "errors W444"),
            ("main_calls=4", "main_calls=40"), ("calls=27", "calls=4294967296"),
            ("Epoll", "GuestName"), ("epoll=1", "epoll=0"), ("timed=1", "timed=2"),
            ("deadline=0", "deadline=1"), ("T47/11", "private:/url"), ("T47/11", "0xDEAD"),
        ):
            with self.subTest(after=after):
                row = check(BOOT + START + first.replace(before, after) + STOP, PROOF)
                self.assertNotIn("task_activity", row)

    def test_memory_and_landlock_activity_is_bounded_and_bound_to_this_window(self):
        def sample(phase):
            return (f"linux: Wayland policy {phase} rw_rx=3 rx_rw=1 map_wx=0 map_rwx=0 protect_wx=0 "
                    "protect_rwx=1 first_wx=Protect/Rwx/NestedInit/Anonymous/None memfd_exec=0 "
                    "anon_name=5 landlock_version=1 errata=0 create=0 other=0 add=0 restrict=0\r\n")
        def result(payload):
            return check(LOG.replace("desktop job", payload + "desktop job"), PROOF)
        stop = sample("stop")
        self.assertNotIn("policy", check(LOG, PROOF))
        row = result(stop)
        self.assertEqual(row["policy"]["landlock_version"], 1)
        self.assertEqual(row["policy"]["first_wx"], "Protect/Rwx/NestedInit/Anonymous/None")
        self.assertEqual(row["policy"]["rw_rx"], 3)
        self.assertEqual(row["policy"]["create"], 0)
        self.assertTrue(row["passed"])
        for original, changed in [
            ("NestedInit", "private"), ("protect_rwx=1", "protect_rwx=0"),
            ("Protect/Rwx/NestedInit/Anonymous/None", "none"),
            ("Anonymous/None", "Unmapped/Rw"), ("Anonymous", "/private/file"),
            ("add=0", "add=4294967296"), ("add=0", "create=0"), ("add=0", "add=+1"),
            ("add=0", "add=00"), ("errata=0", "errata=0 extra=1"), ("stop", "first"),
            ("rw_rx=3", "rw_rx=private"),
        ]:
            bad = result(stop.replace(original, changed))
            self.assertNotIn("policy", bad, msg=(original, changed))
            self.assertNotIn("private/file", json.dumps(bad))
            self.assertTrue(bad["passed"])
        memfd = stop.replace("memfd_exec=0", "memfd_exec=2 memfd_overlap=1")
        self.assertEqual(result(memfd)["policy"]["memfd_overlap"], 1)
        self.assertNotIn("policy", result(memfd.replace("memfd_exec=2", "memfd_exec=0")))
        self.assertNotIn("policy", result(stop + stop))
        self.assertNotIn("policy", check(LOG + stop, PROOF))
        initial = sample("first")
        def series(first):
            log = LOG.replace("desktop: native", first + "desktop: native")
            return check(log.replace("desktop job", stop + "desktop job"), PROOF)
        self.assertNotIn("policy", series(initial.replace("rw_rx=3", "rw_rx=4")))
        self.assertNotIn("policy", series(initial.replace("NestedInit", "Outer")))
        early = initial.replace("protect_rwx=1", "protect_rwx=0").replace(
            "Protect/Rwx/NestedInit/Anonymous/None", "none")
        self.assertEqual(series(early)["policy"], row["policy"])
        mapped = stop.replace("Protect/Rwx/NestedInit/Anonymous/None", "Map/Wx/Private")
        mapped = mapped.replace("map_wx=0", "map_wx=1")
        self.assertEqual(result(mapped)["policy"]["first_wx"], "Map/Wx/Private")

    def test_only_bounded_kernel_child_activity_is_exported(self):
        def result(payload, count=2):
            child = (f"linux: Wayland child faults stop groups={count}\r\n"
                     f"linux: Wayland first child fault lookups={payload}\r\n")
            return check(LOG.replace("desktop job", child + "desktop job"), PROOF)
        first = ("Metadata/TaskList clone_eagain=ProcessLimit unix_control=Both,Closed"
                 " domain=Outer threads=one calls C56/11 T47 C10/13(WritableCode)x3"
                 " errors C56/11 C10/13(WritableCode)x3")
        second = (" second_lookups=none unix_control=None domain=PrivateInit threads=many"
                  " calls C262x2 C444/38 C?/? errors C444/38 C?/?")
        row = result(first + second)
        self.assertEqual(row["reason"], "child_fault")
        self.assertEqual(row["child_lookups"], ["Metadata/TaskList"])
        a, b = row["child_activity"]
        self.assertEqual((a["clone_eagain"], a["unix_control"]), ("ProcessLimit", ["Both", "Closed"]))
        self.assertEqual(b["errors"], ["C444/38", "C?/?"])
        self.assertEqual(result("none unix_control=None,None")["child_activity"],
                         [{"unix_control": ["None", "None"]}])
        self.assertNotIn("child_activity", result(first + second, 1))
        for before, after in [
            ("ProcessLimit", "/private/file"), ("Closed", "Closed,Rights"), ("Outer", "unknown"),
            ("C56/11", "C512/11"), ("T47", "T47/134"), ("T47", "T47x256"),
            ("T47", "T47x1"), ("C10/13", "C47/13"), ("T47", "T47" + " T47" * 10),
            ("T47", "T47\t/private"), ("C444/38", "C444"), ("C444/38", "C444/38" * 90),
            ("WritableCode", "private"), ("PrivateInit", "PrivateInit/private"),
            ("C262x2", "C262x2 /private"), ("errors C444/38", "errors" + " C444/38" * 5),
        ]:
            row = result((first + second).replace(before, after))
            self.assertNotIn("child_activity", row, msg=(before, after))
            self.assertNotIn("child_lookups", row)
            self.assertNotIn("/private", json.dumps(row))
            self.assertEqual(row["reason"], "child_fault")

    def test_connection_and_protocol_failures_do_not_imply_a_visible_surface(self):
        row = check(BOOT + START + EXIT.replace("clients=0", "clients=1"), CONTROL)
        self.assertEqual(row["stage"], "connected")
        self.assertFalse(row["window_shown"])
        row = check(LOG.replace("protocol_errors=0", "protocol_errors=1"), PROOF)
        self.assertEqual((row["stage"], row["reason"]), ("visible", "wayland_protocol_error"))
        self.assertTrue(row["window_shown"])
        self.assertFalse(row["passed"])

    def test_report_distinguishes_a_process_exit_from_a_wayland_error_or_timeout(self):
        log = BOOT + START + EXIT
        row = check(log, CONTROL)
        self.assertFalse(row["passed"])
        self.assertFalse(row["window_shown"])
        self.assertEqual(row["reason"], "exit_before_wayland")
        self.assertEqual(row["exit"], 134)
        self.assertEqual(row["missing"], [{"nr": 317, "calls": 1}])
        self.assertEqual(check(BOOT + START, CONTROL)["reason"], "timeout_before_wayland")
        self.assertEqual(check(log.replace("clients=0", "clients=1"), CONTROL)["reason"],
                         "exit_before_buffer")
        self.assertEqual(check(log.replace("errors=0", "errors=1"), CONTROL)["reason"],
                         "wayland_protocol_error")
        self.assertEqual(check(LOG, CONTROL)["reason"], "empty_or_unconfirmed_scanout")

    def test_numeric_addresses_and_raw_kernel_messages_are_not_copied(self):
        private = "ip=0xABC001 sp=0xDEADBEEF"
        line = f"linux: Wayland stopped: cannot resume {private}\r\n"
        stopped = check(BOOT + START + line + EXIT, CONTROL)
        self.assertEqual(stopped["reason"], "runtime_stopped_before_frame")
        self.assertEqual(stopped["runtime_category"], "context_resume")
        self.assertNotIn("0x", json.dumps(stopped))
        unknown = check(BOOT + START + line.replace("cannot resume", "sensitive") + EXIT, CONTROL)
        self.assertEqual(unknown["runtime_category"], "unclassified")
        self.assertNotIn("sensitive", json.dumps(unknown))

    def test_job_diagnostic_only_exports_a_fixed_label_for_the_same_pid_and_exit(self):
        diagnostic = probe["diagnostic"]
        log = BOOT + START + EXIT
        for message, category in (
            ("FATAL:sandbox/linux/services/thread_helpers.cc:51 Check failed: 0 == fstat_ret", "proc_task"),
            ("No usable sandbox!", "sandbox_unavailable"),
            ("icu_util.cc(224) Invalid file descriptor to ICU data", "icu_data"),
            ("chrome_crashpad_handler: required argument missing", "crashpad"),
            ("Failed to connect to Wayland display", "wayland_connection"),
            ("[ERROR:content/app/foo.cc:100] Failed to initialize cpuinfo", "cpuinfo"),
            ("drm_render_node_path_finder.cc:51] /dev/dri Not a directory", "drm_render_node"),
            ("drm_render_node_path_finder.cc:51] No such file or directory", "drm_render_node"),
            ("unrelated.cc Failed to initialize cpuinfo", "unclassified"),
            ("drm_render_node_path_finder.cc unsupported", "unclassified"),
            ("personal data", "unclassified"),
            ("mprotect failed with permission denied", "jit_permissions"),
            ("v8_initializer.cc:91", "v8_startup"),
            ("partition_root.cc", "allocator"),
            ("network_service_instance_impl.cc", "network_service"),
            ("browser_child_process_host_impl.cc", "service_launch"),
            ("browser_main_loop.cc", "browser_startup"),
            ("render_thread_impl.cc", "renderer_startup"),
            ("platform_thread_linux.cc", "pthread_priority"),
            ("memory_mapped_file_posix.cc", "file_backed_storage"),
            ("transport.cc Ipcz disabled", "ipc_startup"),
            ("transport.cc notes for an arbitrary app", "unclassified"),
            ("Too many open files", "resource_limit"),
        ):
            data = f"stderr  {message} /home/private token=secret\n{FOOTER}".encode()
            self.assertEqual(diagnostic(log, data), category)
            for bad in (data.replace(b"pid=7", b"pid=5"), data.replace(b"134", b"139"),
                        data.replace(b"stderr  ", b""), data + b"\nextra", b"", data * 2):
                self.assertIsNone(diagnostic(log, bad))
            self.assertIsNone(diagnostic(log + EXIT, data))

    def test_fatal_wins_over_render_warning_regardless_of_order_without_leaking_output(self):
        diagnostic = probe["diagnostic"]
        drm = "[ERROR:drm_render_node_path_finder.cc:51] /dev/dri No such file"
        for cause, expected in (
            ("[123:124:1228/090912.123:FATAL:zygote_communication_linux.cc:82] secret", "zygote_channel"),
            ("[FATAL:zygote_host_impl_linux.cc:201] Check failed: secret", "zygote_host"),
            ("FATAL:unknown.cc:999 /home/private secret", "fatal_unclassified"),
            ("[FATAL:namespace_sandbox.cc:5] secret", "namespace_setup"),
            ("[FATAL:proc_util.cc:80] Check failed: 0 <= proc_self_fd. secret", "proc_fd_list"),
            ("[FATAL:proc_util.cc:115] Check failed: stat_res == 0. secret", "proc_fd_stat"),
            ("[FATAL:proc_util.cc:116] secret", "proc_inspection"),
            ("[FATAL:sandbox_linux.cc:652] Check failed: Credentials::SetCapabilities(secret)",
             "sandbox_capabilities"),
            ("[FATAL:sandbox_linux.cc:200] secret", "sandbox_setup"),
            ("[FATAL:unknown.cc:80] Check failed: 0 <= proc_self_fd. secret", "fatal_unclassified"),
            ("[FATAL:other_proc_util.cc:115] Check failed: stat_res == 0. secret", "fatal_unclassified"),
            ("[FATAL:credentials.cc:42] secret", "credentials"),
        ):
            for pair in ((drm, cause), (cause, drm)):
                details = {}
                data = f"stderr  {pair[0]}\nstderr  {pair[1]}\n{FOOTER}".encode()
                self.assertEqual(diagnostic(BOOT + START + EXIT, data, details), expected)
                labels = details["stderr_diagnostics"]
                self.assertEqual(labels[pair.index(drm)]["severity"], "error")
                self.assertEqual(labels[pair.index(cause)]["severity"], "fatal")
                self.assertEqual(labels[pair.index(cause)]["check_failed"], "Check failed" in cause)
                for private in ("secret", "private", "unknown.cc", "/dev/dri", "123:124"):
                    self.assertNotIn(private, json.dumps(details))

    def test_check_and_untrusted_text_cannot_invent_an_explicit_fatal_prefix(self):
        diagnostic = probe["diagnostic"]
        details = {}
        data = (f"stderr  [WARNING:zygote_linux.cc:5] example FATAL: from the payload\n"
                f"stderr  Check failed: private\n{FOOTER}").encode()
        self.assertEqual(diagnostic(BOOT + START + EXIT, data, details), "check_failed")
        self.assertEqual([x["severity"] for x in details["stderr_diagnostics"]], ["warning", "unmarked"])
        rejected = {}
        self.assertIsNone(diagnostic(BOOT + START + EXIT, data.replace(b"pid=7", b"pid=9"), rejected))
        self.assertFalse(rejected)

    def test_early_sync_does_not_cut_short_guest_command_or_reset_the_budget(self):
        read = probe["persisted_result"]
        now = [0.0]
        disk = Path("/guest")

        def pause(delay):
            now[0] += delay

        def sync(serial, previous, timeout):
            self.assertEqual((serial, previous, timeout), ("log", 9, 40))
            pause(2 if now[0] == 0 else 39.9)

        def redirected(path, name):
            self.assertEqual(path, disk / "disk.img")
            if name == "version" and now[0] > 25:
                return b"verified"
            return None

        changes = dict(redirect=redirected, gui=dict(wait_for_disk_sync=sync))
        with patch.dict(read.__globals__, changes), patch("time.sleep", pause), \
                patch("time.monotonic", lambda: now[0]):
            self.assertEqual(read("log", disk, 9, "version", 40), b"verified")
            start = now[0]
            with self.assertRaisesRegex(TimeoutError, "missing guest result"):
                read("log", disk, 9, "launch", 40)
            self.assertAlmostEqual(now[0] - start, 40)

    def test_flat_buffers_desktop_and_pointer_never_prove_an_open_browser(self):
        def image(color):
            return 1920, 1080, bytearray(bytes(color) * (1920 * 1080))
        scanout = probe["scanout"]
        terminal = image([62, 92, 176])
        opened = image([255] * 3)
        for blank in (terminal, opened, image([0] * 3)):
            self.assertFalse(scanout(terminal, blank)["visible"])
        # A small central cursor on its own does not make a toolbar.
        opened[2][3 * (540 * 1920 + 960):3 * (540 * 1920 + 976)] = bytes(48)
        self.assertFalse(scanout(terminal, opened)["visible"])
        for x in range(520, 1260, 55):
            for y in range(294, 305):
                i = 3 * (1920 * y + x)
                opened[2][i:i+30] = bytes(30)
        self.assertTrue(scanout(terminal, opened)["visible"])
        self.assertFalse(scanout(opened, opened)["visible"])

    def test_only_complete_results_from_the_disposable_home_are_read(self):
        read = probe["redirect"]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "disk.img"
            create(path, 32)
            self.assertIsNone(read(path, "reason"))
            with self.assertRaises(ValueError):
                read(path, "../secret")
            with path.open("r+b") as f:
                # Non-contiguous sectors, just like a real updated guest volume.
                for idx, name, size, block, mode in [(1, b"home", 0, 0, 1),
                                                     (2, b"user", 0, 0, 1),
                                                     (3, b"reason", 524, 280, 0)]:
                    f.seek(17 * 512 + 128 * idx)
                    f.write(struct.pack("<III56sII", 1, size, block, name, mode, idx - 1))
                f.seek(280 * 512)
                f.write(struct.pack("<Q", 290) + b"x" * 504)
                f.seek(290 * 512)
                f.write(struct.pack("<Q", 0) + b"y" * 20)
                f.flush()
                self.assertIsNone(read(path, "reason"))
                for block in (280, 290):
                    f.seek(512 + block // 8)
                    f.write(bytes([255 ^ (1 << (block % 8))]))
                f.flush()
                self.assertEqual(read(path, "reason"), b"x" * 504 + b"y" * 20)
                for link in (0, 1, 280, 65536, 1 << 35):
                    f.seek(280 * 512)
                    f.write(struct.pack("<Q", link))
                    f.flush()
                    self.assertIsNone(read(path, "reason"))

    def test_failure_run_is_offline_fixed_and_nonzero_without_a_verifier_or_mtools(self):
        self.failure_run(record=False)

    def test_recorded_run_shows_validated_version_but_never_displays_stderr(self):
        self.failure_run(record=True)

    def failure_run(self, record):
        main = probe["main"]
        trace = []
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "report"
            opts = probe["arguments"]("").parse_args(["--out", str(out)])
            opts.record_window = record
            serial = root / "serial.log"

            def fixture(options, exercise, **settings):
                self.assertEqual(settings, dict(cpus=1, network=False, desktop_mode=(1920, 1080, 4096)))
                self.assertEqual(options.cpu_accelerator, "tcg")
                options.out.mkdir()
                serial.write_text(BOOT)
                exercise(None, out, root, None)
                (out / "serial.log").write_bytes(serial.read_bytes())

            def typed(line, send):
                trace.append(line)
                if line == "sh launch":
                    serial.write_text(BOOT + START + EXIT)

            def guest(path, name):
                return {"version": b"Chromium 156.0.8078.79 \n",
                        "launch": probe["LAUNCH"].encode(),
                        "reason": f"stderr  No usable sandbox! token=secret\n{FOOTER}".encode()}[name]

            def noop(*args, **kwargs):
                pass

            ready = False

            def desktop(*args):
                nonlocal ready
                ready = True

            def recording(*args):
                self.assertTrue(ready, "the display must be in its final mode before recording")
                return contextlib.nullcontext(None)

            fake = dict(actions=lambda *args: (noop, None, noop, None), run=fixture,
                        redirect=guest, gui=dict(wait_ready=desktop, wait_for_gui_cycles=noop, read_ppm=noop,
                                                type_console_text=typed, disk_sync_count=noop,
                                                wait_for_disk_sync=noop))
            log = StringIO()
            with patch.dict(main.__globals__, fake), patch("shutil.which", return_value=None), \
                    patch("web_recording.recording", side_effect=recording) as recorder, \
                    contextlib.redirect_stdout(log):
                self.assertEqual(main(opts), 1)
            self.assertEqual(recorder.call_count, int(record))
            self.assertEqual(trace, ["chromium --version > version",
                                     "echo bg --window chromium --ozone-platform=wayland "
                                     "--window-size=960,600 --enable-logging=stderr about:blank > launch",
                                     *(["cat version"] if record else []),
                                     "sh launch", "jobs > reason"])
            text = (out / "results.json").read_text()
            self.assertNotIn("secret", text + log.getvalue())
            report = json.loads(text)
            self.assertFalse(report["passed"])
            self.assertEqual(report["reason"], "exit_before_wayland")
            self.assertEqual(report["stderr_category"], "sandbox_unavailable")
            self.assertEqual(report["version"]["number"], "156.0.8078.79")

    def test_changed_command_is_never_run_even_if_the_version_passed(self):
        exercise = probe["exercise"]
        keys = []

        class Monitor:
            def call(self, operation, **args):
                self_operation = (operation, tuple(item["data"] for item in args["keys"]))
                keys.append(self_operation)

        def noop(*args, **kwargs):
            pass

        def read(path, name):
            if name == "version":
                return b"Chromium 156.0.8078.79 \n"
            self.assertEqual(name, "launch")
            return probe["LAUNCH"].replace("about:blank", "about:blnk").encode()

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "serial.log").write_text(BOOT)
            gui = dict(probe["gui"], wait_ready=noop, wait_for_gui_cycles=noop,
                       disk_sync_count=noop, wait_for_disk_sync=noop)
            changes = dict(gui=gui, redirect=read, actions=lambda *args: (noop, None, None, None))
            proof = {"browser": "chromium"}
            with patch.dict(exercise.__globals__, changes), patch("time.sleep", noop), \
                    contextlib.redirect_stdout(StringIO()):
                exercise(Monitor(), root, root, None, proof=proof, sizes={"chromium": 381020499})
            self.assertIn("version", proof)
            self.assertNotIn("launch_verified", proof)
            self.assertEqual(len(keys), len("chromium --version > version") + len("echo  > launch") + len(probe["LAUNCH"]))
            self.assertEqual(keys.count(("send-key", ("equal",))), 3)
            self.assertIn(("send-key", ("shift", "semicolon")), keys)


if __name__ == "__main__":
    unittest.main()
