"""Host checks only. Never call the APK on the build machine."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-bootslots.py")))
trace, visible = case["trace"], case["visible"]


def sample(span, clear=13, opened=17):
    # Synthetic silhouettes validate only the frame rejection predicate.
    frame = bytearray(480 * 1040 * 3)
    for center, width, height in [(459, span, 18), (513, 113, clear), (575, 115, opened)]:
        left = 240 - width // 2
        for y in range(center - 7, center - 7 + height):
            for x in range(left, left + width, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class AndroidBootSlots(TestCase):
    def test_signed_sdk_two_dex_and_both_guest_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"SessionApplication", b"getApplicationContext", b"instance",
                           b"context", b"getPackageName", b"No session"):
                self.assertIn(symbol, dex)
            helper = package.read("classes2.dex")
            for symbol in (b"Ldev/orbita/bootslots/Session;", b"owner", b"current", b"close", b"open"):
                self.assertIn(symbol, helper)
            self.assertNotIn(b"SessionApplication", helper)
            self.assertNotIn(b"owner", dex)
        for arm in (True, False):
            argv = ["bootslots", "--out", "target/bootslots"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-bootslots")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/BootSlots.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.bootslots.apk")

    def test_status_and_both_button_shapes_must_match(self):
        first = sample(201)
        masks = visible(first, "home", "package", {})
        self.assertIsNotNone(masks)
        self.assertIsNone(visible(first, "home", "empty", masks))
        empty = visible(sample(109), "home", "empty", masks)
        self.assertIsNotNone(empty)
        self.assertIsNotNone(visible(first, "home", "package", masks | empty))
        for invalid in (sample(203), sample(109), sample(201, 17, 13),
                        sample(201, 13, 13), sample(201, 0), first[:-1]):
            self.assertIsNone(visible(invalid, "home", "package", masks))

    def test_real_paths_must_be_complete_before_and_after_clear(self):
        self.assertEqual([at for _, at, *_ in case["STEPS"]], [944, 513, 575, 513, 944])
        self.assertEqual([s for _, _, _, s, _ in case["STEPS"]],
                         ["package", "empty", "package", "empty", "package"])
        sequence = tuple(pair for *_, group in case["STEPS"] for pair in group)
        self.assertEqual(sequence, ((14, 17), (2, 2), (17, 21), (13, 16), (17, 20),
                                    (13, 16), (14, 17), (2, 2), (17, 21)))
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

    def test_static_slots_must_not_touch_private_storage(self):
        case["snapshot"](lambda _: None, "cleared-again")
        with self.assertRaises(RuntimeError):
            case["snapshot"](lambda _: b"unexpected", "cleared-again")
