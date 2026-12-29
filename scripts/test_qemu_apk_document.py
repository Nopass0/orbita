"""Exercise the offline document fixture and evidence checks without a guest."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    document = runpy.run_path(str(HERE / "qemu-apk-document.py"))
finally:
    sys.path.pop(0)


def serial(arm, records):
    lines = ([document["arm_fixture"].READY] if arm else
             ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(records, 11):
        cost = f"code=512 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + cost if arm else
                     f"native: Android ring3 pid={pid} {cost} elapsed_ms=1")
    return "\n".join(lines)


def screen(*labels):
    frame = bytearray(3 * 480 * 1040)

    def rectangle(first, last, x, width, rgb):
        for y in range(first, last):
            p = 3 * (480 * y + x)
            frame[p:p+3*width] = bytes(rgb) * width

    for center in [500, 564, 628]:
        rectangle(center - 22, center + 22, 90, 316, [5, 21, 88])
    for y in labels:
        rectangle(y, y + 12, 150, 80, [216, 216, 217])
    return frame


class DocumentTests(unittest.TestCase):
    def test_only_offline_signed_example_and_temporary_disk_on_both_ports(self):
        for arm in (False, True):
            argv = ["document", "--out", "test"]
            if arm:
                argv.append("--arm")
            runner = Mock()
            with patch.dict(document["release"], check=runner), patch.object(sys, "argv", argv):
                document["main"]()
            args, params = runner.call_args
            self.assertEqual(args[2], HERE.parent / "crates/orbita-apk/tests/attach/Attachment.apk")
            self.assertEqual(params["seed"], "seed-android-document")
            self.assertEqual(params["source"], "/home/user/Загрузки/Attachment.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.attach.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm})
            self.assertFalse(args[1].exists())

    def test_unchanged_gui_or_missing_result_line_fails(self):
        changed, before = document["changed"], screen()
        self.assertEqual(document["choices"](before), [500, 564, 628])
        for labels in [(), (390, 440), (390, 675), (440, 675)]:
            self.assertFalse(changed(before, screen(*labels)))
        self.assertTrue(changed(before, screen(390, 440, 675)))

    def test_third_button_cannot_fall_back_to_another_choice(self):
        with self.assertRaises(RuntimeError):
            document["content"]["choose"](None, screen(), "test", 3, False)

    def test_events_require_both_cancel_and_the_cursor_branch(self):
        check, rows = document["events"], document["EVENTS"]
        with redirect_stdout(io.StringIO()):
            for arm in (False, True):
                self.assertEqual(len(check(serial(arm, rows), arm)), 6)
                for invalid in [rows[:2] + rows[4:], rows[:-1], rows[:4] + rows[2:4],
                                rows[:-1] + ((80, 109),), rows + rows[-1:]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        check(serial(arm, invalid), arm)
                altered = serial(arm, rows).replace("code=512", "code=516", 1)
                with self.assertRaises((RuntimeError, ValueError)):
                    check(altered, arm)


if __name__ == "__main__":
    unittest.main()
