"""Host checks only. Never call the APK on the build machine."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-opentext.py")))
trace, visible = case["trace"], case["visible"]


def sample(span, button=105):
    frame = bytearray(480 * 1040 * 3)
    for center, width in [(490, span), (544, button)]:
        left = 240 - width // 2
        for y in range(center - 7, center + 8):
            for x in range(left, left + width, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class AndroidOpenText(TestCase):
    def test_signed_package_and_both_guest_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        self.assertEqual(apk.read_bytes()[:4], b"PK\x03\x04")
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"android.intent.action.OPEN_DOCUMENT", b"android.intent.category.OPENABLE",
                           b"text/*", b"openInputStream", b"Ljava/io/ByteArrayOutputStream;",
                           b"onActivityResult", b"toByteArray", b"UTF_8"):
                self.assertIn(symbol, dex)
            self.assertNotIn(case["DATA"], dex)
        self.assertEqual(len(case["DATA"]), 23)
        for split in (8, 16):
            with self.assertRaises(UnicodeDecodeError):
                case["DATA"][:split].decode()
        for arm in (True, False):
            argv = ["opentext", "--out", "target/opentext"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-opentext")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/OpenText.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.opentext.apk")

    def test_visible_rows_and_native_event_order(self):
        initial = visible(sample(187), "main", "Select a document", {})
        self.assertIsNotNone(initial)
        cancelled = visible(sample(99), "main", "Cancelled", initial)
        self.assertIsNotNone(cancelled)
        status = case["DATA"].decode()
        self.assertIsNotNone(visible(sample(163), "main", status, initial | cancelled))
        for bad in (sample(187), sample(99), sample(163, 0), sample(163, 107)):
            self.assertIsNone(visible(bad, "main", status, initial | cancelled))
        steps = case["STEPS"]
        self.assertEqual(tuple(frame for frame, _ in steps),
                         ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                          "document-picker", "document-confirm", "document"))
        self.assertEqual(tuple(len(group) for _, group in steps), (2, 1, 0, 1, 1, 0, 1))
        sequence = tuple(event for _, group in steps for event in group)
        self.assertEqual(sequence, case["EVENTS"])
        self.assertEqual(sequence, ((2, 2), (10, 12), (9, 10), (4, 8), (9, 10), (29, 45)))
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

    def test_no_install_before_approval_or_side_effects_during_read(self):
        expected = case["APK"].read_bytes()
        for installed in (False, True):
            disk = {case["SOURCE"]: expected, case["FILE"]: case["DATA"],
                    case["SAVED"]: expected if installed else None, case["STATE"]: None}
            case["unchanged"](disk.get, expected, installed)
            for path, value in disk.items():
                modified = disk | {path: b"changed" if value else expected}
                with self.assertRaises(RuntimeError):
                    case["unchanged"](modified.get, expected, installed)
