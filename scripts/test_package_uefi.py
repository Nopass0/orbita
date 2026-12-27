"""Isolated UEFI bundler tests. No kernel build, network or emulator required."""

import hashlib
import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
from zipfile import BadZipFile, ZipFile

spec = importlib.util.spec_from_file_location("bundle", Path(__file__).with_name("package-uefi.py"))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class BundleTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.output = root / "portable zip" / "a.zip"
        self.profiles = {}
        for profile in bundle.PROFILES:
            image = bytearray(512)
            image[:2] = b"MZ"
            struct.pack_into("<I", image, 60, 128)
            struct.pack_into("<4sH", image, 128, b"PE\0\0", 0x8664)
            struct.pack_into("<H", image, 152, 0x20B)
            struct.pack_into("<H", image, 220, 10)
            path = root / f"{profile}.efi"
            path.write_bytes(image + profile.encode("ascii"))
            self.profiles[profile] = path
        volume = bytearray(1024)
        struct.pack_into("<H", volume, 11, 512)
        struct.pack_into("<I", volume, 32, 2)
        volume[510:512] = b"\x55\xaa"
        self.packages = root / "apps.img"
        self.packages.write_bytes(volume)

    def test_stale_firmware_kept_out_of_all_three_profiles(self):
        for profile, path in self.profiles.items():
            saved = path.read_bytes()
            with self.subTest(profile=profile):
                path.write_bytes(saved + b"expected a static x86-64 ELF program")
                with self.assertRaisesRegex(ValueError, "Linux source importer"):
                    bundle.assemble(self.output, self.profiles, self.packages)
                self.assertFalse(self.output.exists())
                path.write_bytes(saved)

    def test_exact_portable_contents_and_reproducible_checksum(self):
        checksum = bundle.assemble(self.output, self.profiles, self.packages)
        self.assertEqual(checksum, hashlib.sha256(self.output.read_bytes()).hexdigest())
        with ZipFile(self.output) as archive:
            self.assertEqual(len(archive.namelist()), 12)
            for name in ("orbita_sensors.py", "orbita_port.py"):
                self.assertEqual(archive.read(name), (bundle.HERE / name).read_bytes())
            self.assertEqual(archive.read("orbita_camera.py"), (bundle.HERE / "orbita_camera.py").read_bytes())
            self.assertEqual(archive.read("camera.mjpg"), b"".join(bundle.camera_frames(bundle.DEMO)))
            self.assertEqual(archive.read("orbita_devices.py"), (bundle.HERE / "orbita_devices.py").read_bytes())
            self.assertEqual(archive.read("orbita_disk.py"), (bundle.HERE / "orbita_disk.py").read_bytes())
            for name, path in self.profiles.items():
                self.assertEqual(archive.read(f"{name}/EFI/BOOT/BOOTX64.EFI"), path.read_bytes())
            self.assertEqual(archive.read("orbita-pkg.img"), self.packages.read_bytes())
            self.assertEqual(archive.read("run.py"), (bundle.HERE / "qemu-bundle.py").read_bytes())
            self.assertEqual(archive.read("README.txt"), (bundle.HERE / "bundle-readme.txt").read_bytes())
        another = self.output.with_name("b.zip")
        self.assertEqual(checksum, bundle.assemble(another, self.profiles, self.packages))

    def test_existing_destination_and_input_collisions_are_untouched(self):
        self.output.parent.mkdir()
        self.output.write_bytes(b"do not replace")
        for dest in [self.output, self.packages, *self.profiles.values()]:
            before = dest.read_bytes()
            with self.assertRaises(FileExistsError):
                bundle.assemble(dest, self.profiles, self.packages)
            self.assertEqual(before, dest.read_bytes())

    def test_bad_inputs_and_verification_failure_leave_no_archive(self):
        with patch.object(bundle, "digest", side_effect=[b"first", b"changed"]):
            with self.assertRaises(BadZipFile):
                bundle.assemble(self.output, self.profiles, self.packages)
        self.assertFalse(self.output.exists())
        for path in [self.packages, self.profiles["phone"]]:
            original = path.read_bytes()
            path.write_bytes(original[:128])
            with self.assertRaises(ValueError):
                bundle.assemble(self.output, self.profiles, self.packages)
            self.assertFalse(self.output.exists())
            path.write_bytes(original)


if __name__ == "__main__":
    unittest.main()
