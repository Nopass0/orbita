"""Offline text recipients. Tests inspect data, never execute or install APKs."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from PIL import Image
import yaml

import arm_fixture
import phone_receivers_ci as runner

probe = runner.probe
HERE = Path(__file__).resolve().parent
ROOT = HERE.parent


def serial(arm, sequence):
    if arm:
        return ("Orbita Phone ARM64 EL1\nARM64 OrbitaFS restored=4 failed=0\n"
                + arm_fixture.READY + "\n" + "".join(
                    f"ARM64 APK EL0 code=2020 calls={a} steps={b}\n" for a, b in sequence))
    return ("UEFI entry reached\nandroid offloaded to AP worker\n" + "".join(
        f"native: Android ring3 pid={pid} code=1234 calls={a} steps={b} elapsed_ms=0\n"
        for pid, (a, b) in enumerate(sequence, 11)))


class OfflineRecipients(unittest.TestCase):
    def setUp(self):
        # A synthetic trace may never print a success marker to the build log.
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def test_editor_waits_for_toolbar_edge_and_ignores_both_carets(self):
        share = probe["share"]
        ready, glyphs, fraction = (share[k] for k in ("editor_ready", "GLYPHS", "fraction"))
        frame = Image.new("RGB", (480, 1040), (34, 36, 40))
        self.assertFalse(ready(frame.tobytes()))
        frame.paste((27, 29, 33), (0, 0, 480, 99))
        self.assertFalse(ready(frame.tobytes()))
        frame.paste((34, 36, 40), (0, 94, 480, 99))
        blank = frame.tobytes()
        self.assertTrue(ready(blank))
        for left in (0, 479):
            zoom = frame.copy()
            zoom.paste((78, 63, 157), (left, 100, left + 1, 440))
            self.assertFalse(ready(zoom.tobytes()))
        for left in (16, 88):
            frame.paste((141, 184, 255), (left, 115, left + 3, 137))
        self.assertEqual(fraction(frame.tobytes(), blank, glyphs, 30), 0)
        frame.paste("white", (25, 116, 45, 136))
        self.assertGreater(fraction(frame.tobytes(), blank, glyphs, 30), 0.04)

    def test_home_budget_only_extends_arm_swipe_and_requires_full_home(self):
        share = probe["share"]
        home = bytes(480 * 1040 * 3)
        lifted = b"\xff" * len(home)
        for box in [(205, 352, 275, 376), (12, 293, 120, 410), (40, 870, 424, 950)]:
            # Fail the anchor, GRID outside the anchor and DOCK separately.
            wrong = Image.new("RGB", (480, 1040))
            wrong.paste("white", box)
            self.assertFalse(share["home_visible"](wrong.tobytes(), home))

        def simulate(kind, frames, *, swipe=True):
            phone = kind.__new__(kind)
            phone.out = Path(".")
            phone.qmp = SimpleNamespace(call=lambda *args, **kwargs: None)
            snapshots = iter(frames)
            clock = SimpleNamespace(monotonic=iter([0, 1, 24, 55, 61]).__next__,
                                    sleep=lambda delay: None)
            gui = {"read_ppm": lambda path: (480, 1040, next(snapshots))}
            with patch.dict(phone.frame.__globals__, time=clock, gui=gui):
                if swipe:
                    return share["wait_home"](phone, "return", home)
                return phone.frame("unrelated", lambda frame: frame == home)

        arm = arm_fixture.InteractivePhone
        self.assertIs(simulate(arm, [lifted, lifted, home]), home)
        with self.assertRaises(TimeoutError):
            simulate(arm, [lifted, lifted, lifted, home])
        with self.assertRaises(TimeoutError):
            simulate(share["android"]["Phone"], [lifted, home])
        with self.assertRaises(TimeoutError):
            simulate(arm, [lifted, home], swipe=False)

    def test_complete_target_specific_events_across_both_boots(self):
        with TemporaryDirectory() as folder:
            raw = Path(folder)
            for arch in runner.ci.TARGETS:
                arm = arch == "arm64"
                for name in runner.CASES:
                    expected = probe["EVENTS"][name]
                    install, reopen = (name + "-install", name + "-reopen") if arm else ("serial", "reboot")
                    for log, events in [(install, ()), (reopen, expected)]:
                        (raw / (log + ".log")).write_text(serial(arm, events))
                    result = runner.logs(raw, arch, name, True)
                    self.assertEqual(result[0], [])
                    self.assertEqual(tuple(r[1:] for r in result[1]), expected)
                    (raw / (install + ".log")).write_text(serial(arm, expected))
                    with self.assertRaises((ValueError, RuntimeError)):
                        runner.logs(raw, arch, name, True)

    def test_no_nic_no_extra_event_no_wrong_receiver_or_reused_pid(self):
        expected = probe["SVIEW"]
        for arm in (True, False):
            text = serial(arm, expected)
            for bad in [serial(arm, expected[:-1]), serial(arm, expected + expected[:2]),
                        serial(arm, expected[:-2] + expected[-2:][::-1]), serial(arm, probe["COPY"]),
                        text + text, text + "DHCP bound\n", text + "e1000 up\n", text + "virtio-net\n",
                        text.replace("code=2020" if arm else "code=1234", "code=1284", 1),
                        text.replace("failed=0", "failed=1") if arm else text.replace("pid=12", "pid=11")]:
                with self.subTest(arm=arm), self.assertRaises((ValueError, RuntimeError)):
                    probe["audit"](bad, arm, expected)

    def test_real_scanouts_distinguish_warning_url_and_both_buttons(self):
        def read(stage):
            path = ROOT / "docs/media" / f"orbita-dec26-69-apk-sview-{stage}.webp"
            with Image.open(path) as im:
                return im.convert("RGB").tobytes()

        for stage in ("image", "typed", "wrap"):
            self.assertTrue(probe["matches"](read(stage), stage))
            for wrong in ("installed", "sent", "main", "picker"):
                self.assertFalse(probe["matches"](read(wrong), stage))
            self.assertFalse(probe["matches"](b"", stage))
        for stage in ("image", "sent"):
            self.assertTrue(probe["sview"]["buttons"](read(stage)))
        self.assertFalse(probe["sview"]["buttons"](read("typed")))
        self.assertTrue(probe["launcher"](read("wrap")))
        self.assertTrue(probe["choices"](read("sent")))
        for wrong in ("installed", "main", "typed", "picker"):
            self.assertFalse(probe["launcher"](read(wrong)))
            self.assertFalse(probe["choices"](read(wrong)))
        # One missing line or either missing button invalidates the screen.
        for name, stage, top, bottom in [("launcher", "wrap", 530, 545),
                                         ("choices", "sent", 298, 363),
                                         ("choices", "sent", 687, 748)]:
            frame = bytearray(read(stage))
            stride = 480 * 3
            frame[top * stride:bottom * stride] = bytes((bottom - top) * stride)
            self.assertFalse(probe[name](frame))

    def test_local_only_verifier_rejects_wrong_bytes_before_java(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            wrong = root / "bad.apk"
            for name, ((_, size, _), _, _) in runner.CASES.items():
                wrong.write_bytes(b"PK\x03\x04" + bytes(size - 4))
                with self.subTest(name=name), patch("subprocess.run") as run:
                    with self.assertRaises(RuntimeError):
                        probe["verified"](name, root, wrong, wrong)
                    run.assert_not_called()

    def test_plain_copy_cannot_substitute_for_url_conversion(self):
        self.assertEqual(set(probe["EVENTS"]), set(runner.FRAMES))
        self.assertNotEqual(probe["SHORT_LINK"].encode(), probe["NORMALIZED"])
        self.assertEqual(probe["NORMALIZED"], b"https://www.youtube.com/watch?v=abcdefghijk")
        for arm in (True, False):
            for wrong in (probe["COPY"], probe["SVIEW"], probe["LINK"][:1],
                          (*probe["LINK"], probe["LINK"][1]), ((2, 2), (272, 361))):
                with self.subTest(arm=arm, events=wrong), self.assertRaises((ValueError, RuntimeError)):
                    probe["audit"](serial(arm, wrong), arm, probe["LINK"])

    def test_only_fetch_permits_network_and_every_file_is_pinned(self):
        def result(url, hosts, path, size):
            spec = (probe["release"]["APKSIG"] if path.name == "apksig.jar"
                    else runner.CASES[path.stem][0])
            self.assertEqual((url, size), spec[:2])
            self.assertIn(url.split("/")[2], hosts)
            return {"bytes": size, "sha256": spec[2]}

        with TemporaryDirectory() as folder:
            with patch.object(runner, "download", side_effect=result) as downloads:
                runner.fetch(Path(folder) / "clean")
                self.assertEqual(downloads.call_count, len(runner.CASES) + 1)
            with patch.object(runner, "download", return_value={"bytes": 1, "sha256": "0" * 64}):
                with self.assertRaises(ValueError):
                    runner.fetch(Path(folder) / "bad")

    def test_failure_never_publishes_input_serial_or_a_success_report(self):
        def fail(argv):
            self.assertNotIn("--download", argv)
            raw = Path(argv[argv.index("--out") + 1])
            raw.mkdir()
            (raw / "serial.log").write_text("do not export this")
            (raw / "secret.apk").write_bytes(b"secret")
            return 1

        with TemporaryDirectory() as folder, patch.object(runner.ci, "invoke", side_effect=fail):
            root = Path(folder)
            self.assertEqual(runner.run("x86_64", root, root / "proof"), 1)
            for name in runner.CASES:
                dest = root / "proof" / name
                self.assertEqual(list(dest.iterdir()), [dest / "report.json"])
                report = (dest / "report.json").read_text()
                self.assertNotIn("export", report)
                self.assertEqual(json.loads(report)["ok"], 0)

    def test_disconnect_both_boot_paths_and_keep_kvm_wrapper(self):
        cfg = yaml.safe_load((ROOT / ".github/workflows/phone-receivers.yml").read_text())
        self.assertEqual(cfg["permissions"], {"contents": "read"})
        steps = cfg["jobs"]["phone"]["steps"]
        guest = next(step for step in steps if step.get("id") == "guests")
        self.assertNotIn(" fetch ", guest["run"])
        self.assertIn("QEMU_BIN", guest["run"])
        self.assertIn('scripts/qemu-ci-cpu.sh" kvm', guest["run"])
        for step in steps:
            if "run" in step:
                subprocess.run(["bash", "-n"], input=step["run"], text=True, check=True)
        self.assertEqual({Path(p).name for p in steps[-1]["with"]["path"].splitlines()},
                         {"report.json", "*.png"})
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "origin.apk"
            path.write_bytes(b"fixture")
            (Path(tmp) / "serial.log").write_text(serial(False, ()))
            (Path(tmp) / "reboot.log").write_text(serial(False, probe["SVIEW"]))
            with patch.object(runner.ci.gui_fixture, "run") as boot:
                probe["run"](SimpleNamespace(receiver="sview", arm=False, out=Path(tmp)), Path(tmp), path)
            self.assertFalse(boot.call_args.kwargs["network"])
            self.assertTrue(boot.call_args.kwargs["offline_reboot"])
            self.assertTrue(callable(boot.call_args.kwargs["reboot"]))

        class InspectBoot(Exception):
            pass

        with patch("subprocess.run"), patch.dict(arm_fixture.arm, {"boot": lambda *a, **kw: check(a, kw)}):
            def check(args, kwargs):
                self.assertEqual(len(args), 3)  # no HTTP server, forwarded endpoint or devices
                self.assertEqual(kwargs, {})
                raise InspectBoot

            args = SimpleNamespace(receiver="sview", arm=True, verifier=Path("verifier"))
            with self.assertRaises(InspectBoot):
                probe["run"](args, ROOT, Path(__file__))

    @unittest.skipUnless(os.environ.get("PHONE_RECEIVER_INPUTS") and os.environ.get("PHONE_TEST_VERIFIER"),
                         "requires both original APKs, pinned apksig and the OrbitaFS verifier")
    def test_published_releases_only_seed_fresh_downloads(self):
        inputs = Path(os.environ["PHONE_RECEIVER_INPUTS"]).resolve(strict=True)
        verifier = Path(os.environ["PHONE_TEST_VERIFIER"]).resolve(strict=True)
        for name, (spec, source, saved) in runner.CASES.items():
            with TemporaryDirectory() as folder:
                root = Path(folder)
                apk = probe["verified"](name, root, inputs / (name + ".apk"), inputs / "apksig.jar")
                body = apk.read_bytes()
                self.assertEqual((len(body), hashlib.sha256(body).hexdigest()), spec[1:])
                disk = root / "fresh.img"
                seed = [verifier, f"seed-{name}-apk={apk}", disk]
                subprocess.run(seed, check=True, timeout=15)

                def read(path):
                    return subprocess.run([verifier, "read", disk, path], capture_output=True, timeout=8)

                self.assertEqual(read(source).stdout, body)
                for missing in (saved, probe["DOCUMENT"]):
                    self.assertEqual(read(missing).returncode, 3)
                self.assertNotEqual(subprocess.run(seed, capture_output=True, timeout=15).returncode, 0)
                self.assertEqual(read(source).stdout, body)
                fake = root / "synthetic"
                fake.write_bytes(b"PK\x03\x04" + bytes(len(body) - 4))
                refused = root / "bad.img"
                failed = subprocess.run([verifier, f"seed-{name}-apk={fake}", refused],
                                        capture_output=True, timeout=15)
                self.assertNotEqual(failed.returncode, 0)
                self.assertFalse(refused.exists())
