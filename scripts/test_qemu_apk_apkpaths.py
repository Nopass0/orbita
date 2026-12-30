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

    def test_startup_read_pins_own_fixture_and_preserves_default_route(self):
        apk = case["READ_APK"]
        self.assertNotEqual(apk, case["APK"])
        self.assertNotEqual(case["READ_SHA256"], case["SHA256"])
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["READ_SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for name in (b"openFileInput", b"Ljava/io/IOException;", b"header.bin",
                         b"signature", b"magic", b"count"):
                self.assertIn(name, dex)
        for arm in (True, False):
            argv = ["apkpaths", "--startup-read", "--out", "target/read"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual(args.args[2], apk)
            self.assertEqual(args.kwargs["seed"], "seed-android-apkread")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/AppRead.apk")
            self.assertEqual(args.kwargs["saved"], case["SAVED"])
            with patch.object(trace, "exercise") as exercise:
                args.kwargs["runner"](None, None, None, apk.read_bytes())
            options = exercise.call_args.kwargs
            self.assertEqual(options["arm"], arm)
            self.assertEqual(options["marker"], "APKREAD_CHECK")
            self.assertEqual(options["digest"], case["READ_SHA256"])
            self.assertEqual(options["source"], args.kwargs["source"])
            self.assertEqual(options["steps"], case["READ_STEPS"])
            self.assertTrue(options["snapshot"].keywords["startup_read"])

    def test_listing_prefers_the_downloaded_signed_fixture_on_both_targets(self):
        apk = case["LIST_APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["LIST_SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for name in (b"fileList", b"listFiles", b"directory0", b"entries", b"backups"):
                self.assertIn(name, dex)
        for arm in (True, False):
            argv = ["apkpaths", "--startup-list", "--out", "target/list"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual(args.args[2], apk)
            self.assertEqual(args.kwargs["seed"], "seed-android-apklist")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/AppList.apk")
            with patch.object(trace, "exercise") as exercise:
                args.kwargs["runner"](None, None, None, apk.read_bytes())
            options = exercise.call_args.kwargs
            self.assertEqual(options["arm"], arm)
            self.assertEqual(options["marker"], "APKLIST_CHECK")
            self.assertEqual(options["digest"], case["LIST_SHA256"])
            self.assertTrue(options["snapshot"].keywords["startup_list"])
            self.assertEqual([events[0] for *_, events in options["steps"]],
                             [(105, 107), (76, 118), (105, 107), (50, 65), (105, 107)])

    def test_private_listing_changes_on_open_and_is_bound_to_the_right_package(self):
        empty = "c1cdf94271efdfbe57d4d2c01ec3bdc914bce8da0a2534d5e3e8f47caea0bfb9"
        for name, saved, count, digest in (
                ("opened", False, 0, empty),
                ("saved", True, 0, "686a36083f2145b1947bb7b2f0386fba28f3a1be707b741e05f7cba5572dc058"),
                ("reopened", True, 1, "dd2bfbcb4d49125f41148d4f2546881e46eb12a66dd92669d0253337b462be54"),
                ("cleared", False, 1, "3d3a197f6eb6316d6f4b6a064bace6d1756289ab7e2a2a4055ebd577a2d56e06"),
                ("rechecked", False, 0, empty)):
            raw = case["record"](saved, entries=count)
            report = case["snapshot"](lambda _: raw, name, startup_list=True)
            self.assertEqual((report["bytes"], report["sha256"]), (427 if saved else 408, digest))
            self.assertEqual(report["entries_at_open"], count)
            for bad in (case["record"](saved), raw.replace(b"cache", b"rogue"), raw + b"x"):
                with self.assertRaises(RuntimeError):
                    case["snapshot"](lambda _: bad, name, startup_list=True)

    def test_terminal_catch_has_different_trace_from_a_successful_read(self):
        sequence = tuple(pair for *_, events in case["READ_STEPS"] for pair in events)
        self.assertEqual(sequence, ((68, 71), (2, 2), (54, 70), (76, 118),
                                    (83, 87), (2, 2), (69, 108), (50, 65),
                                    (68, 71), (2, 2), (54, 70)))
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
            with self.assertRaises(RuntimeError):
                trace.audit(log, arm, sequence[:4] + ((68, 71),) + sequence[5:])

    def test_startup_reads_only_the_saved_header_and_preserves_preferences_after_clear(self):
        # Independently obtained from the signed package in the native Rust
        # storage adapter. "saved" and "reopened" display the same caption
        # but must differ on disk. A cached frame cannot satisfy this test.
        expected = (
            ("opened", False, False, 265, "ab721bee3f983e7ac941c24fd991daf33eab3678f99983332cec482694d74d4f"),
            ("saved", True, False, 284, "d1fb371cb1e07d77342825e6d16c0f4686a988be8f0273abe47c7ebd6e014868"),
            ("reopened", True, True, 326, "2f971171015745d5a4e64e5ab63fdb4201dc32c82e6522c3ebe905bcb98d2637"),
            ("cleared", False, True, 307, "9e31003062b5394bb23080ec590377552bc31da66e60d3f7dbc400bbcdd25354"),
            ("rechecked", False, True, 307, "9e31003062b5394bb23080ec590377552bc31da66e60d3f7dbc400bbcdd25354"),
        )
        for stage, saved, observed, length, digest in expected:
            raw = case["record"](saved, startup_read=True, observed=observed)
            report = case["snapshot"](lambda _: raw, stage, startup_read=True)
            self.assertEqual((report["bytes"], report["sha256"]), (length, digest))
            self.assertEqual(report["magic"], 80)
            self.assertEqual(report["header.bin"], "504b0304" if saved else None)
            self.assertEqual(report.get("count"), 4 if observed else None)
            self.assertEqual(report.get("signature"), 75 if observed else None)
        success = case["record"](True, startup_read=True, observed=True)
        for bad in (case["record"](True), success[:-1], success + b"x",
                    success.replace(b"signature\x00K", b"signature\x00x"),
                    success.replace(b"count\x00\x04", b"count\x00\x03")):
            with self.assertRaises(RuntimeError):
                case["snapshot"](lambda _: bad, "reopened", startup_read=True)
        stale = case["record"](True, startup_read=True)
        with patch.object(case["time"], "sleep"), patch.object(
                case["time"], "monotonic", side_effect=[0, 1, 46]):
            with self.assertRaises(TimeoutError):
                case["snapshot"](lambda _: stale, "reopened", startup_read=True)
