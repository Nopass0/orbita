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
