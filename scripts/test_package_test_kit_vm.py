"""Packaging checks independent of a runner VM, Git and platform SDKs."""
import hashlib
from pathlib import Path
import runpy
import stat
import struct
import tempfile
import unittest
import zipfile

KIT = runpy.run_path(str(Path(__file__).with_name("package-test-kit-vm.py")))


class PackagingTests(unittest.TestCase):
    def test_only_direct_test_profile_is_accepted(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "input.efi"
            image = bytearray(192)
            image[:2] = b"MZ"
            struct.pack_into("<I", image, 60, 64)
            image[64:70] = b"PE\0\0\x64\x86"
            image[88:90] = b"\x0b\x02"
            struct.pack_into("<H", image, 64 + 24 + 68, 10)
            image.extend(b"orbita_vm_boot_v1\0GUI desktop\0Lab/Apps/hello.orbimg\0")
            path.write_bytes(image)
            with self.assertRaises(ValueError):
                KIT["kernel"](path)
            image.extend(b"test-kit ready")
            path.write_bytes(image)
            self.assertEqual(KIT["kernel"](path), image)
            for marker in (b"iced-x86", b"run: unsupported ELF image"):
                path.write_bytes(image + marker)
                with self.assertRaisesRegex(ValueError, "hosted x86 decoder|Linux source importer"):
                    KIT["kernel"](path)
            path.write_bytes(image.replace(b"hello.orbimg", b"hello.elf"))
            with self.assertRaises(ValueError):
                KIT["kernel"](path)
            for marker in (b"web-online: ", b"CONNECT ", b"host.orbita.test"):
                path.write_bytes(image + marker)
                with self.assertRaisesRegex(ValueError, "network probe"):
                    KIT["kernel"](path)
            image[68:70] = b"\x64\xaa"
            path.write_bytes(image)
            with self.assertRaises(ValueError):
                KIT["kernel"](path)
            for bad in (b"", b"MZ", image[:36], image[:124]):
                self.assertIsNone(KIT["pe_subsystem"](bad))

    def test_only_one_hardware_executable_built_by_cargo_is_allowed(self):
        artifact = {"reason": "compiler-artifact", "executable": "host path/orbita-vm",
                    "target": {"name": "orbita-vm", "kind": ["bin"]},
                    "features": ["machine", "window"]}
        self.assertEqual(KIT["binary"]([artifact]), Path(artifact["executable"]))
        for bad in ([], [artifact, artifact], [dict(artifact, features=["machine"])],
                    [dict(artifact, features=["window", "software"])],
                    [artifact, dict(artifact, target={"name": "unicorn_engine_sys"})]):
            with self.assertRaises(ValueError):
                KIT["binary"](bad)

    def test_zip_permissions_hashes_and_no_replacement(self):
        bundle = {"bin/orbita-vm": b"host", "EFI/BOOT/BOOTX64.EFI": b"guest"}
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "test.zip"
            KIT["package"](bundle, path, ("bin/orbita-vm",))
            with zipfile.ZipFile(path) as archive:
                self.assertEqual(set(archive.namelist()), {*bundle, "SHA256SUMS.txt"})
                mode = archive.getinfo("bin/orbita-vm").external_attr >> 16
                self.assertTrue(stat.S_ISREG(mode) and mode & stat.S_IXUSR)
                manifest = archive.read("SHA256SUMS.txt").decode("utf-8")
                for name, data in bundle.items():
                    self.assertIn(hashlib.sha256(data).hexdigest() + "  " + name + "\n", manifest)
            before = path.read_bytes()
            with self.assertRaises(FileExistsError):
                KIT["package"]({}, path, ())
            self.assertEqual(before, path.read_bytes())


if __name__ == "__main__":
    unittest.main()
