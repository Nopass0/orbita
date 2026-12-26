"""Host checks for the direct test-kit launch contract and acceptance markers."""
from argparse import Namespace
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent
KIT = runpy.run_path(str(SCRIPTS / "test-kit-vm.py"))
LOG = """Orbita OS: native VM direct entry
Orbita OS: test-kit ready, new files=14
Orbita VM: Vulkan UI submitted 1280x800 layers=4 scene=188 textures=512
Orbita OS: gui first frame on Vulkan (Orbita VM)
"""


class NativeTests(unittest.TestCase):
    def test_requires_direct_offline_boot_and_real_composition(self):
        verified = KIT["verified"]
        self.assertTrue(verified(LOG))
        self.assertFalse(verified(LOG.replace("direct entry", "unknown")))
        self.assertFalse(verified(LOG.replace("1280x800", "480x1040")))
        self.assertFalse(verified(LOG.replace("layers=4", "layers=0")))
        for extra in ("PANIC:", "UEFI entry reached", "private Ethernet", "test-kit unavailable"):
            with self.assertRaises(RuntimeError):
                verified(LOG + extra)

    def test_only_the_first_boot_can_seed_test_files(self):
        verified = KIT["verified"]
        restart = LOG.replace("files=14", "files=0")
        self.assertTrue(verified(restart, False))
        for log, first in [(LOG, False), (restart, True), (LOG.replace("test-kit", "desktop"), True)]:
            with self.assertRaises(RuntimeError):
                verified(log, first)

    def test_direct_boot_uses_temporary_storage_without_network_or_host_devices(self):
        work = Path("my run")
        command, disk = KIT["launch"](Namespace(bundle=None, vm=Path("vm"), efi=Path("kit"),
                                                accel="software"), work)
        self.assertEqual(command[1:], ["boot", Path("kit").resolve(), work / "user.img",
                                       "--window", "--accel=software"])
        self.assertEqual(disk.parent, work)

    @unittest.skipUnless(os.name == "posix", "POSIX launcher")
    def test_relocated_linux_launcher_preserves_paths_and_validates_flags(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            folder = work / "Пример VM"
            (folder / "bin").mkdir(parents=True)
            (folder / "EFI/BOOT").mkdir(parents=True)
            efi = folder / "EFI/BOOT/BOOTX64.EFI"
            efi.touch()
            launcher = folder / "Start-Orbita.sh"
            shutil.copyfile(SCRIPTS / "test-kit-vm.sh", launcher)
            # Only inspect launcher arguments here. A real VM is checked by
            # test-kit-vm.py with an actual guest disk and Vulkan output.
            vm = folder / "bin/orbita-vm"
            vm.write_text("#!/bin/sh\nprintf '%s\\n' \"$@\"\n")
            vm.chmod(0o700)
            env = dict(os.environ, XDG_DATA_HOME=str(work / "user data"))
            cmd, disk = KIT["launch"](Namespace(bundle=folder), work)

            def run(argv):
                return subprocess.run(argv, env=env, cwd=work, capture_output=True, text=True, timeout=8)

            args = ["boot", str(efi), str(disk), "--window", "--accel=auto"]
            self.assertEqual(run(cmd).stdout.splitlines(), args)
            self.assertTrue(disk.parent.is_dir())
            self.assertEqual(run(cmd[:-1]).stdout.splitlines(), args + ["--network"])
            self.assertEqual(run(cmd[:-1] + ["--host-loopback"]).returncode, 2)
            self.assertEqual(run(cmd + ["--network"]).returncode, 2)
            efi.unlink()
            self.assertEqual(run(cmd).returncode, 1)


if __name__ == "__main__":
    unittest.main()
