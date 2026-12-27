"""Checks for native Android test-kit instrumentation."""
import unittest
try:
    from .check_android_native import check, check_preview
except ImportError:
    from check_android_native import check, check_preview

BOOT = "UEFI entry reached\r\nandroid offloaded to AP worker\r\n"
EVENT = "native: Android ring3 pid=101 code=582 calls=20 steps=24 elapsed_ms=8\r\n"


class AndroidNative(unittest.TestCase):
    def test_metadata_preview_is_distinct_from_review_of_executable_code(self):
        boot = "UEFI entry reached\r\n"
        check_preview(boot)
        for log in ("", boot + boot, BOOT, boot + EVENT, boot + "native: Android ring3",
                    boot + "PANIC:", boot + "panicked at", boot + "Exception Type"):
            with self.assertRaises(ValueError):
                check_preview(log)
        with self.assertRaises(ValueError):
            check(boot, review_only=True)

    def test_running_counts(self):
        second = EVENT.replace("pid=101", "pid=102")
        self.assertEqual(check(BOOT + EVENT + second), (2, 40, 8, 16))

    def test_no_execution_until_launch(self):
        self.assertEqual(check(BOOT, review_only=True), (0, 0, 0, 0))
        with self.assertRaises(ValueError):
            check(BOOT + EVENT, review_only=True)
        with self.assertRaises(ValueError):
            check(BOOT)

    def test_bad_evidence(self):
        for log in (BOOT + EVENT * 2, BOOT * 2 + EVENT, BOOT + EVENT + "PANIC:",
                    BOOT + EVENT.rstrip()[:-1], BOOT + EVENT.replace("24", "10"),
                    BOOT + EVENT.replace("24", "4097"), BOOT + EVENT.replace("24", "20")):
            with self.assertRaises(ValueError, msg=log):
                check(log)
        self.assertEqual(check(BOOT + EVENT.replace("24", "20"), require_compute=False), (1, 20, 0, 8))


if __name__ == "__main__":
    unittest.main()
