"""Check that the EGL fixture depends on painted pixels and live DOM sizes."""
from pathlib import Path
import runpy
import unittest


probe = runpy.run_path(str(Path(__file__).with_name("qemu-virgl-media.py")))


class ProofTests(unittest.TestCase):
    def test_requires_distinct_and_exact_pointer_comparisons(self):
        samples = ["virgl pointer proof x=%d y=50 equal=true\n" % x for x in (4, 17, -2)]
        check = probe["pointer_evidence"]
        self.assertTrue(check("".join(samples)))
        self.assertFalse(check(samples[0] * 5))
        self.assertFalse(check("".join(samples[:2])))
        with self.assertRaises(AssertionError):
            check("".join(samples) + "virgl pointer proof x=0 y=1 equal=false")
        with self.assertRaises(AssertionError):
            check("virgl pointer proof error transfer")

    def test_requires_background_css_and_script(self):
        line = ("Orbita OS: virgl proof page=3440x1314 bg=1977746 css=803958 "
                "js=45878 card=3440x1314 source=1920x733")
        report = probe["PROOF"].search(line).groups()
        self.assertTrue(probe["verify_pixels"](report, (1920, 733)))
        self.assertFalse(probe["verify_pixels"](report, (1920, 512)))
        for index in range(9):
            empty = list(report)
            empty[index] = "0"
            self.assertFalse(probe["verify_pixels"](empty, (1920, 733)), index)
        self.assertIsNone(probe["PROOF"].search(line[line.index("card="):]))

    def test_rejects_unscaled_fallback_and_stale_texture(self):
        report = [1740, 1071, 2000, 3000, 4000, 1740, 1071, 1740, 1071]
        self.assertTrue(probe["verify_pixels"](report, (1740, 1071)))
        report[5:] = [3440, 918, 1920, 512]
        self.assertFalse(probe["verify_pixels"](report, (1920, 512)))
        report[:2] = [3440, 918]
        self.assertTrue(probe["verify_pixels"](report, (1920, 512)))
        report[5] = report[0] = 1920
        self.assertFalse(probe["verify_pixels"](report, (1920, 512)))
        report[6] = report[1] = 512
        self.assertFalse(probe["verify_pixels"](report, (1920, 512)))


if __name__ == "__main__":
    unittest.main()
