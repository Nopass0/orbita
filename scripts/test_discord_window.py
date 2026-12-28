"""Offline fixture tests. All inputs are synthetic, including launcher records."""
import copy
import io
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import upstream_apps as apps

probe = runpy.run_path(str(Path(__file__).with_name("qemu-discord-window.py")))
check = probe["check"]
IMAGE = b"ORBIMG\x05\x01" + (512).to_bytes(4, "little") + bytes(500)
DIGEST = hashlib.sha256(IMAGE).hexdigest()
PROOF = dict(launch_verified=True, image=dict(bytes=512, sha256=DIGEST), close_sent=True,
             scanout=dict(visible=True, closed_fraction=.87))
START = ("Orbita OS: UEFI entry reached\r\n"
         "desktop: load wayland pid=8 mapping+image=3ms sdk_pages=0\r\n"
         "packages: read on demand bytes=512 cluster=4\r\n"
         "linux: Wayland file bytes=512 max_bytes=524288 slices=1 read_us=100 max_us=100\r\n"
         "linux: Wayland mapped private root sdk=0 network=offline name=discord elapsed_ms=330\r\n")
FIRST = ("linux: Wayland view presented 320x240 elapsed_ms=500\r\n"
         "linux: Wayland first elapsed_ms=505 calls=401 timers=51 enosys=0 clients=1 "
         "protocol_errors=0 frames=1 releases=0 notices=0 last=none\r\n"
         "desktop: native window opened wayland pid=8 mount_ms=516\r\n")
STOP = ("linux: Wayland stop elapsed_ms=620 calls=523 timers=68 enosys=0 clients=1 "
        "protocol_errors=0 frames=1 releases=0 notices=0 last=none\r\n"
        "linux: Wayland frame costs stop turns=18 active_ms=410 copy_ms=2 commits=1 "
        "replaced=0 reused=0 bytes=307200 copied_bytes=307200 partial_commits=0\r\n")
END = "desktop job wayland exit=0 slices=22 pid=8 ap_ticks=0 ap_calls=0\r\n"
LOG = START + FIRST + STOP + END


def source():
    programs = [dict(path="/usr/share/discord/" + name, bytes=size, format="x86-64", privileged=False)
                for name, size in apps.DISCORD_FILES.items()]
    return dict(app="discord", launched=False,
                download=dict(bytes=apps.DISCORD_SIZE, sha256=apps.DISCORD_SHA256),
                inspection=dict(
                    package=dict(Package="discord", Architecture="amd64", Version=apps.DISCORD_VERSION,
                                 sha256=apps.DISCORD_SHA256),
                    inventory=dict(entries=programs, candidates=2,
                                   discord_data=[dict(name="launcher.conf", bytes=100)]),
                    scope="launcher", program=apps.DISCORD_PROGRAM, requested_helpers=["updater_bootstrap"],
                    requested_dlopen=list(apps.DISCORD_DLOPEN),
                    requested_resources=["launcher.conf"], missing_files=[], missing_libraries=[],
                    status="verified_image", output=dict(file="discord.orbimg", bytes=512, sha256=DIGEST)))


