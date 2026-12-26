"""Build-independent checks for the official USB host utility ZIP."""
import hashlib
import json
from pathlib import Path
import runpy
import stat
import struct
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zipfile

import vm_distribution_notices as notices

USB = runpy.run_path(str(Path(__file__).with_name("package-phone-usb.py")))


def pe(subsystem):
    data = bytearray(192)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 60, 64)
    data[64:70] = b"PE\0\0\x64\x86"
    data[88:90] = b"\x0b\x02"
    struct.pack_into("<H", data, 64 + 24 + 68, subsystem)
    return data


class Package(unittest.TestCase):
    def test_binary_matches_exactly_one_non_test_target(self):
        event = {"reason": "compiler-artifact", "target": {"kind": ["bin"], "name": "orbita-phone-usb"},
                 "profile": {"test": False}, "executable": "path/to/binary"}
        self.assertEqual(USB["binary"]([event]), Path("path/to/binary"))
        with self.assertRaises(ValueError):
            USB["binary"]([event, event])
        with self.assertRaises(ValueError):
            USB["binary"]([{**event, "profile": {"test": True}}])

    def test_packaging_rejects_firmware_and_wrong_os(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "orbita-phone-usb.exe"
            path.write_bytes(pe(10))
            with self.assertRaises(ValueError):
                USB["executable"](path, USB["WINDOWS"])
            path.write_bytes(pe(3))
            with self.assertRaises(ValueError):
                USB["executable"](path, USB["LINUX"])

    def test_windows_linux_archive_excludes_devices_firmware_and_reports(self):
        with TemporaryDirectory() as tmp, patch.object(notices, "dependencies", return_value={}):
            folder = Path(tmp)
            for name in ("report.html", "private-key.der", "adb.exe", "boot.img"):
                (folder / name).write_bytes(b"private")
            elf = b"\x7fELF\x02\x01" + b"\0" * 12 + b"\x3e\0"
            for host, program, data in ((USB["WINDOWS"], "orbita-phone-usb.exe", pe(3)),
                                        (USB["LINUX"], "orbita-phone-usb", elf)):
                out = folder / (host + ".zip")
                path = folder / program
                path.write_bytes(data)
                USB["archive"](out, host, path)
                members = {program, "SHA256SUMS.txt", "README.md", "THIRD-PARTY.txt"}
                with zipfile.ZipFile(out) as payload:
                    if host == USB["WINDOWS"]:
                        members.add("Scan-USB.cmd")
                        command = payload.read("Scan-USB.cmd")
                        self.assertIn(b"scan --html", command)
                        self.assertNotIn(b" boot ", command)
                    self.assertEqual(set(payload.namelist()), members)
                    self.assertTrue(payload.getinfo(program).external_attr >> 16 & stat.S_IXUSR)
                    self.assertIn(hashlib.sha256(data).hexdigest(), payload.read("SHA256SUMS.txt").decode())
                    self.assertIn("Orbita Phone USB", payload.read("THIRD-PARTY.txt").decode())
                with self.assertRaises(FileExistsError):
                    USB["archive"](out, host, path)

    def test_notices_resolve_only_selected_package(self):
        def cargo(_root, command, *args):
            if command == "tree":
                self.assertIn("orbita-phone-usb", args)
                self.assertNotIn("--features", args)
                return "orbita-phone-usb v0.1.0\n"
            self.assertEqual(command, "metadata")
            return json.dumps({"packages": [{"name": "orbita-phone-usb", "version": "0.1.0"}]})
        with patch.object(notices, "cargo", cargo):
            self.assertEqual(list(notices.dependencies(Path("."), USB["LINUX"], phone_usb=True)),
                             ["orbita-phone-usb-0.1.0"])


if __name__ == "__main__":
    unittest.main()
