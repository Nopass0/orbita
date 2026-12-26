"""Test tool discovery using an isolated copy of the VS 18 Insiders layout."""
import os
from pathlib import Path
import tempfile
import unittest

from vm_software import commands, configure_windows


class SoftwareTests(unittest.TestCase):
    def test_insiders_with_spaces_and_ninja_outside_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            pf = Path(tmp) / "Program Files"
            vs = pf / "Microsoft Visual Studio/18/Insiders"
            pkg = vs / "Common7/IDE/CommonExtensions/Microsoft/CMake"
            for tool in (pkg / "CMake/bin/cmake.exe", pkg / "Ninja/ninja.exe",
                         vs / "VC/Tools/Llvm/x64/bin/libclang.dll"):
                tool.parent.mkdir(parents=True)
                tool.touch(mode=0o700)
            env = {"ProgramFiles": str(pf), "ProgramFiles(x86)": tmp, "PATH": tmp}
            configure_windows(env)
            self.assertEqual(Path(env["LIBCLANG_PATH"]), vs / "VC/Tools/Llvm/x64/bin")
            parts = env["PATH"].split(os.pathsep)
            self.assertIn(str(pkg / "Ninja"), parts)
            self.assertIn(str(pkg / "CMake/bin"), parts)
            self.assertEqual(parts[-1], tmp)

    def test_missing_pair_explains_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(RuntimeError, "CMake tools"):
                configure_windows({"ProgramFiles": tmp, "ProgramFiles(x86)": tmp, "PATH": tmp})

    def test_test_kit_uses_its_own_build_directory_and_disk(self):
        kernel, run = commands("desktop-test")
        self.assertEqual(kernel, ["cargo", "kernel", "--locked", "--features", "test-kit",
                                  "--target-dir", "target/orbita-vm-test"])
        self.assertIn("target/orbita-vm-test/x86_64-orbita-uefi/release/orbita-kernel.efi", run)
        self.assertIn("target/orbita-vm-test-5g.img", run)
        self.assertIn("software,window", run)
        self.assertIn("--window", run)
        self.assertIn("--network", run)
        self.assertNotIn("--host-loopback", run)
        self.assertNotIn("--phone", run)

    def test_launch_rebuilds_matching_kernel_and_separates_disks(self):
        for profile in ("terminal", "phone", "desktop"):
            kernel, run = commands(profile)
            self.assertEqual(kernel[:3], ["cargo", "kernel", "--locked"])
            self.assertIn("--accel=software", run)
            self.assertIn("--network", run)
            self.assertNotIn("--host-loopback", run)
            self.assertEqual("--window" in run, profile != "terminal")
            self.assertEqual("--phone" in run, profile == "phone")
            self.assertEqual("--target-dir" in kernel, profile == "phone")
            self.assertIn("target/orbita-vm-phone-5g.img" if profile == "phone"
                          else "target/orbita-vm-5g.img", run)


if __name__ == "__main__":
    unittest.main()