class DiscordWindow(unittest.TestCase):
    def test_only_the_pinned_launcher_can_reach_the_guest(self):
        report = source()
        self.assertEqual(probe["verify_input"](report), (512, DIGEST))
        for where, key, value in [
            ("", "app", "yandex"), ("", "launched", True), ("download", "sha256", "a"*64),
            ("inspection", "program", "/usr/bin/discord"), ("inspection.package", "Version", "9"),
            ("inspection", "requested_helpers", ["postinst.sh"]), ("inspection", "missing_files", ["a"]),
            ("inspection", "requested_dlopen", ["libwayland-client.so.0"]),
            ("inspection", "requested_dlopen", [*apps.DISCORD_DLOPEN, "other.so"]),
            ("inspection", "missing_libraries", ["missing.so"]), ("inspection.output", "file", "extra.orbimg"),
            ("inspection.output", "bytes", True), ("inspection.output", "sha256", "not a checksum"),
        ]:
            bad = copy.deepcopy(report)
            dst = bad
            for path in where.split(".") if where else []:
                dst = dst[path]
            dst[key] = value
            with self.subTest(field=key), self.assertRaises(ValueError):
                probe["verify_input"](bad)

    def test_digest_covers_the_whole_disk_member(self):
        probe["verify_stream"](io.BytesIO(IMAGE), 512, DIGEST)
        for data in [IMAGE[:300], IMAGE + b"x", IMAGE[:-1] + b"x", b"old" + IMAGE[3:]]:
            with self.assertRaises(ValueError):
                probe["verify_stream"](io.BytesIO(data), 512, DIGEST)

    def test_normal_closure_only_proves_a_launcher_window(self):
        row = check(LOG, PROOF)
        self.assertEqual((row["passed"], row["window_shown"], row["stage"]), (True, True, "closed"))
        self.assertEqual(row["scope"], "launcher")
        self.assertFalse(row["full_client_verified"])
        self.assertEqual(row["first_ms"], 500)
        for bad in [LOG.replace("offline", "online"), LOG.replace("name=discord", "name=chromium"),
                    LOG.replace("cluster=4", "cluster=0"), LOG.replace("bytes=512", "bytes=510"),
                    LOG.replace("exit=0", "exit=1"), LOG.replace("pid=8 mount", "pid=7 mount"),
                    LOG.replace("frames=1", "frames=0"), LOG.replace("commits=1", "commits=0"),
                    LOG.replace("protocol_errors=0", "protocol_errors=1"), LOG + END, LOG + FIRST,
                    LOG.replace("enosys=0", "enosys=1"), LOG.replace("elapsed_ms=620", "elapsed_ms=2"),
                    LOG.replace("bytes=307200", "bytes=1"), LOG + "PANIC:"]:
            self.assertFalse(check(bad, PROOF)["passed"])
        for key in PROOF:
            incomplete = {k: v for k, v in PROOF.items() if k != key}
            self.assertFalse(check(LOG, incomplete)["passed"])
        self.assertFalse(check(LOG, dict(PROOF, fixture_error="TimeoutError"))["passed"])

    def test_copy_counters_and_lifecycle_are_consistent(self):
        self.assertEqual(check(LOG, PROOF)["render"]["copied_bytes"], 307200)
        for bad in [LOG + "linux: Wayland stop elapsed_ms=unfinished",
                    LOG + "linux: Wayland first elapsed_ms=unfinished",
                    LOG + "linux: Wayland frame costs stop unfinished",
                    LOG.replace("replaced=0", "replaced=2"), LOG.replace("reused=0", "reused=2"),
                    LOG.replace("partial_commits=0", "partial_commits=1"),
                    LOG.replace(" copied_bytes=307200 partial_commits=0", ""),
                    LOG.replace("copied_bytes=307200", "copied_bytes=307201"),
                    LOG.replace("copied_bytes=307200", "copied_bytes=307199"),
                    LOG.replace("copied_bytes=307200", "copied_bytes=0"),
                    LOG.replace("timers=68", "timers=50"),
                    LOG.replace("last=none", "last=protocol"),
                    LOG.replace("enosys=0", "enosys=1", 1)]:
            with self.subTest(record=bad[-140:]):
                self.assertFalse(check(bad, PROOF)["passed"])
        # Periodic running records may precede the first surface on a slow machine.
        running = ("linux: Wayland running elapsed_ms=415 calls=322 timers=44 enosys=0 clients=0 "
                   "protocol_errors=0 frames=0 releases=0 notices=0 last=none\r\n")
        pending = START + running + FIRST + STOP + END
        self.assertTrue(check(pending, PROOF)["passed"])
        self.assertFalse(check(pending.replace("calls=322", "calls=410"), PROOF)["passed"])
        partial = LOG.replace("commits=1", "commits=2").replace(
            "bytes=307200 copied_bytes=307200 partial_commits=0",
            "bytes=614400 copied_bytes=307300 partial_commits=1")
        self.assertTrue(check(partial, PROOF)["passed"])

    def test_partial_progress_and_faults_survive_failure_without_returning_stderr(self):
        self.assertEqual(check(START, PROOF)["stage"], "mapped")
        self.assertEqual(check(START + END, PROOF)["reason"], "exit_before_surface")
        self.assertEqual(check(START + FIRST, PROOF)["stage"], "visible")
        fault = "linux: Wayland child faults stop groups=1\r\n"
        row = check(START + FIRST + STOP + fault + END, PROOF)
        self.assertEqual(row["reason"], "process_fault")
        self.assertTrue(row["window_shown"])
        self.assertFalse(row["passed"])
        bad = "linux: Wayland stopped: untrusted-private-info\r\n"
        self.assertNotIn("untrusted-private-info", json.dumps(check(START + bad + END, PROOF)))

    def test_only_a_matching_failed_job_has_an_error_category(self):
        failed = END.replace("exit=0", "exit=1")
        data = b"stderr  launcher.conf private info\n" + failed.removeprefix("desktop job ").encode()
        label = probe["diagnostic"](failed, data)
        self.assertEqual(label, "configuration")
        self.assertIsNone(probe["diagnostic"](failed, data.replace(b"pid=8", b"pid=9")))
        self.assertIsNone(probe["diagnostic"](failed * 2, data))
        self.assertIsNone(probe["diagnostic"](END, data))

    def test_loader_detail_is_bounded_and_tied_to_an_exited_job(self):
        failed = END.replace("exit=0", "exit=2")
        footer = failed.removeprefix("desktop job ").encode()
        body = (b"stderr  /private/user/updater_bootstrap: error while loading shared libraries: "
                b"libX11.so.6: cannot open shared object file: No such file or directory\n")
        proof = {}
        classify = probe["diagnostic"]
        self.assertIsNone(classify(failed, body + footer.replace(b"pid=8", b"pid=9"), proof=proof))
        self.assertFalse(proof)
        self.assertEqual(classify(failed, body + footer, proof=proof), "library")
        self.assertEqual(proof["loader"], dict(soname="libX11.so.6", cause="not_found", updater=True))
        self.assertNotIn("private", json.dumps(proof))
        for error in (body.replace(b"libX11.so.6", b"privatelibX11.so.6"),
                      body.replace(b"libX11.so.6", b"libX11.so.6.private"),
                      body + body.replace(b"libX11.so.6", b"libm.so.6")):
            self.assertEqual(classify(failed, error + footer, proof=proof), "library")
            self.assertEqual(proof["loader"]["soname"], "unknown")
            self.assertNotIn("private", json.dumps(proof))
        denied = body.replace(b"No such file or directory", b"Permission denied")
        self.assertEqual(classify(failed, denied + footer, proof=proof), "library")
        self.assertEqual(proof["loader"]["cause"], "denied")

    def test_flat_or_unchanged_pixels_cannot_confirm_a_surface(self):
        # Keep this test independent of any Discord assets or appearance.
        before = (1920, 1080, bytes(1920 * 1080 * 3))
        flat = (1920, 1080, bytearray([110]) * (1920 * 1080 * 3))
        scanout = probe["scanout"]
        self.assertFalse(scanout(before, before, 320, 240)["visible"])
        self.assertFalse(scanout(before, flat, 320, 240)["visible"])
        for y in range(490, 600):
            i = 3 * (1920 * y + 930)
            flat[2][i:i + 15] = bytes([230]) * 15
        good = scanout(before, flat, 320, 240, before)
        self.assertTrue(good["visible"])
        self.assertEqual(good["closed_fraction"], 1)
        stale = scanout(before, flat, 320, 240, flat)
        self.assertFalse(check(LOG, dict(PROOF, scanout=stale))["passed"])
        unrelated = (1920, 1080, bytes([200]) * (1920 * 1080 * 3))
        other = scanout(before, flat, 320, 240, unrelated)
        self.assertEqual(other["closed_fraction"], 0)
        self.assertFalse(check(LOG, dict(PROOF, scanout=other))["passed"])
        self.assertFalse(scanout(before, flat, 320, 240, (1920, 1080, b""))["visible"])

    def test_no_guest_is_started_when_the_report_is_invalid(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            report = root / "input.json"
            report.write_text("{}")
            opts = SimpleNamespace(out=root / "out", report=report, pkg=root / "fake", cpu_accelerator="tcg")
            with patch.dict(probe["main"].__globals__, {"run": lambda *_a, **_k: self.fail("ran a guest")}), \
                    patch("builtins.print"):
                self.assertEqual(probe["main"](opts), 1)
            summary = json.loads((opts.out / "results.json").read_text())
            self.assertFalse(summary["passed"])
            self.assertEqual(summary["reason"], "unverified_image")


class DiscordSetup(unittest.TestCase):
    setup = probe["setup"]
    marker = setup.UPDATE + "\r\n"
    first = FIRST.replace("320x240", "960x600")
    stop = (STOP.replace("frames=1 releases=0", "frames=4 releases=2")
            .replace("commits=1", "commits=4").replace("307200", "9216000"))
    verified = dict(PROOF, network="offline", setup_actions=list(setup.STEPS), recorded=True)

    def test_two_distinct_deliveries_and_repaint_before_shutdown_are_required(self):
        log = START + self.first + self.marker + self.stop + END
        row = check(log, self.verified)
        self.assertTrue(row["passed"])
        self.assertEqual(row["reason"], "launcher_retry_cancel_verified")
        self.assertFalse(row["full_client_verified"])
        self.assertTrue(check(log.replace(self.marker, self.marker * 2), self.verified)["passed"])
        for bad in (
            log.replace(self.marker, ""),
            log.replace(self.marker, "noise " + self.marker),
            log.replace(self.marker, self.marker * 3),
            START + self.marker + self.first + self.stop + END,
            START + self.first + self.stop + self.marker + END,
            log.replace("releases=0", "releases=1"),
            log.replace("releases=2", "releases=1"),
            log.replace("releases=2", "releases=3"),
            log.replace("frames=4", "frames=1"),
            log.replace("960x600", "960x601"),
            log.replace("exit=0", "exit=1"),
            log.replace("network=offline", "network=tcp"),
        ):
            with self.subTest(log=bad):
                self.assertFalse(check(bad, self.verified)["passed"])
        for failure in (dict(recorded=False), dict(network="tcp"), dict(close_sent=False),
                        dict(setup_actions=[]), dict(setup_actions=list(reversed(self.setup.STEPS)))):
            self.assertFalse(check(log, dict(self.verified, **failure))["passed"])

    def test_wait_and_action_order_reject_a_frozen_or_disappearing_window(self):
        setup = self.setup
        anchor = 932, 701
        for case in ("ok", "stale", "no_repaint", "exit", "frozen", "changed", "lost_cursor"):
            with self.subTest(case=case):
                presses, steps, serial = [], [], []
                if case == "stale":
                    serial.append(self.marker)

                def click(_, x, y):
                    presses.append((x, y))
                    if case != "no_repaint":
                        serial.append(self.marker)
                    if case == "exit":
                        serial.append(END)

                def read():
                    return "".join(serial)

                def locate(image):
                    return anchor if image or case != "frozen" else None

                def status(*_args):
                    return "wrong" if case == "changed" else setup.STATUS

                with patch.object(setup, "locate", locate), patch.object(setup, "move_pointer"), \
                        patch.object(setup, "touch", click), patch.object(setup, "fingerprint", status), \
                        patch.object(setup, "pointer", return_value=case != "lost_cursor"):
                    ok = setup.request(None, lambda name: None if name == "paused-again" else (0, 0, b""),
                                       read, lambda *_: read(), lambda s: END in s, True, steps)
                self.assertEqual(ok, case == "ok")
                if case == "ok":
                    self.assertEqual(presses, [(1018, 701), (904, 701)])
                    self.assertEqual(steps, list(setup.STEPS))
                elif case in ("stale", "changed", "lost_cursor"):
                    self.assertFalse(presses)
                else:
                    self.assertEqual(presses, [(1018, 701)])

    def test_layout_requires_unambiguous_controls_both_labels_and_status(self):
        setup = self.setup
        image = (1920, 1080, bytearray(1920 * 1080 * 3))
        data = image[2]

        def pixel(x, y, value):
            pos = (y * 1920 + x) * 3
            data[pos:pos + len(value)] = value

        def draw(x, y):
            pixel(x + 6, y - 12, setup.BLUE)
            pixel(x - 108, y - 12, setup.GRAY)
            for dx, dy in ((10, -99), (-50, 2), (46, -2)):
                pixel(x + dx, y + dy, b"\xff\xff\xff" * 3)

        x, y = 768, 630
        draw(x, y)
        self.assertIsNone(setup.locate(image))
        self.assertIsNone(setup.locate((1920, 1080, b"")))
        self.assertIsNone(setup.locate((1080, 1920, data)))
        status = setup.fingerprint(data, (x, y), setup.STATUS_BOX)
        labels = setup.fingerprint(data, (x, y), setup.LABEL_BOXES)
        with patch.object(setup, "STATUS", status), patch.object(setup, "LABELS", labels):
            self.assertEqual(setup.locate(image), (x, y))
            self.assertFalse(setup.pointer(image, x + 86, y))
            for line in range(y, y + 6):
                pixel(x + 86, line, b"\xff\xff\xff" * 6)
            self.assertTrue(setup.pointer(image, x + 86, y))
            for dx, dy in ((10, -99), (-50, 2), (46, -2), (-108, -12), (6, -12)):
                pixel(x + dx, y + dy, b"\x00\x00\x00")
                self.assertIsNone(setup.locate(image))
                draw(x, y)
            draw(x + 400, y + 120)
            self.assertIsNone(setup.locate(image))

    def test_retry_mode_requires_recording_and_never_falls_back_to_alt_f4(self):
        from contextlib import contextmanager
        from unittest.mock import Mock

        @contextmanager
        def recording(_qmp, out, _reader):
            (out / "navigation.mp4").write_bytes(b"test only")
            yield SimpleNamespace(truncated=truncated)

        def run(_opts, scenario, **options):
            self.assertIs(options["network"], False)
            out.mkdir()
            scenario(None, out, out, None)

        def result(*_args):
            (out / "serial.log").write_text(START + self.first)
            return probe["LAUNCH"].encode()

        def request(_qmp, _capture, _read, _wait, _stopped, _shown, steps):
            if not accepted:
                return False
            steps.extend(self.setup.STEPS)
            (out / "serial.log").write_text(START + self.first + self.marker + self.stop + END)
            return True

        for accepted, truncated in ((True, False), (False, False), (True, True)):
            key = Mock()
            with tempfile.TemporaryDirectory() as work:
                out = Path(work) / "report"
                opts = SimpleNamespace(out=out, report=None, pkg=None, cpu_accelerator="tcg",
                                       retry_cancel=True, record_window=False)
                main = probe["main"]
                methods = dict(wait_ready=Mock(), wait_for_gui_cycles=Mock(), disk_sync_count=Mock(),
                               type_console_text=Mock())
                with patch.dict(main.__globals__, run=run, inspect_disk=Mock(return_value=PROOF["image"]),
                                actions=Mock(return_value=(key, None, Mock(), None)),
                                scanout=Mock(return_value=PROOF["scanout"])), \
                        patch.dict(probe["gui"], **methods), \
                        patch.dict(probe["shared"], persisted_result=result), \
                        patch.object(self.setup, "locate", return_value=(932, 701)), \
                        patch.object(self.setup, "request", request), \
                        patch("web_recording.recording", recording), patch("builtins.print"):
                    self.assertEqual(main(opts), int(not accepted or truncated))
                self.assertTrue((out / "navigation.mp4").exists())
                self.assertNotIn(("alt", "f4"), [call.args for call in key.call_args_list])
                row = json.loads((out / "results.json").read_bytes())
                self.assertEqual(row["passed"], accepted and not truncated)
                self.assertEqual(row["recorded"], not truncated)
                self.assertFalse(row["full_client_verified"])
