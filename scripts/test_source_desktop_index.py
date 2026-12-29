"""Standalone checks for the system-only desktop page index."""
import hashlib
import io
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


API = runpy.run_path(str(Path(__file__).with_name("build-source-desktop-index.py")))
CONFIG = API["publish"].__globals__


class PageIndex(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.lock = self.root / "source.lock"
        self.index = self.root / "index.lock"
        self.output = self.root / "desktop.idx"

    def test_wrong_volume_rejected_before_parsing_or_publication(self):
        sample = bytes(4096 + 512)
        digest = hashlib.sha256(sample).hexdigest()
        self.lock.write_text(f"{len(sample)} {digest}\n", encoding="ascii")
        volume = self.root / "system.tar"
        with patch.dict(CONFIG, VOLUME=self.lock):
            for data in (sample[:-1], sample + b"x", b"X" + sample[1:], sample[:-1] + b"x"):
                volume.write_bytes(data)
                with self.assertRaises(ValueError):
                    API["publish"](volume, self.output)
                self.assertFalse(self.output.exists())
            with self.assertRaisesRegex(ValueError, "unexpected system directory"):
                API["encode"](io.BytesIO(sample))

    def test_replacement_in_the_middle_of_a_split_prefix_is_detected(self):
        sample = bytes(range(256)) * 18
        self.lock.write_text(f"{len(sample)} {hashlib.sha256(sample).hexdigest()}\n")
        with patch.dict(CONFIG, VOLUME=self.lock):
            source = io.BytesIO(sample)
            pages = API["Pages"](source)
            self.assertEqual(pages.fetch(4094, 16), sample[4094:4110])
            source.seek(2)
            source.write(b"x")
            with self.assertRaisesRegex(ValueError, "changed"):
                pages.fetch(4094, 16)

    def test_invalid_index_pin_and_existing_destinations(self):
        volume = self.root / "system.tar"
        volume.write_bytes(b"example")
        payload = bytes(512)
        with patch.dict(CONFIG, INDEX=self.index, encode=lambda _: payload):
            self.index.write_text(f"512 {'0' * 64}\n")
            with self.assertRaisesRegex(ValueError, "different desktop index"):
                API["publish"](volume, self.output)
            self.assertFalse(self.output.exists())
            self.index.write_text(f"512 {hashlib.sha256(payload).hexdigest()}\n")
            API["publish"](volume, self.output)
            with self.assertRaises(FileExistsError):
                API["publish"](volume, self.output)
            self.assertEqual(self.output.read_bytes(), payload)

    @unittest.skipUnless(os.getenv("ORBITA_DESKTOP_SYSTEM_VOLUME"), "supply the canonical system archive")
    def test_reproduce_the_pinned_system_index(self):
        volume = Path(os.environ["ORBITA_DESKTOP_SYSTEM_VOLUME"])
        API["publish"](volume, self.output)
        page = API["PAGE"]
        with volume.open("rb") as file, self.output.open("rb") as index:
            self.assertEqual(index.read(8), b"ORBSDI01")
            self.assertEqual(int.from_bytes(index.read(4), "little"), volume.stat().st_size)
            self.assertEqual(int.from_bytes(index.read(4), "little"), page)
            self.assertEqual(index.read(32), API["pinned"](CONFIG["VOLUME"], 64 << 20)[1])
            while data := file.read(page):
                self.assertEqual(index.read(32), hashlib.sha256(data).digest())


if __name__ == "__main__":
    unittest.main()
