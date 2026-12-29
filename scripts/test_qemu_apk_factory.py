"""Verify the offline AppComponentFactory test contract without a guest."""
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
    from test_qemu_apk_document import serial
    factory = runpy.run_path(str(HERE / "qemu-apk-factory.py"))
finally:
    sys.path.pop(0)


class FactoryTests(unittest.TestCase):
    def test_fixed_signed_example_and_fresh_disk_on_both_ports(self):
        for arm in (False, True):
            argv = ["factory", "--out", "test"] + (["--arm"] if arm else [])
            runner = Mock()
            with patch.dict(factory["release"], check=runner), patch.object(sys, "argv", argv):
                factory["main"]()
            args, params = runner.call_args
            self.assertEqual(args[2], HERE.parent / "crates/orbita-apk/tests/application/Application.apk")
            self.assertEqual(params["seed"], "seed-android-factory")
            self.assertEqual(params["source"], "/home/user/Загрузки/Application.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.application.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm})
            self.assertFalse(args[1].exists())

    def test_startup_and_both_activity_wrappers_are_mandatory(self):
        with redirect_stdout(io.StringIO()):
            self.check_events()

    def check_events(self):
        check, rows = factory["events"], factory["EVENTS"]
        for arm in (False, True):
            self.assertEqual(len(check(serial(arm, rows), arm)), 7)
            for invalid in [rows[1:], ((22, 24),) + rows[1:], ((31, 33),) + rows[1:],
                            rows[:1] + ((2, 2),) + rows[2:],
                            rows[:4] + ((2, 2),) + rows[5:], rows[:4] + rows[:1] + rows[4:],
                            rows[:-1], rows + rows[-1:]]:
                with self.assertRaises((RuntimeError, ValueError)):
                    check(serial(arm, invalid), arm)
            with self.assertRaises((RuntimeError, ValueError)):
                check(serial(arm, rows).replace("code=512", "code=516", 1), arm)


if __name__ == "__main__":
    unittest.main()
