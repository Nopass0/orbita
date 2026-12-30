"""Offline protection and publication checks for the separate APK USB profile."""
import hashlib
from pathlib import Path
import runpy
import shutil
import tempfile
import unittest
from unittest.mock import patch

import desktop_usb

API = runpy.run_path(str(Path(__file__).with_name("make-apk-probe-usb.py")))
SAMPLE = runpy.run_path(str(Path(__file__).with_name("test_make_live_usb.py")))["sample_efi"]
BUILD = API["build"]
PLAN = API["plan"]
DESKTOP = API["DESKTOP"]


class ApkProbeUsbTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.efi = self.root / "probe.efi"
        self.boot = SAMPLE() + b"usb: protected BOT capacity="
        self.efi.write_bytes(self.boot + API["MARKER"])
        self.apk = self.root / "original.apk"
        self.apk.write_bytes(b"original")
        self.program = self.root / "Small"
        self.program.write_bytes(b"x" * 4096)
        self.out = self.root / "probe.img"
        self.args = self.efi, self.apk, self.program
        self.pin = len(b"original"), hashlib.sha256(b"original").hexdigest()
        pins = patch.dict(BUILD.__globals__, PIN=self.pin)
        pins.start()
        self.addCleanup(pins.stop)

    def test_only_the_explicit_protected_test_loader_is_eligible(self):
        for loader in (self.boot, SAMPLE() + API["MARKER"], b"MZ" + API["MARKER"]):
            self.efi.write_bytes(loader)
            with self.assertRaises(ValueError):
                PLAN(*self.args)

    def test_rejects_size_digest_and_symlink_before_image_creation(self):
        with patch.object(desktop_usb, "create") as create:
            for data in (b"", b"altered!"):
                self.apk.write_bytes(data)
                with self.assertRaisesRegex(ValueError, "original Telegram"):
                    BUILD(self.out, *self.args)
            original = self.root / "target"
            original.write_bytes(b"original")
            self.apk.unlink()
            self.apk.symlink_to(original)
            with self.assertRaisesRegex(ValueError, "regular input"):
                BUILD(self.out, *self.args)
            create.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_catalog_and_capacity_checks_apply_before_publication(self):
        files, expected = PLAN(*self.args)
        self.assertEqual(files, [(self.program, "/programs/Small"), (self.apk, "/TGFOSS.APK")])
        self.assertEqual(expected["/TGFOSS.APK"], self.pin)
        with patch.object(desktop_usb, "SECTORS", 1), self.assertRaises(ValueError):
            PLAN(*self.args)
        self.program.write_bytes(b"z" * (1 << 20))
        with self.assertRaisesRegex(ValueError, "require a system"):
            PLAN(*self.args)
        self.program.unlink()
        with self.assertRaises(FileNotFoundError):
            PLAN(*self.args)

    def test_output_may_never_be_an_existing_file_or_link(self):
        self.out.write_bytes(b"old image")
        with self.assertRaises(FileExistsError):
            BUILD(self.out, *self.args)
        self.assertEqual(self.out.read_bytes(), b"old image")
        self.out.unlink()
        self.out.symlink_to(self.root / "absent")
        with self.assertRaises(FileExistsError):
            BUILD(self.out, *self.args)
        self.assertTrue(self.out.is_symlink())

    def publish(self, bad=None, race=False):
        entries, expected = PLAN(*self.args)
        read = []

        def create(image, efi, files, *, sectors):
            self.assertEqual(efi, self.efi)
            self.assertEqual(files, entries)
            self.assertEqual(sectors, 448 * 2048)
            image.write_bytes(b"q" * 512)
            if race:
                self.out.write_bytes(b"winner")
            return {"capacity": 1}

        def readback(image, name):
            self.assertTrue(image.is_file())
            read.append(name)
            return (1, "bad") if name == bad else expected[name]

        with patch.object(desktop_usb, "create", create), patch.object(desktop_usb, "CAPACITY", 1), \
                patch.dict(DESKTOP, readback=readback), \
                patch.dict(DESKTOP, require_archive_only=lambda volume, *, embedded: self.assertTrue(embedded)):
            report = BUILD(self.out, *self.args)
        self.assertEqual(read, list(expected))
        return report

    def test_checks_the_loader_program_and_apk_before_publication(self):
        for name in (DESKTOP["LOADER"], "/programs/Small", "/TGFOSS.APK"):
            with self.assertRaisesRegex(ValueError, "FAT readback mismatch"):
                self.publish(bad=name)
            self.assertFalse(self.out.exists())
        report = self.publish()
        self.assertTrue(report["write_protection_required"])
        self.assertEqual(report["files"]["/TGFOSS.APK"]["sha256"], self.pin[1])
        self.assertEqual(report["sha256"], hashlib.sha256(self.out.read_bytes()).hexdigest())

    @unittest.skipUnless(all(shutil.which(x) for x in ("mkfs.fat", "mcopy", "mmd", "mdir")),
                         "requires dosfstools and mtools")
    def test_dosfstools_roundtrip_on_small_sparse_synthetic_medium(self):
        # Only the test selects the smallest accepted FAT32 geometry.
        # No real EFI, desktop executable or Telegram APK is distributed.
        sectors = 66 * 2048
        capacity = desktop_usb.START + sectors + 2048
        with patch.object(desktop_usb, "SECTORS", sectors), patch.object(desktop_usb, "CAPACITY", capacity):
            report = BUILD(self.out, *self.args)
        self.assertEqual(report["fat32"]["capacity"], capacity)
        self.assertEqual(report["bytes"], capacity * 512)
        self.assertEqual(DESKTOP["readback"](self.out, "/TGFOSS.APK"), self.pin)

    def test_concurrent_publisher_wins_without_damage(self):
        with self.assertRaises(FileExistsError):
            self.publish(race=True)
        self.assertEqual(self.out.read_bytes(), b"winner")


if __name__ == "__main__":
    unittest.main()
