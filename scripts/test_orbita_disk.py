"""Fresh-image safety and byte-level interoperability with the Rust formatter."""
import os
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile
import unittest

create = runpy.run_path(str(Path(__file__).with_name("orbita_disk.py")))["create"]


class VolumeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_existing_paths_are_never_reused(self):
        target = self.root / "a.img"
        target.write_bytes(b"foreign image")
        with self.assertRaises(FileExistsError):
            create(target, 1)
        if os.name == "posix":
            link = self.root / "link"
            link.symlink_to(target)
            with self.assertRaises(FileExistsError):
                create(link, 16)
            dangling = self.root / "dangling"
            dangling.symlink_to(self.root / "absent")
            with self.assertRaises(FileExistsError):
                create(dangling, 16)
            self.assertFalse(dangling.exists())
        self.assertEqual(target.read_bytes(), b"foreign image")

    def test_invalid_size_does_not_create_output(self):
        path = self.root / "bad.img"
        for size in [0, -1, 65537, True, 1.5, None]:
            with self.assertRaises(ValueError):
                create(path, size)
            self.assertFalse(path.exists())

    def test_root_and_last_bitmap_byte(self):
        for mib in [1, 3, 16, 64, 131]:
            path = self.root / str(mib)
            create(path, mib)
            self.assertEqual(path.stat().st_size, mib << 20)
            with path.open("rb") as f:
                raw = f.read(512)
                magic, version, n, count, start, table, first, checksum = struct.unpack_from("<8s7I", raw)
                self.assertEqual(magic, b"ORBFS1\0\0")
                self.assertEqual((version, n, start, checksum), (1, mib*2048, 1, sum(raw[:32])))
                self.assertEqual(first, table + count//4)
                free = int.from_bytes(f.read((table-1)*512), "little")
                self.assertEqual(free, (1 << n) - (1 << first))
                self.assertEqual(struct.unpack("<III56sII", f.read(76)),
                                 (1, 0, 0, b"/".ljust(56, b"\0"), 1, 0))

    @unittest.skipUnless(os.getenv("ORBITA_VM_BIN"), "supply a built orbita-vm for cross-check")
    def test_rust_and_python_format_the_same_volume(self):
        for size in [1, 3, 16, 64, 131]:
            python = self.root / ("python" + str(size))
            rust = self.root / ("rust" + str(size))
            create(python, size)
            subprocess.run([os.environ["ORBITA_VM_BIN"], "new-orbitafs", rust, str(size)], check=True)
            with python.open("rb") as a, rust.open("rb") as b:
                while chunk := a.read(65536):
                    self.assertEqual(chunk, b.read(len(chunk)))
                self.assertEqual(b.read(1), b"")


if __name__ == "__main__":
    unittest.main()
