"""Negative checks for saved state, stale frames and input after a rotation."""
from hashlib import sha256
from pathlib import Path
import runpy
import unittest
from zipfile import ZipFile

from PIL import Image

check = runpy.run_path(str(Path(__file__).with_name("qemu-apk-rotation.py")))


class Rotation(unittest.TestCase):
    def test_d8_and_digests(self):
        apk = check["APK"]
        self.assertEqual(sha256(apk.read_bytes()).hexdigest(), check["DIGEST"])
        with ZipFile(apk) as archive:
            dex = archive.read("classes.dex")
            for method in (b"onSaveInstanceState", b"onRestoreInstanceState", b"onStop", b"onStart"):
                self.assertIn(method, dex)
            for alternative in (b"SharedPreferences", b"getFilesDir", b"openFileOutput"):
                self.assertNotIn(alternative, dex)

    def test_two_recreations_each_include_save_and_restore(self):
        steps = check["STEPS"]
        self.assertEqual([s[1] for s in steps], [0, 0, 90, 90, 0, 0])
        self.assertEqual([len(s[3]) for s in steps], [4, 1, 8, 1, 8, 1])
        events = [e for s in steps for e in s[3]]
        self.assertEqual((len(events), sum(c for c, _ in events), sum(t - c for c, t in events)),
                         (23, 258, 60))
        self.assertEqual([check["VALUES"][s[0]] for s in steps],
                         [(0, 0), (1, 0), (1, 1), (2, 1), (2, 2), (0, 2)])

    def test_missing_glyphs_and_blank_screen_cannot_acknowledge_a_rotation(self):
        for size in ((480, 1040), (1040, 480)):
            self.assertIsNone(check["readout"](Image.new("RGB", size, "#171b24")))
        self.assertIsNone(check["numbers"](set()))
        self.assertIsNone(check["numbers"]({(x, 1) for x in [1, 9, 17, 25]}))
        self.assertNotEqual(check["numbers"]({(x, 1) for x in [1, 9, 30, 42]}), (0, 0))


if __name__ == "__main__":
    unittest.main()
