"""Exercise the packaged launcher before a guest or a user volume is opened."""
import contextlib
import io
from pathlib import Path
import platform
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    bundle = runpy.run_path(str(HERE / "qemu-bundle.py"))
qemu_mode = runpy.run_path(str(HERE / "stage-esp.py"))["qemu_mode"]
acceleration = bundle["acceleration"]


class BundleProfileTests(unittest.TestCase):
    def test_windows_automatic_requires_whpx_in_the_actual_qemu(self):
        with patch.object(sys, "platform", "win32"), patch.object(platform, "machine", return_value="AMD64"), \
                patch.object(subprocess, "run") as probe:
            probe.return_value = subprocess.CompletedProcess([], 0, b"Accelerators supported:\nwhpx\ntcg\n")
            self.assertEqual(acceleration("qemu", "auto", True),
                             ["-accel", "whpx,kernel-irqchip=off", "-accel", "tcg", "-cpu", "max"])
            self.assertEqual(probe.call_args.args[0], ["qemu", "-accel", "help"])
            probe.return_value = subprocess.CompletedProcess([], 0, b"tcg\nfake-whpx\n")
            self.assertEqual(acceleration("qemu", "auto", True), ["-accel", "tcg", "-cpu", "qemu64,+rdrand"])

    def test_kvm_requires_a_device_and_automatic_fallback_uses_portable_cpu(self):
        with patch.object(sys, "platform", "linux"), patch.object(platform, "machine", return_value="x86_64"), \
                patch.object(Path, "exists", return_value=False) as exists, patch.object(subprocess, "run") as probe:
            self.assertEqual(acceleration("qemu", "auto", False), ["-accel", "tcg", "-cpu", "qemu64"])
            probe.assert_not_called()
            exists.return_value = True
            probe.return_value = subprocess.CompletedProcess([], 0, b"kvm\ntcg\n")
            self.assertEqual(acceleration("qemu", "auto", True),
                             ["-accel", "kvm", "-accel", "tcg", "-cpu", "max"])

    def test_explicit_cpu_does_not_probe_or_select_another_engine(self):
        with patch.object(subprocess, "run") as probe:
            for name, option, cpu in (("tcg", "tcg", "qemu64,+rdrand"),
                                      ("kvm", "kvm", "host"),
                                      ("whpx", "whpx,kernel-irqchip=off", "max")):
                self.assertEqual(acceleration("qemu", name, True), ["-accel", option, "-cpu", cpu])
            probe.assert_not_called()

    def launch(self, *args):
        captured = {}

        def capture(cmd, work, marker, resolution, *devices):
            path = work / "esp/orbita-mode.txt"
            captured.update(cmd=cmd, marker=marker, resolution=resolution,
                            mode=path.read_bytes() if path.exists() else None)

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for profile in bundle["MARKERS"]:
                boot = root / profile / "EFI/BOOT"
                boot.mkdir(parents=True)
                (boot / "BOOTX64.EFI").write_bytes(b"test")
            for path in ("code.fd", "vars.fd", "orbita-pkg.img"):
                (root / path).write_bytes(b"test")
            argv = ["run.py", *args, "--smoke", "--accel=tcg", "--qemu", sys.executable,
                    "--bundle", temp, "--code", str(root / "code.fd"), "--vars", str(root / "vars.fd")]
            main = bundle["main"]
            with patch.object(sys, "argv", argv), patch.dict(main.__globals__, smoke=capture), \
                    contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                main()
            self.assertFalse((root / "state").exists())
        return captured

    def test_desktop_mode_matches_guest_request_and_network_is_optional(self):
        default = self.launch()
        self.assertEqual(default["mode"], b"1280x720")
        self.assertEqual(default["resolution"], "1280x720")
        self.assertIn("e1000,netdev=lan", default["cmd"])
        self.assertIn("qemu64,+rdrand", default["cmd"])
        alternate = self.launch("desktop", "--resolution=1600x900", "--offline")
        self.assertEqual(alternate["mode"], b"1600x900")
        self.assertNotIn("-netdev", alternate["cmd"])
        self.assertEqual(alternate["cmd"][alternate["cmd"].index("-nic") + 1], "none")
        self.assertIsNone(self.launch("desktop", "--resolution=auto")["mode"])

    def test_non_desktop_profiles_cannot_inherit_the_gop_override(self):
        for profile in ("phone", "server"):
            self.assertIsNone(self.launch(profile)["mode"])
            with self.assertRaises(SystemExit):
                self.launch(profile, "--resolution", "1280x720")

    def test_windows_staging_does_not_truncate_a_valid_mode_on_bad_input(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            folder = root / "target/orbita-esp"
            folder.mkdir(parents=True)
            path = folder / "orbita-mode.txt"
            for mode in ("1280x720", "1600x900", "1920x1080"):
                qemu_mode(root, mode)
                self.assertEqual(path.read_bytes(), mode.encode())
            for bad in ("1920x1200", "0128x720", "1280×720", "1600x900\n", "auto", "", "1x2"):
                with self.assertRaises(ValueError):
                    qemu_mode(root, bad)
                self.assertEqual(path.read_bytes(), b"1920x1080")


if __name__ == "__main__":
    unittest.main()
