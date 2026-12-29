"""Host checks only. Never call the APK on the build machine."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-toolbar.py")))
trace, visible = case["trace"], case["visible"]


def sample(*rows):
    # Artificial silhouettes only for testing the rejection predicate.
    frame = bytearray(480 * 1040 * 3)
    for center, width in rows:
        left = 240 - width // 2
        for y in range(center - 7, center + 8):
            for x in range(left, left + width, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class AndroidToolbar(TestCase):
    def test_original_signed_sdk_and_both_guest_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"onCreateOptionsMenu", b"setHasOptionsMenu", b"findItem",
                           b"setVisible", b"onOptionsItemSelected", b"getItemId",
                           b"Applied", b"Extra selected", b"Tapped page"):
                self.assertIn(symbol, dex)
            self.assertNotIn(b"Lorg/xmlpull/", dex)
            resources = package.read("res/menu/actions.xml")
            for title in (b"Apply", b"Extra action", b"Reset title"):
                self.assertIn(title, resources)
                self.assertNotIn(title, dex)
        for arm in (True, False):
            argv = ["toolbar", "--out", "target/toolbar"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-toolbar")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Toolbar.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.toolbar.apk")

    def test_sheet_header_order_hidden_entry_and_mask_continuity(self):
        first = sample((144, 144), (215, 112))
        initial = visible(first, "page", "Select action", {})
        self.assertIsNotNone(initial)
        self.assertIsNone(visible(first, "page", "Tapped page", initial))
        self.assertIsNone(visible(first, "short", "Apply", initial))
        short = sample((144, 110), (203, 43), (257, 76))
        masks = visible(short, "short", "Apply", initial)
        self.assertIsNotNone(masks)
        self.assertIsNone(visible(short, "full", "Apply", masks))
        self.assertIsNone(visible(short, "page", "Select action", initial))
        full = sample((144, 110), (203, 43), (257, 89), (311, 76))
        self.assertIsNotNone(visible(full, "full", "Apply", masks))
        self.assertIsNone(visible(full, "short", "Apply", masks))
        for malformed in (
            sample((144, 110), (203, 43), (257, 76), (311, 89)),
            sample((144, 110), (203, 76), (257, 43)),
            sample((144, 144), (203, 43), (257, 76)),
            sample((144, 110), (203, 45), (257, 76)),
        ):
            self.assertIsNone(visible(malformed, "short", "Apply", masks))

    def test_toggling_and_back_never_forge_application_events(self):
        self.assertEqual(trace.tap_point(944), (340, 944))
        self.assertEqual(trace.tap_point(215), (405, 215))
        self.assertEqual(trace.tap_point(case["BACK"]), (36, 90))
        steps = case["STEPS"]
        self.assertEqual([name for name, at, *rest in steps if at == (36, 90)],
                         ["back-to-page", "restored"])
        self.assertTrue(all(not group for _, at, _, _, group in steps if at in (144, (36, 90))))
        sequence = tuple(pair for *_, group in steps for pair in group)
        self.assertEqual(sequence, ((2, 2), (33, 43), (8, 11), (8, 14), (6, 14),
                                    (4, 4), (8, 11), (2, 2), (33, 43)))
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

    def test_storage_checked_even_on_dismissal(self):
        case["snapshot"](lambda _: None, "back-to-page")
        with self.assertRaises(RuntimeError):
            case["snapshot"](lambda _: b"unexpected", "back-to-page")
