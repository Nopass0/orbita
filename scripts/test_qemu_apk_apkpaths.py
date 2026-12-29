"""Host checks only. Never call the APK on the build machine."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-apkpaths.py")))
trace, visible = case["trace"], case["visible"]


def sample(span, first=107, second=45):
    frame = bytearray(480 * 1040 * 3)
    for center, width in [(459, span), (513, first), (575, second)]:
        left = 240 - width // 2
        for y in range(center - 7, center + 8):
            for x in range(left, left + width, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class AndroidApkPaths(TestCase):
    def test_signed_package_and_both_guest_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        self.assertEqual(apk.read_bytes()[:4], b"PK\x03\x04")
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"PathApplication", b"attachBaseContext", b"getApplicationInfo",
                           b"dataDir", b"sourceDir", b"getFilesDir", b"header.bin",
                           b"Ljava/io/FileOutputStream;", b"Ljava/io/FileInputStream;"):
                self.assertIn(symbol, dex)
        for arm in (True, False):
            argv = ["apkpaths", "--out", "target/apkpaths"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-apkpaths")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/ApkPaths.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.apkpaths.apk")

    def test_visible_rows_and_native_event_order(self):
        initial = visible(sample(64), "home", "Ready", {})
        self.assertIsNotNone(initial)
        saved = visible(sample(153), "home", "Header verified", initial)
        self.assertIsNotNone(saved)
        self.assertIsNotNone(visible(sample(64), "home", "Ready", saved | initial))
        for bad in (sample(64), sample(153, 45, 107), sample(153, 107, 0), sample(155)):
            self.assertIsNone(visible(bad, "home", "Header verified", saved))
        self.assertEqual([at for _, at, *_ in case["STEPS"]], [944, 513, 944, 575, 944])
        sequence = tuple(pair for *_, group in case["STEPS"] for pair in group)
        self.assertEqual(sequence, ((51, 53), (2, 2), (54, 70), (76, 118),
                                    (51, 53), (2, 2), (69, 108), (50, 65),
                                    (51, 53), (2, 2), (54, 70)))
        for arm in (True, False):
            if arm:
                log = trace.arm_fixture.READY + "\n" + "\n".join(
                    f"ARM64 APK EL0 code=128 calls={calls} steps={steps}"
                    for calls, steps in sequence)
            else:
                log = "UEFI entry reached\nandroid offloaded to AP worker\n" + "\n".join(
                    f"native: Android ring3 pid={pid} code=128 calls={calls} steps={steps} elapsed_ms=0"
                    for pid, (calls, steps) in enumerate(sequence, 1))
            trace.audit(log, arm, sequence)
            for wrong in (sequence[:-1], sequence + ((4, 4),), sequence[:2] + sequence[3:]):
                with self.assertRaises(RuntimeError):
                    trace.audit(log, arm, wrong)

    def test_exact_private_record_and_deletion(self):
        snapshot = case["snapshot"]
        before, after = case["record"](False), case["record"](True)
        self.assertEqual(hashlib.sha256(before).hexdigest(),
                         "97bf7a6fa9e83daba4ede98d76c00b7a4569069a92312aee823caf3f836e9dc7")
        # The Rust service test also verifies this digest after reading the
        # installed header and committing the private tree to OrbitaFS.
        self.assertEqual(hashlib.sha256(after).hexdigest(),
                         "0c3eea3978064b04b2f1b71860ad77c121e7506ad29059a74e143f228edd0fd5")
        for stage in ("review", "installed"):
            self.assertIsNone(snapshot(lambda _: None, stage))
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: before, stage)
        for stage in ("opened", "saved", "reopened", "cleared", "rechecked"):
            expected = stage in ("saved", "reopened")
            read = Mock(return_value=after if expected else before)
            report = snapshot(read, stage)
            read.assert_called_once_with("/home/user/Android/.storage/dev.orbita.apkpaths.prs")
            self.assertEqual(report["header.bin"], "504b0304" if expected else None)
        for bad in (after[:-1], after + b"x", after[:-1] + b"X",
                    after.replace(b"dev.orbita", b"bad.orbita", 1),
                    after.replace(b"/files", b"/cache", 1),
                    after.replace(b"/base.apk", b"/evil.apk", 1),
                    after.replace(b"header.bin", b"other.file", 1)):
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "reopened")
        with patch.object(case["time"], "sleep"), patch.object(
                case["time"], "monotonic", side_effect=[0, 1, 46]):
            with self.assertRaises(TimeoutError):
                snapshot(lambda _: before, "saved")
