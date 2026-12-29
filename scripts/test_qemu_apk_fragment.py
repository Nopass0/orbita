"""Host-only checks for the signed SDK Fragment fixture and guest assertions."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-fragment.py")))
trace = case["trace"]


def sample(width, offset=0):
    # Synthetic pixels only to test rejection by the host-side predicate.
    frame = bytearray(480 * 1040 * 3)
    left = 240 - width // 2 + offset
    for y in range(160, 175):
        for x in range(left, left + width, 2):
            frame[3 * (480 * y + x) + 1] = 255
    return frame


class AndroidFragment(TestCase):
    def test_pinned_sdk_fixture_and_routes(self):
        for app, digest in case["DIGESTS"].items():
            apk = case["ROOT"] / f"crates/orbita-apk/tests/{app}/{app.capitalize()}.apk"
            self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), digest)
            with ZipFile(apk) as package:
                dex = package.read("classes.dex")
                for symbol in (b"Landroid/app/Fragment;", b"getFragmentManager", b"replace",
                               b"commit", b"onAttach", b"onCreateView", b"onViewCreated",
                               b"onResume"):
                    self.assertIn(symbol, dex)
                if app == "caption":
                    self.assertIn(b"Ready", package.read("resources.arsc"))
                    self.assertNotIn(b"Ready", dex)
                    for symbol in (b"getActivity", b"getResources", b"getDefaultSharedPreferences",
                                   b"Remembered title", b"Caption saved"):
                        self.assertIn(symbol, dex)
                else:
                    self.assertIn(case["TITLES"][app].encode(), dex)
                    self.assertIn(b"Pressed", dex)
                if app == "fields":
                    self.assertIn(b"title", dex)
                    self.assertIn(b"label", dex)
                    self.assertNotIn(b"Stored field", package.read("resources.arsc"))
                self.assertEqual(b"setArguments" in dex, app in ("args", "choice"))
                self.assertEqual(b"Lpages/Page;" in dex, app == "choice")
                self.assertEqual(b"getArguments" in dex, app == "args")
                for method in (b"putString", b"getString"):
                    self.assertEqual(method in dex, app in ("args", "caption"))
                self.assertNotIn(b"Lorg/xmlpull/", dex)
            for arm in (True, False):
                argv = ["fragment", "--out", "target/fragment"] + (["--arm"] if arm else [])
                if app != "fragment":
                    argv += ["--app", app]
                check = Mock()
                with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                    case["main"]()
                args = check.call_args
                self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
                self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
                self.assertEqual(args.kwargs["seed"], "seed-android-" + app)
                self.assertEqual(args.kwargs["source"], f"/home/user/Загрузки/{apk.name}")
                self.assertEqual(args.kwargs["saved"], f"/home/user/Android/dev.orbita.{app}.apk")

    def test_callback_caption_click_and_reopen(self):
        visible = case["visible"]
        title = "Fragment ready"
        first = visible(sample(135), "page", title, {})
        self.assertIsNotNone(first)
        self.assertIsNone(visible(sample(43), "page", title, {}))
        self.assertIsNone(visible(sample(67), "page", title, first))
        self.assertIsNone(visible(sample(135), "page", "Pressed", first))
        self.assertIsNotNone(visible(sample(67), "page", "Pressed", first))
        self.assertIsNotNone(visible(sample(135), "page", title, first))
        self.assertIsNone(visible(sample(135, 1), "page", title, first))
        for width in (37, 43, 67):
            self.assertIsNone(visible(sample(width), "page", "Arguments ready", {}))
        self.assertIsNotNone(visible(sample(147), "page", "Arguments ready", {}))
        self.assertIsNotNone(visible(sample(99), "page", "Stored field", {}))
        self.assertIsNone(visible(sample(43), "page", "Stored field", {}))
        self.assertIsNotNone(visible(sample(111), "page", "Choice ready", {}))
        self.assertIsNone(visible(sample(135), "page", "Choice ready", {}))
        for app in case["DIGESTS"]:
            self.assertEqual([row[1] for row in case["steps"](app)], [944, 167, 944, 167])
            case["snapshot"](app, lambda _: None, "review")
            with self.assertRaises(RuntimeError):
                case["snapshot"](app, lambda _: b"unexpected", "reopened")

    def test_resource_and_persisted_caption_bind_to_this_package(self):
        steps = case["steps"]("caption")
        expected = tuple(event for step in steps for event in step[-1])
        self.assertEqual(expected, ((2, 2), (44, 51), (13, 13)) * 2)
        self.check_trace(expected)
        for step, width in zip(steps, (53, 119, 149, 119), strict=True):
            self.assertIsNotNone(case["visible"](sample(width), "page", step[3], {}))
            self.assertIsNone(case["visible"](sample(43), "page", step[3], {}))
        self.assertIsNone(case["visible"](sample(53), "page", steps[2][3], {}))
        record = case["caption_record"]()
        self.assertTrue(record.endswith(b"\x07caption\x02\x10\x00Remembered title"))
        snapshot = case["snapshot"]
        for stage in ("review", "installed", "opened"):
            with self.assertRaises(RuntimeError):
                snapshot("caption", lambda _: record, stage)
        for stage in ("pressed", "reopened", "pressed-again"):
            actual = snapshot("caption", lambda _: record, stage)
            self.assertEqual(actual["sha256"], hashlib.sha256(record).hexdigest())
            for pos in (10, 31, -1):
                damaged = bytearray(record)
                damaged[pos] ^= 1
                with self.assertRaises(RuntimeError):
                    snapshot("caption", lambda _: damaged, stage)
        with self.assertRaises(RuntimeError):
            snapshot("caption", lambda _: None, "reopened")

    def test_reject_incomplete_lifecycle_extra_tap_or_early_execution(self):
        for app, create in [("fragment", (31, 37)), ("args", (43, 49)), ("choice", (35, 42)),
                            ("fields", (37, 43))]:
            expected = tuple(event for step in case["steps"](app) for event in step[-1])
            self.assertEqual(expected, ((2, 2), create, (4, 4)) * 2)
            self.check_trace(expected)

    def check_trace(self, expected):
        for arm in (True, False):
            def log(pairs):
                if arm:
                    return trace.arm_fixture.READY + "\n" + "\n".join(
                        f"ARM64 APK EL0 code=128 calls={calls} steps={steps}"
                        for calls, steps in pairs)
                return "UEFI entry reached\nandroid offloaded to AP worker\n" + "\n".join(
                    f"native: Android ring3 pid={pid} code=128 calls={calls} steps={steps} elapsed_ms=0"
                    for pid, (calls, steps) in enumerate(pairs, 1))

            trace.audit(log(()), arm, ())
            trace.audit(log(expected), arm, expected)
            for pairs in (expected[:-1], expected + ((4, 4),),
                          (expected[0], (29, 35)) + expected[2:]):
                with self.assertRaises(RuntimeError):
                    trace.audit(log(pairs), arm, expected)
            with self.assertRaises((RuntimeError, ValueError)):
                trace.audit(log(expected[:1]), arm, ())
