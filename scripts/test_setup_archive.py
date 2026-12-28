"""Setup distribution tests use only synthetic local files."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
import warnings
from zipfile import ZipFile

try:
    import setup_archive as kit
except ModuleNotFoundError:
    from scripts import setup_archive as kit


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.media = self.root / kit.IMAGE
        self.zip = self.root / "setup.zip"
        self.files = [self.root / n for n in sorted(kit.BASE)]
        for path in self.files:
            path.write_bytes(path.name.encode("ascii") + bytes(512))
        kit.write(self.zip, self.files)

    def test_requires_the_exact_disk_even_given_the_same_firmware(self):
        self.assertEqual(kit.verify(self.zip, self.media), kit.digest(self.media))
        data = bytearray(self.media.read_bytes())
        data[-2] = 17
        self.media.write_bytes(data)
        with self.assertRaisesRegex(ValueError, "different USB image"):
            kit.verify(self.zip, self.media)

    def rewrite(self, change):
        with ZipFile(self.zip) as source:
            members = [(n, source.read(n)) for n in source.namelist()]
        with ZipFile(self.zip, "w") as dest, warnings.catch_warnings():
            warnings.filterwarnings("ignore", message="Duplicate name")
            for key, data in change(members):
                dest.writestr(key, data)

    def test_rejects_duplicates_even_when_contents_match(self):
        self.rewrite(lambda pairs: pairs + pairs[:1])
        with self.assertRaisesRegex(ValueError, "repeated"):
            kit.verify(self.zip, self.media)

    def test_rejects_extra_paths_without_extracting_them(self):
        self.rewrite(lambda pairs: pairs + [("subdir/extra.txt", b"unexpected")])
        with self.assertRaisesRegex(ValueError, "invalid"):
            kit.verify(self.zip, self.media)
        self.assertFalse((self.root / "subdir").exists())

    def test_all_files_are_checked_not_just_the_usb_image(self):
        self.rewrite(lambda pairs: [(n, b"new" if n == "setup.md" else data) for n, data in pairs])
        with self.assertRaisesRegex(ValueError, "SHA256SUMS"):
            kit.verify(self.zip, self.media)

    def test_rejects_a_different_self_consistent_build(self):
        expected = {path.name: kit.digest(path) for path in self.files}
        expected["DEMO.EFI"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "does not match the build"):
            kit.verify(self.zip, self.media, expected=expected)

    def test_missing_component_is_rejected_before_writing(self):
        dest = self.root / "incomplete.zip"
        with self.assertRaisesRegex(ValueError, "incomplete"):
            kit.write(dest, self.files[:-1])
        self.assertFalse(dest.exists())

    def test_truncated_zip(self):
        self.zip.write_bytes(self.zip.read_bytes()[:-8])
        with self.assertRaisesRegex(ValueError, "invalid setup archive"):
            kit.verify(self.zip, self.media)


if __name__ == "__main__":
    unittest.main()
