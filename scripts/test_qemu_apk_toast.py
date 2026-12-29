"""Check the release pins, fixture routing, visual criteria and execution evidence."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    toast = runpy.run_path(str(HERE / "qemu-apk-toast.py"))
finally:
    sys.path.pop(0)


def serial(arm, rows):
    lines = ([toast["arm_fixture"].READY] if arm else
             ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(rows, 21):
        data = f"code=512 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + data if arm else
                     f"native: Android ring3 pid={pid} {data} elapsed_ms=1")
    return "\n".join(lines)


class ToastTests(unittest.TestCase):
    def test_exact_events_only(self):
        with redirect_stdout(io.StringIO()):
            for arm in (False, True):
                check = toast["events"]
                rows = toast["EVENTS"]
                self.assertEqual(len(check(serial(arm, rows), arm)), 2)
                for bad in (rows[:-1], rows[::-1], rows + rows, ((2, 2), (7, 10))):
                    with self.assertRaises((RuntimeError, ValueError)):
                        check(serial(arm, bad), arm)
                changed = serial(arm, rows).replace("code=512", "code=516", 1)
                with self.assertRaises((RuntimeError, ValueError)):
                    check(changed, arm)

    def test_requires_both_lines_and_a_clear_activity_area(self):
        pixels = bytearray(3 * 480 * 1040)

        def line(y):
            for row in range(y, y + 9):
                p = 3 * (480 * row + 198)
                pixels[p:p+216] = bytes([200]) * 216

        self.assertFalse(toast["visible"](pixels))
        line(909)
        self.assertFalse(toast["visible"](pixels))
        line(932)
        self.assertTrue(toast["visible"](pixels))
        line(400)
        self.assertFalse(toast["visible"](pixels))

    def test_bad_apk_never_reaches_the_guest_or_signer(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "other.apk"
            path.write_bytes(bytes(toast["APK"][1]))
            check = Mock()
            argv = ["toast", "--apk", str(path), "--apksig", str(path), "--out", "test"]
            with patch.dict(toast["release"], check=check), patch.object(sys, "argv", argv), \
                    patch.object(toast["subprocess"], "run") as verify:
                with self.assertRaises(RuntimeError):
                    toast["main"]()
                check.assert_not_called()
                verify.assert_not_called()

    def test_separate_approved_seed_and_certificate(self):
        for arm in (False, True):
            check, files = Mock(), Mock()
            argv = ["toast", "--apk", "Toast.apk", "--apksig", "tool.jar", "--out", "test"]
            if arm:
                argv.append("--arm")
            with patch.dict(toast["release"], materialize=files, check=check), \
                    patch.object(sys, "argv", argv), patch.object(toast["subprocess"], "run") as verify:
                toast["main"]()
            self.assertEqual(files.call_count, 2)
            self.assertEqual(files.call_args_list[0].args[0], toast["APK"])
            self.assertFalse(files.call_args_list[0].args[-1])
            self.assertEqual(verify.call_args.args[0][-1], "--toast")
            args, params = check.call_args
            self.assertEqual(params["seed"], "seed-toast-apk=" + str(args[2]))
            self.assertEqual(params["source"], "/home/user/Загрузки/Toast.apk")
            self.assertEqual(params["saved"],
                             "/home/user/Android/com.thehellomaker.helloworldtoast.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm})


if __name__ == "__main__":
    unittest.main()
