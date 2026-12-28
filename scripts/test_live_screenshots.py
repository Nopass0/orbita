"""Exercise the guarded Live boot command without starting QEMU."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parent
LIVE = runpy.run_path(str(SCRIPTS / "qemu-live-telegram.py"))


class LiveScreenshots(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.inputs = [root / name for name in ("live.img", "code.fd", "vars.fd")]
        for path in self.inputs:
            path.write_bytes(path.name.encode())
        self.out = root / "proof"
        self.argv = ["qemu-live-telegram.py", *map(str, self.inputs), str(self.out),
                     "--screenshots", "--timeout", "105"]

    def boot(self, runner):
        with patch.object(sys, "argv", self.argv), patch.object(subprocess, "run", runner):
            LIVE["main"]()

    def test_desktop_owns_qmp_and_uses_guarded_usb(self):
        def runner(argv, check):
            self.assertTrue(check)
            pos = argv.index("--qemu")
            for flag in ("--large", "--assert-preview", "--assert-live-readonly"):
                self.assertIn(flag, argv[:pos])
            self.assertEqual(argv[argv.index("--boot-timeout") + 1], "105")
            self.assertNotIn("-qmp", argv)
            self.assertNotIn("--save-verifier", argv)
            self.assertIn(f"file={self.inputs[0]},format=raw,if=none,readonly=on,id=live", argv)
            self.assertIn(f"if=pflash,format=raw,readonly=on,file={self.inputs[1]}", argv)
            self.assertIn(f"if=pflash,format=raw,file={self.out / 'vars.fd'}", argv)
            self.assertEqual(argv[argv.index("-nic") + 1], "none")
            for guard in ("sata", "nvme", "virtio"):
                self.assertTrue((self.out / f"{guard}.raw").is_file())
            (self.out / "result.json").write_text('{"live_click_dismissed_without_save":true}')

        self.boot(runner)
        result = json.loads((self.out / "result.json").read_text())
        self.assertTrue(result["guards_unchanged"])
        self.assertEqual(result["sha256"], LIVE["digest"](self.inputs[0]))

    def test_failed_proof_still_reports_guard_damage(self):
        def runner(argv, check):
            for guard in ("sata", "nvme", "virtio"):
                with (self.out / f"{guard}.raw").open("r+b") as disk:
                    disk.seek(3 * 1024 * 1024)
                    disk.write(b"unexpected")
            raise subprocess.CalledProcessError(1, argv)

        with self.assertRaisesRegex(RuntimeError, r"sata\.raw.*nvme\.raw.*virtio\.raw"):
            self.boot(runner)

    def test_save_or_missing_result_is_not_a_live_pass(self):
        for data in ({}, {"live_click_dismissed_without_save": True, "explicit_save": True}):
            with self.subTest(data=data):
                self.out = self.out.parent / f"proof-{len(data)}"
                self.argv[4] = str(self.out)

                def runner(argv, check):
                    (self.out / "result.json").write_text(json.dumps(data))

                with self.assertRaisesRegex(RuntimeError, "read-only"):
                    self.boot(runner)

    def test_cannot_report_another_suite_without_running_it(self):
        for mode in ("--low-memory", "--expect-v8", "--expect-commands"):
            with self.subTest(mode=mode), patch.object(sys, "argv", self.argv + [mode]), \
                    patch("argparse.ArgumentParser.error", side_effect=ValueError("invalid")):
                with self.assertRaisesRegex(ValueError, "invalid"):
                    LIVE["main"]()
                self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
